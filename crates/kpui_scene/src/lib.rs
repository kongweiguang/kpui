// @author kongweiguang

//! KPUI retained scene storage primitives, logical `RetainedGlyph`, explicit barrier operation `RenderOp`, and overflow-safe disjoint damage tracker.

pub mod plan;

use kpui_types::{ClipId, Color, GlyphCacheId, TransformId};

pub use kpui_layout::ScrollStrategy;
pub use plan::{FramePlan, SceneError, SceneStore};

/// Maximum number of retained damage rectangles for partial redraw.
pub const MAX_DAMAGE_RECTS: usize = 4;

/// Screen physical-pixel half-open damage rectangle `` `[x0, x1) x [y0, y1)` ``.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct DamageRect {
    pub x0: i32,
    pub y0: i32,
    pub x1: i32,
    pub y1: i32,
}

impl DamageRect {
    /// Constructs a half-open physical-pixel damage rectangle.
    #[inline]
    #[must_use]
    pub const fn new(x0: i32, y0: i32, x1: i32, y1: i32) -> Self {
        Self { x0, y0, x1, y1 }
    }

    /// Returns `true` if the rectangle has zero or negative area (`x1 <= x0` or `y1 <= y0`).
    #[inline]
    #[must_use]
    pub const fn is_empty(&self) -> bool {
        self.x1 <= self.x0 || self.y1 <= self.y0
    }

    /// Returns `true` if both rectangles share a non-empty pixel intersection.
    ///
    /// Design constraint (fixes `A12`): empty rectangles must be excluded explicitly first, or a
    /// degenerate empty rect nested inside a non-empty rect would be misreported as intersecting.
    #[inline]
    #[must_use]
    pub const fn intersects(&self, other: &Self) -> bool {
        !self.is_empty()
            && !other.is_empty()
            && self.x0 < other.x1
            && other.x0 < self.x1
            && self.y0 < other.y1
            && other.y0 < self.y1
    }

    /// Returns `true` if physical integer pixel `(px, py)` lies inside this half-open damage rectangle.
    #[inline]
    #[must_use]
    pub const fn contains_point(&self, px: i32, py: i32) -> bool {
        !self.is_empty() && px >= self.x0 && px < self.x1 && py >= self.y0 && py < self.y1
    }

    /// Returns the minimal bounding union of two damage rectangles (ignoring empty inputs).
    #[inline]
    #[must_use]
    pub fn union(&self, other: &Self) -> Self {
        if self.is_empty() {
            return *other;
        }
        if other.is_empty() {
            return *self;
        }
        Self {
            x0: self.x0.min(other.x0),
            y0: self.y0.min(other.y0),
            x1: self.x1.max(other.x1),
            y1: self.y1.max(other.y1),
        }
    }

    /// Clips the damage rectangle to the physical swapchain viewport `` `[0, viewport_width) x [0, viewport_height)` ``.
    #[inline]
    #[must_use]
    pub fn clip_to_viewport(self, viewport_width: i32, viewport_height: i32) -> Self {
        if self.is_empty() || viewport_width <= 0 || viewport_height <= 0 {
            return Self::new(0, 0, 0, 0);
        }
        Self {
            x0: self.x0.clamp(0, viewport_width),
            y0: self.y0.clamp(0, viewport_height),
            x1: self.x1.clamp(0, viewport_width),
            y1: self.y1.clamp(0, viewport_height),
        }
    }

    /// Computes the exact pixel area (fixes `A12`: widens to `i64` for spans and multiplies in `i128` to avoid saturation across the full `i32::MIN..=i32::MAX` range).
    #[inline]
    #[must_use]
    pub const fn area(&self) -> i128 {
        if self.is_empty() {
            return 0;
        }
        let w = (self.x1 as i64) - (self.x0 as i64);
        let h = (self.y1 as i64) - (self.y0 as i64);
        (w as i128) * (h as i128)
    }
}

/// Merges a new damage rectangle into a disjoint list while capping total count at `MAX_DAMAGE_RECTS`.
///
/// Design constraint: partial-redraw backends scissor and paint each damage rect separately; any
/// overlap would double-blend semi-transparent shadows and glyph edges into dark seams. Therefore
/// intersecting rects are merged unconditionally, and exceeding the cap merges the pair with the
/// smallest wasted area and recurses to eliminate new overlaps.
pub fn add_damage_rect(rects: &mut Vec<DamageRect>, mut rect: DamageRect) {
    if rect.is_empty() {
        return;
    }
    while let Some(idx) = rects.iter().position(|r| r.intersects(&rect)) {
        rect = rect.union(&rects.swap_remove(idx));
    }
    rects.push(rect);
    if rects.len() <= MAX_DAMAGE_RECTS {
        return;
    }
    let mut best = (0usize, 1usize, i128::MAX);
    for a in 0..rects.len() {
        for b in (a + 1)..rects.len() {
            let union_area = rects[a].union(&rects[b]).area();
            let wasted = union_area - rects[a].area() - rects[b].area();
            if wasted < best.2 {
                best = (a, b, wasted);
            }
        }
    }
    let merged = rects[best.0].union(&rects[best.1]);
    rects.swap_remove(best.1);
    rects.swap_remove(best.0);
    add_damage_rect(rects, merged);
}

/// Logical glyph primitive stored in the retained scene layer (strictly 32 bytes; fixes `A09` dangling atlas-UV bug on eviction).
///
/// Design rationale: retained `RenderChunk` instances live across multiple frames, so caching
/// physical atlas UVs directly would sample wrong glyphs after LRU eviction and page reuse. The
/// scene layer therefore keeps only the stable logical `GlyphCacheId` and full-width 32-bit
/// `TransformId`/`ClipId`, resolving to `GlyphInstance` only after verifying page generation
/// during frame preparation.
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

/// Shared GPU/CPU 48-byte prepared rounded-rect / border / gradient upload instance.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct QuadInstance {
    pub bounds: [f32; 4],
    pub corner_radii_q2: [u16; 4],
    pub border_widths_q2: [u16; 4],
    pub bg_color_a: u32,
    pub bg_color_b: u32,
    pub border_color: u32,
    pub xform_and_clip: u32,
}

impl QuadInstance {
    /// Constructs an unrounded, borderless solid premultiplied rectangle (`bounds` is `[x, y, width, height]` in physical pixels).
    #[inline]
    #[must_use]
    pub const fn solid_rect(bounds: [f32; 4], color: Color) -> Self {
        Self {
            bounds,
            corner_radii_q2: [0; 4],
            border_widths_q2: [0; 4],
            bg_color_a: color.0,
            bg_color_b: color.0,
            border_color: 0,
            xform_and_clip: 0,
        }
    }
}

/// Shared GPU/CPU 32-byte frame-prepared glyph sprite upload instance (valid only after atlas residency generation checks and pinning for the current frame).
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GlyphInstance {
    pub pos: [f32; 2],
    pub size: [u16; 2],
    pub atlas_uv: [u16; 2],
    pub color: u32,
    pub atlas_page_and_flags: u32,
    pub xform_and_clip: u32,
    pub reserved: u32,
}

/// Contiguous primitive range eligible for batched submission within a homogeneous safe region.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct PrimitiveRange {
    pub start: u32,
    pub count: u32,
}

/// Offscreen composite group layer identifier (used for `opacity < 1.0` group isolation or blend modes; fixes `A11`).
#[repr(transparent)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct LayerId(pub u32);

/// Slot identifier for a registered custom `RenderPass` pipeline.
#[repr(transparent)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct PassId(pub u32);

/// Logical identifier for a render target or embedded external surface.
#[repr(transparent)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct SurfaceId(pub u32);

/// Scene render operation stream with explicit barrier boundaries (fixes `A10` and `A11`).
///
/// Design constraint: spatial out-of-order batching (`BoundsTree`) may reorder primitives only
/// within a same-target, same-blend region bounded by barriers (such as `BeginLayer`/`EndLayer`,
/// `CustomPass`, and `ExternalSurface`), ensuring group opacity and custom passes match the
/// strict painter's-order reference pixel-for-pixel.
#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RenderOp {
    /// Draws a batched primitive range.
    Draw(PrimitiveRange),
    /// Pushes a clip boundary.
    PushClip(ClipId),
    /// Pops the innermost clip boundary.
    PopClip,
    /// Opens an isolated offscreen composite layer (e.g., for group opacity).
    BeginLayer(LayerId),
    /// Ends recording for the active offscreen composite layer.
    EndLayer(LayerId),
    /// Composites the offscreen layer back onto its parent target in a single pass.
    Composite(LayerId),
    /// Executes a custom build-time AOT shader render pass.
    CustomPass(PassId),
    /// Composites an external texture, video frame, or child composition surface.
    ExternalSurface(SurfaceId),
    /// Explicit hard ordering barrier forbidding any primitive reordering across it.
    Barrier,
}

const _: () = {
    assert!(size_of::<RetainedGlyph>() == 32);
    assert!(size_of::<QuadInstance>() == 48);
    assert!(size_of::<GlyphInstance>() == 32);
};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn damage_rect_extreme_coordinates_never_overflow_and_empty_rects_do_not_intersect() {
        let full_span = DamageRect::new(i32::MIN, i32::MIN, i32::MAX, i32::MAX);
        assert_eq!(full_span.area(), 4_294_967_295_i128 * 4_294_967_295_i128);
        assert!(full_span.area() > i128::from(i64::MAX));

        let outer = DamageRect::new(0, 0, 100, 100);
        let empty_inside = DamageRect::new(50, 50, 50, 50);
        let inverted = DamageRect::new(70, 70, 40, 40);
        assert!(empty_inside.is_empty());
        assert!(!outer.intersects(&empty_inside));
        assert!(!empty_inside.intersects(&outer));
        assert!(!outer.intersects(&inverted));

        let clipped = DamageRect::new(-20, 10, 500, 350).clip_to_viewport(320, 240);
        assert_eq!(clipped, DamageRect::new(0, 10, 320, 240));
    }

    #[test]
    fn damage_merger_guarantees_zero_overlap_bounded_count_and_full_input_coverage() {
        let inputs = [
            DamageRect::new(10, 10, 60, 60),
            DamageRect::new(40, 40, 90, 90),
            DamageRect::new(200, 10, 240, 50),
            DamageRect::new(400, 10, 440, 50),
            DamageRect::new(600, 10, 640, 50),
            DamageRect::new(610, 20, 660, 70),
            DamageRect::new(800, 300, 900, 400),
        ];
        let mut out = Vec::new();
        for r in inputs {
            add_damage_rect(&mut out, r);
        }
        assert!(out.len() <= MAX_DAMAGE_RECTS);
        for i in 0..out.len() {
            for j in (i + 1)..out.len() {
                assert!(!out[i].intersects(&out[j]));
            }
        }
        // Every corner and interior midpoint of every input rectangle must be covered by exactly ONE merged rect.
        for src in inputs {
            let probe_points = [
                (src.x0, src.y0),
                (src.x1 - 1, src.y0),
                (src.x0, src.y1 - 1),
                (src.x1 - 1, src.y1 - 1),
                ((src.x0 + src.x1) / 2, (src.y0 + src.y1) / 2),
            ];
            for (px, py) in probe_points {
                let hits = out.iter().filter(|r| r.contains_point(px, py)).count();
                assert_eq!(hits, 1, "point ({px}, {py}) covered {hits} times");
            }
        }
    }
}
