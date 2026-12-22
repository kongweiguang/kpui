// @author kongweiguang

//! Overflow-safe damage geometry, coverage-preserving disjoint merging, and buffer-age history.

/// Maximum number of disjoint damage rectangles retained for partial redraw.
pub const MAX_DAMAGE_RECTS: usize = 4;
/// Number of successful-present frames retained for backbuffer-age reconstruction.
pub const BUFFER_AGE_RING_LEN: usize = 4;

/// Half-open physical-pixel damage rectangle `[x0, x1) × [y0, y1)`.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct DamageRect {
    pub x0: i32,
    pub y0: i32,
    pub x1: i32,
    pub y1: i32,
}

impl DamageRect {
    /// Constructs a half-open physical-pixel rectangle.
    #[must_use]
    pub const fn new(x0: i32, y0: i32, x1: i32, y1: i32) -> Self {
        Self { x0, y0, x1, y1 }
    }

    /// Returns whether either axis has zero or negative extent.
    #[must_use]
    pub const fn is_empty(&self) -> bool {
        self.x0 >= self.x1 || self.y0 >= self.y1
    }

    /// Returns whether both non-empty rectangles share at least one pixel.
    #[must_use]
    pub const fn intersects(&self, other: &Self) -> bool {
        !self.is_empty()
            && !other.is_empty()
            && self.x0 < other.x1
            && other.x0 < self.x1
            && self.y0 < other.y1
            && other.y0 < self.y1
    }

    /// Returns whether the pixel coordinate lies in this half-open rectangle.
    #[must_use]
    pub const fn contains_point(&self, px: i32, py: i32) -> bool {
        !self.is_empty() && px >= self.x0 && px < self.x1 && py >= self.y0 && py < self.y1
    }

    /// Returns the minimal bounding union, ignoring empty inputs.
    #[must_use]
    pub fn union(&self, other: &Self) -> Self {
        if self.is_empty() {
            return *other;
        }
        if other.is_empty() {
            return *self;
        }
        Self::new(
            self.x0.min(other.x0),
            self.y0.min(other.y0),
            self.x1.max(other.x1),
            self.y1.max(other.y1),
        )
    }

    /// Clips this rectangle to `[0, width) × [0, height)`.
    #[must_use]
    pub fn clip_to_viewport(self, width: i32, height: i32) -> Self {
        if self.is_empty() || width <= 0 || height <= 0 {
            return Self::new(0, 0, 0, 0);
        }
        Self::new(
            self.x0.clamp(0, width),
            self.y0.clamp(0, height),
            self.x1.clamp(0, width),
            self.y1.clamp(0, height),
        )
    }

    /// Expands each edge using widened arithmetic before clamping to the `i32` coordinate domain.
    #[must_use]
    pub fn expanded(self, amount: i32) -> Self {
        if self.is_empty() {
            return self;
        }
        let amount = i64::from(amount.max(0));
        Self::new(
            clamp_i64_to_i32(i64::from(self.x0) - amount),
            clamp_i64_to_i32(i64::from(self.y0) - amount),
            clamp_i64_to_i32(i64::from(self.x1) + amount),
            clamp_i64_to_i32(i64::from(self.y1) + amount),
        )
    }

    /// Computes exact area in `i128`; spans are widened before subtraction.
    #[must_use]
    pub const fn area(&self) -> i128 {
        if self.is_empty() {
            return 0;
        }
        let width = (self.x1 as i64) - (self.x0 as i64);
        let height = (self.y1 as i64) - (self.y0 as i64);
        (width as i128) * (height as i128)
    }
}

fn clamp_i64_to_i32(value: i64) -> i32 {
    value.clamp(i64::from(i32::MIN), i64::from(i32::MAX)) as i32
}

/// Adds a rectangle while guaranteeing full input coverage, no pairwise overlap, and at most four outputs.
pub fn add_damage_rect(rects: &mut Vec<DamageRect>, mut rect: DamageRect) {
    if rect.is_empty() {
        return;
    }
    while let Some(index) = rects.iter().position(|current| current.intersects(&rect)) {
        rect = rect.union(&rects.swap_remove(index));
    }
    rects.push(rect);
    if rects.len() > MAX_DAMAGE_RECTS {
        merge_least_waste_pair(rects);
    }
}

fn merge_least_waste_pair(rects: &mut Vec<DamageRect>) {
    let mut best = (0usize, 1usize, i128::MAX);
    for left in 0..rects.len() {
        for right in (left + 1)..rects.len() {
            let union_area = rects[left].union(&rects[right]).area();
            let wasted = union_area - rects[left].area() - rects[right].area();
            if wasted < best.2 {
                best = (left, right, wasted);
            }
        }
    }
    let merged = rects[best.0].union(&rects[best.1]);
    rects.swap_remove(best.1);
    rects.swap_remove(best.0);
    add_damage_rect(rects, merged);
}

/// Computes expanded and viewport-clipped damage for old and new ink bounds.
pub fn compute_damage_rects(
    old_ink: &[DamageRect],
    new_ink: &[DamageRect],
    expansion_px: i32,
    viewport_width: i32,
    viewport_height: i32,
) -> Vec<DamageRect> {
    let mut damage = Vec::new();
    for rect in old_ink.iter().chain(new_ink) {
        add_damage_rect(
            &mut damage,
            rect.expanded(expansion_px)
                .clip_to_viewport(viewport_width, viewport_height),
        );
    }
    damage
}

/// Buffer-age damage result; full invalidation asks the caller to redraw the whole viewport.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DamageSet {
    /// Every pixel must be cleared and repainted.
    FullInvalid(DamageRect),
    /// Disjoint partial redraw regions for the requested backbuffer age.
    Partial(Vec<DamageRect>),
}

/// Per-surface ring of damage from successfully presented frames.
#[derive(Clone, Debug)]
pub struct BufferAgeRing {
    slots: [Option<Vec<DamageRect>>; BUFFER_AGE_RING_LEN],
    latest: Option<usize>,
}

impl Default for BufferAgeRing {
    fn default() -> Self {
        Self::new()
    }
}

impl BufferAgeRing {
    /// Creates an empty history ring whose slots are all full-invalid.
    #[must_use]
    pub fn new() -> Self {
        Self {
            slots: std::array::from_fn(|_| None),
            latest: None,
        }
    }

    /// Records damage only after a successful present and advances the history ring once.
    pub fn record_presented(&mut self, damage: &[DamageRect]) {
        let next = self
            .latest
            .map_or(0, |index| (index + 1) % BUFFER_AGE_RING_LEN);
        let mut stored = Vec::new();
        for rect in damage {
            add_damage_rect(&mut stored, *rect);
        }
        self.slots[next] = Some(stored);
        self.latest = Some(next);
    }

    /// Returns this frame plus the prior `age - 1` successful-present damage sets.
    pub fn damage_for_age(
        &self,
        age: usize,
        current: &[DamageRect],
        viewport_width: i32,
        viewport_height: i32,
    ) -> DamageSet {
        let full = full_viewport(viewport_width, viewport_height);
        if age == 0 || age > BUFFER_AGE_RING_LEN || viewport_width <= 0 || viewport_height <= 0 {
            return DamageSet::FullInvalid(full);
        }
        let mut merged = clipped_union(current, viewport_width, viewport_height);
        if !self.add_prior_damage(age, &mut merged, viewport_width, viewport_height) {
            return DamageSet::FullInvalid(full);
        }
        if over_area_threshold(&merged, viewport_width, viewport_height) {
            return DamageSet::FullInvalid(full);
        }
        DamageSet::Partial(merged)
    }

    /// Clears every history slot after a resize or surface lifecycle event.
    pub fn reset_full_invalid(&mut self) {
        self.slots = std::array::from_fn(|_| None);
        self.latest = None;
    }

    /// Resets history when the swapchain is resized.
    pub fn on_resize(&mut self) {
        self.reset_full_invalid();
    }

    /// Resets history when the active surface expands.
    pub fn on_expand(&mut self) {
        self.reset_full_invalid();
    }

    /// Resets history when the surface is minimized.
    pub fn on_minimize(&mut self) {
        self.reset_full_invalid();
    }

    /// Resets history when the native surface is lost.
    pub fn on_surface_loss(&mut self) {
        self.reset_full_invalid();
    }

    fn add_prior_damage(
        &self,
        age: usize,
        merged: &mut Vec<DamageRect>,
        width: i32,
        height: i32,
    ) -> bool {
        if age <= 1 {
            return true;
        }
        let Some(latest) = self.latest else {
            return false;
        };
        for back in 0..(age - 1) {
            let index = (latest + BUFFER_AGE_RING_LEN - back) % BUFFER_AGE_RING_LEN;
            let Some(rects) = self.slots[index].as_ref() else {
                return false;
            };
            for rect in rects {
                add_damage_rect(merged, rect.clip_to_viewport(width, height));
            }
        }
        true
    }
}

fn full_viewport(width: i32, height: i32) -> DamageRect {
    DamageRect::new(0, 0, width.max(0), height.max(0))
}

fn clipped_union(input: &[DamageRect], width: i32, height: i32) -> Vec<DamageRect> {
    let mut merged = Vec::new();
    for rect in input {
        add_damage_rect(&mut merged, rect.clip_to_viewport(width, height));
    }
    merged
}

fn over_area_threshold(rects: &[DamageRect], width: i32, height: i32) -> bool {
    let viewport_area = i128::from(width) * i128::from(height);
    let damage_area: i128 = rects.iter().map(DamageRect::area).sum();
    damage_area * 100 > viewport_area * 60
}
