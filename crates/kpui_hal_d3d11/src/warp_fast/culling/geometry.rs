// @author kongweiguang

//! Geometry checks shared by opaque-core selection and quad containment.

use kpui_scene::{BlendMode, DamageRect, FramePlan, OpaqueCore, QuadInstance, RetainedQuad};
use kpui_types::{Affine2D, ClipId, Color, TransformId};

/// Derives a verified opaque core and intersects it with any mapped rectangular clip.
pub(super) fn opaque_core_bounds(plan: &FramePlan, quad: QuadInstance) -> Option<DamageRect> {
    if quad.xform_and_clip & 0x0000_ffff != 0 {
        return None;
    }
    let [x0, y0, x1, y1] = quad.bounds;
    let width = x1 - x0;
    let height = y1 - y0;
    if ![x0, y0, x1, y1, width, height]
        .iter()
        .all(|value| value.is_finite())
        || width <= 0.0
        || height <= 0.0
    {
        return None;
    }
    let retained = RetainedQuad {
        bounds: [x0, y0, width, height],
        corner_radii: quad.corner_radii_q2.map(|radius| f32::from(radius) * 0.25),
        border_widths: quad.border_widths_q2.map(|border| f32::from(border) * 0.25),
        bg_color_a: Color(quad.bg_color_a),
        bg_color_b: Color(quad.bg_color_b),
        border_color: Color(quad.border_color),
        transform: TransformId::IDENTITY,
        clip: ClipId::NONE,
        opacity: 1.0,
        blend_mode: BlendMode::SrcOver,
    };
    let mut core = OpaqueCore::from_quad(&retained, Affine2D::IDENTITY)?.bounds();
    core = shrink_for_border(core, quad.border_widths_q2)?;
    let local_clip = u16::try_from(quad.xform_and_clip >> 16).ok()?;
    if local_clip != 0 {
        if plan.draw_segments().len() != 1 {
            return None;
        }
        let clip_id = *plan
            .draw_segments()
            .first()?
            .clip_ids
            .get(usize::from(local_clip))?;
        let clip = plan.clip_rect(clip_id.0)?;
        core = intersection(core, clip);
    }
    (!core.is_empty()).then_some(core)
}

/// Accounts for the inside edge and antialias band of any non-zero border.
fn shrink_for_border(core: DamageRect, borders_q2: [u16; 4]) -> Option<DamageRect> {
    let maximum = borders_q2.into_iter().max().unwrap_or(0);
    if maximum == 0 {
        return Some(core);
    }
    let inset = i64::from(u32::from(maximum).div_ceil(4) + 1);
    let rect = DamageRect::new(
        i32::try_from(i64::from(core.x0) + inset).ok()?,
        i32::try_from(i64::from(core.y0) + inset).ok()?,
        i32::try_from(i64::from(core.x1) - inset).ok()?,
        i32::try_from(i64::from(core.y1) - inset).ok()?,
    );
    (!rect.is_empty()).then_some(rect)
}

/// Builds the full outer pixel bounds, including border width and one antialias pixel.
pub(super) fn conservative_outer_bounds(quad: QuadInstance) -> Option<DamageRect> {
    if quad.xform_and_clip & 0x0000_ffff != 0 {
        return None;
    }
    let [x0, y0, x1, y1] = quad.bounds;
    if ![x0, y0, x1, y1].iter().all(|value| value.is_finite()) || x1 <= x0 || y1 <= y0 {
        return None;
    }
    let border = quad.border_widths_q2.into_iter().max().unwrap_or(0);
    let margin = f64::from(u32::from(border).div_ceil(4) + 1);
    let edges = [
        f64::from(x0).floor() - margin,
        f64::from(y0).floor() - margin,
        f64::from(x1).ceil() + margin,
        f64::from(y1).ceil() + margin,
    ];
    let minimum = f64::from(i32::MIN);
    let maximum = f64::from(i32::MAX);
    if edges
        .iter()
        .any(|edge| !edge.is_finite() || *edge < minimum || *edge > maximum)
    {
        return None;
    }
    Some(DamageRect::new(
        edges[0] as i32,
        edges[1] as i32,
        edges[2] as i32,
        edges[3] as i32,
    ))
}

/// Returns whether one half-open rectangle fully contains another.
pub(super) fn contains(outer: DamageRect, inner: DamageRect) -> bool {
    !outer.is_empty()
        && !inner.is_empty()
        && outer.x0 <= inner.x0
        && outer.y0 <= inner.y0
        && outer.x1 >= inner.x1
        && outer.y1 >= inner.y1
}

/// Intersects two half-open rectangles and preserves empty results.
fn intersection(left: DamageRect, right: DamageRect) -> DamageRect {
    DamageRect::new(
        left.x0.max(right.x0),
        left.y0.max(right.y0),
        left.x1.min(right.x1),
        left.y1.min(right.y1),
    )
}
