// @author kongweiguang

//! Logical retained primitives, full-width scene tables, and conservative opaque cores.

mod transform;

use crate::damage::DamageRect;
use crate::planner::SceneError;
use kpui_types::{Affine2D, AssetId, ClipId, Color, GlyphCacheId, TransformId};

pub use transform::{TransformClass, TransformRecord};

/// Compositing mode used when planning a retained primitive.
#[non_exhaustive]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum BlendMode {
    /// Premultiplied source-over compositing.
    #[default]
    SrcOver,
    /// Additive color compositing.
    Add,
    /// Multiply destination by source color.
    Multiply,
    /// Screen source over destination.
    Screen,
}

/// Logical rectangle retained independently from frame-local GPU upload data.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RetainedQuad {
    /// Physical-pixel bounds as `[x, y, width, height]`.
    pub bounds: [f32; 4],
    /// Corner radii in top-left, top-right, bottom-right, bottom-left order.
    pub corner_radii: [f32; 4],
    /// Border widths in top, right, bottom, left order.
    pub border_widths: [f32; 4],
    /// First premultiplied background endpoint.
    pub bg_color_a: Color,
    /// Second premultiplied background endpoint.
    pub bg_color_b: Color,
    /// Premultiplied border color.
    pub border_color: Color,
    /// Full-width scene transform handle.
    pub transform: TransformId,
    /// Full-width scene clip handle.
    pub clip: ClipId,
    /// Group-local opacity used by conservative occlusion checks.
    pub opacity: f32,
    /// Primitive blend mode.
    pub blend_mode: BlendMode,
}

impl RetainedQuad {
    /// Constructs a solid logical rectangle with no border or corner radius.
    #[must_use]
    pub const fn solid(bounds: [f32; 4], color: Color) -> Self {
        Self {
            bounds,
            corner_radii: [0.0; 4],
            border_widths: [0.0; 4],
            bg_color_a: color,
            bg_color_b: color,
            border_color: Color::TRANSPARENT,
            transform: TransformId::IDENTITY,
            clip: ClipId::NONE,
            opacity: 1.0,
            blend_mode: BlendMode::SrcOver,
        }
    }
}

/// Logical glyph record whose stable cache identity is independent of physical atlas placement.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RetainedGlyph {
    pub glyph: GlyphCacheId,
    pub x: f32,
    pub y: f32,
    pub color: Color,
    pub transform: TransformId,
    pub clip: ClipId,
    pub flags: u32,
}

/// Logical stable sprite record independent of atlas page coordinates.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RetainedSprite {
    /// Stable asset identity resolved by the frame-preparation layer.
    pub asset: AssetId,
    /// Physical-pixel bounds as `[x, y, width, height]`.
    pub bounds: [f32; 4],
    /// Premultiplied tint color.
    pub tint: Color,
    /// Full-width scene transform handle.
    pub transform: TransformId,
    /// Full-width scene clip handle.
    pub clip: ClipId,
    /// Shader-defined sprite flags.
    pub flags: u32,
    /// Primitive blend mode.
    pub blend_mode: BlendMode,
}

/// Axis-aligned clip data stored under a full-width clip identity.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ClipRecord {
    /// Physical-pixel bounds as `[x, y, width, height]`.
    pub bounds: [f32; 4],
    /// Corner radii; any positive radius requires a conservative mask barrier.
    pub corner_radii: [f32; 4],
}

impl ClipRecord {
    /// Returns whether this clip needs a rounded-mask rendering path.
    #[must_use]
    pub fn is_complex(self) -> bool {
        self.corner_radii.iter().any(|radius| *radius > 0.0)
    }
}

/// Full-width transform table; retained IDs are never narrowed in persistent storage.
#[derive(Clone, Debug, PartialEq)]
pub struct TransformTable {
    entries: Vec<Affine2D>,
}

impl Default for TransformTable {
    fn default() -> Self {
        Self::new()
    }
}

impl TransformTable {
    /// Creates a table with the identity slot reserved at ID zero.
    #[must_use]
    pub const fn new() -> Self {
        Self {
            entries: Vec::new(),
        }
    }

    /// Appends a transform after finite and invertibility checks.
    pub fn insert(&mut self, value: Affine2D) -> Result<TransformId, SceneError> {
        let value = TransformRecord::new(value)?.world_from_local();
        self.ensure_identity();
        let raw = u32::try_from(self.entries.len()).map_err(|_| SceneError::TransformTableFull)?;
        self.entries.push(value);
        Ok(TransformId(raw))
    }

    /// Replaces an existing transform slot, including the identity slot.
    pub fn set(&mut self, id: TransformId, value: Affine2D) -> Result<(), SceneError> {
        let value = TransformRecord::new(value)?.world_from_local();
        if id == TransformId::IDENTITY {
            if value != Affine2D::IDENTITY {
                return Err(SceneError::IdentityTransformImmutable);
            }
            if self.entries.is_empty() {
                self.entries.push(Affine2D::IDENTITY);
            }
            return Ok(());
        }
        let Some(entry) = self.entries.get_mut(id.0 as usize) else {
            return Err(SceneError::InvalidTransformId(id));
        };
        *entry = value;
        Ok(())
    }

    /// Looks up an ID, treating ID zero as identity before the first mutation.
    #[must_use]
    pub fn get(&self, id: TransformId) -> Option<Affine2D> {
        if id == TransformId::IDENTITY && self.entries.is_empty() {
            return Some(Affine2D::IDENTITY);
        }
        self.entries.get(id.0 as usize).copied()
    }

    /// Returns whether an ID names a live table slot.
    #[must_use]
    pub fn contains(&self, id: TransformId) -> bool {
        self.get(id).is_some()
    }

    /// Returns the number of addressable transform slots, including the reserved identity.
    #[must_use]
    pub fn len(&self) -> usize {
        self.entries.len().max(1)
    }

    /// Returns validated transform records in full-width ID order, including identity at zero.
    pub fn records(&self) -> Result<Vec<TransformRecord>, SceneError> {
        if self.entries.is_empty() {
            return Ok(vec![TransformRecord::default()]);
        }
        self.entries
            .iter()
            .copied()
            .map(TransformRecord::new)
            .collect()
    }

    /// Returns whether only the implicit identity slot is present.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    fn ensure_identity(&mut self) {
        if self.entries.is_empty() {
            self.entries.push(Affine2D::IDENTITY);
        }
    }
}

/// Full-width clip table; zero is the valid no-clip sentinel.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ClipTable {
    entries: Vec<ClipRecord>,
}

impl ClipTable {
    /// Creates a table with the no-clip sentinel at ID zero.
    #[must_use]
    pub const fn new() -> Self {
        Self {
            entries: Vec::new(),
        }
    }

    /// Appends a clip record and returns its full-width ID.
    pub fn insert(&mut self, value: ClipRecord) -> Result<ClipId, SceneError> {
        let raw = u32::try_from(self.entries.len() + 1).map_err(|_| SceneError::ClipTableFull)?;
        self.entries.push(value);
        Ok(ClipId(raw))
    }

    /// Replaces an existing nonzero clip slot.
    pub fn set(&mut self, id: ClipId, value: ClipRecord) -> Result<(), SceneError> {
        let Some(entry) =
            id.0.checked_sub(1)
                .and_then(|idx| self.entries.get_mut(idx as usize))
        else {
            return Err(SceneError::InvalidClipId(id));
        };
        *entry = value;
        Ok(())
    }

    /// Looks up a clip record; ID zero intentionally has no record.
    #[must_use]
    pub fn get(&self, id: ClipId) -> Option<ClipRecord> {
        id.0.checked_sub(1)
            .and_then(|idx| self.entries.get(idx as usize))
            .copied()
    }

    /// Returns whether an ID is the no-clip sentinel or names a live table slot.
    #[must_use]
    pub fn contains(&self, id: ClipId) -> bool {
        id == ClipId::NONE || self.get(id).is_some()
    }

    /// Returns the number of addressable IDs, including the no-clip sentinel.
    #[must_use]
    pub fn len(&self) -> usize {
        self.entries.len() + 1
    }

    /// Returns explicit clip records in full-width ID order, starting at ID one.
    #[must_use]
    pub fn records(&self) -> &[ClipRecord] {
        &self.entries
    }

    /// Returns whether the table has no explicit clip records.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }
}

/// Conservative opaque interior rectangle used only when full opacity and safe blend conditions hold.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct OpaqueCore {
    bounds: DamageRect,
}

impl OpaqueCore {
    /// Derives a conservative core after applying radius inset and axis-aligned positive scaling.
    #[must_use]
    pub fn from_quad(quad: &RetainedQuad, transform: Affine2D) -> Option<Self> {
        if !quad_is_opaque(quad) || !axis_aligned_positive(transform) {
            return None;
        }
        let transformed = transform_bounds(quad.bounds, transform)?;
        let scale = transform.0[0].max(transform.0[3]);
        let inset = physical_inset(quad.corner_radii, scale)?;
        Self::from_bounds_and_inset(transformed, inset)
    }

    /// Derives a core and intersects it with a clip, shrinking rounded clip corners as well.
    #[must_use]
    pub fn from_quad_with_clip(
        quad: &RetainedQuad,
        transform: Affine2D,
        clip: Option<ClipRecord>,
    ) -> Option<Self> {
        if !quad_is_opaque(quad) || !axis_aligned_positive(transform) {
            return None;
        }
        let transformed = transform_bounds(quad.bounds, transform)?;
        let scale = transform.0[0].max(transform.0[3]);
        let inset = physical_inset(quad.corner_radii, scale)?;
        let mut core = Self::from_bounds_and_inset(transformed, inset)?;
        if let Some(clip) = clip {
            let clip_bounds =
                float_bounds_to_rect(transform_bounds(clip.bounds, Affine2D::IDENTITY)?)?;
            let clip_inset = physical_inset(clip.corner_radii, 1.0)?;
            let safe_clip = shrink(clip_bounds, clip_inset)?;
            core.bounds = intersect(core.bounds, safe_clip);
            if core.bounds.is_empty() {
                return None;
            }
        }
        Some(core)
    }

    /// Returns the conservative integer-pixel interior bounds.
    #[must_use]
    pub const fn bounds(self) -> DamageRect {
        self.bounds
    }

    fn from_bounds_and_inset(bounds: [f32; 4], inset: i32) -> Option<Self> {
        let rect = shrink(float_bounds_to_rect(bounds)?, inset)?;
        (!rect.is_empty()).then_some(Self { bounds: rect })
    }
}

fn quad_is_opaque(quad: &RetainedQuad) -> bool {
    quad.opacity == 1.0
        && quad.bg_color_a.alpha() == 255
        && quad.bg_color_b.alpha() == 255
        && quad.blend_mode == BlendMode::SrcOver
}

fn axis_aligned_positive(transform: Affine2D) -> bool {
    let [sx, skew_y, skew_x, sy, tx, ty] = transform.0;
    transform.is_finite()
        && sx > 0.0
        && sy > 0.0
        && skew_y == 0.0
        && skew_x == 0.0
        && tx.is_finite()
        && ty.is_finite()
}

fn transform_bounds(bounds: [f32; 4], transform: Affine2D) -> Option<[f32; 4]> {
    let [x, y, width, height] = bounds;
    if !bounds.iter().all(|value| value.is_finite()) || width <= 0.0 || height <= 0.0 {
        return None;
    }
    let [sx, _, _, sy, tx, ty] = transform.0;
    Some([x * sx + tx, y * sy + ty, width * sx, height * sy])
}

fn physical_inset(radii: [f32; 4], scale: f32) -> Option<i32> {
    if !radii
        .iter()
        .all(|radius| radius.is_finite() && *radius >= 0.0)
    {
        return None;
    }
    let radius = radii.into_iter().fold(0.0_f32, f32::max);
    let rounded = (radius * scale).ceil();
    if !rounded.is_finite() || rounded > (i32::MAX - 1) as f32 {
        return None;
    }
    Some(rounded as i32 + 1)
}

fn float_bounds_to_rect(bounds: [f32; 4]) -> Option<DamageRect> {
    let [x, y, width, height] = bounds;
    let right = x + width;
    let bottom = y + height;
    let values = [x, y, right, bottom];
    if !values.iter().all(|value| value.is_finite()) {
        return None;
    }
    if values
        .iter()
        .any(|value| *value < i32::MIN as f32 || *value > i32::MAX as f32)
    {
        return None;
    }
    Some(DamageRect::new(
        x.floor() as i32,
        y.floor() as i32,
        right.ceil() as i32,
        bottom.ceil() as i32,
    ))
}

fn shrink(rect: DamageRect, inset: i32) -> Option<DamageRect> {
    let inset = i64::from(inset.max(0));
    let result = DamageRect::new(
        i32::try_from(i64::from(rect.x0) + inset).ok()?,
        i32::try_from(i64::from(rect.y0) + inset).ok()?,
        i32::try_from(i64::from(rect.x1) - inset).ok()?,
        i32::try_from(i64::from(rect.y1) - inset).ok()?,
    );
    (!result.is_empty()).then_some(result)
}

fn intersect(left: DamageRect, right: DamageRect) -> DamageRect {
    DamageRect::new(
        left.x0.max(right.x0),
        left.y0.max(right.y0),
        left.x1.min(right.x1),
        left.y1.min(right.y1),
    )
}
