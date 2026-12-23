// @author kongweiguang

//! Painter-order scene assembly with explicit clip and group-opacity barriers.

use kpui_kernel::Slot;
use kpui_scene::{
    ClipRecord, ClipTable, FramePlan, LayerId, PrimitiveRange, RenderOp, RetainedQuad,
    SceneBarrier, SceneItem,
};
use kpui_types::{Color, DevicePx, Point, Rect, Size};

use super::{FramePipeline, ScopeProjectionRange};
use crate::runtime::RuntimeError;
use crate::runtime::projection::{ProjectedSlot, TileGeometry};

struct SceneBuild<'a> {
    items: &'a mut Vec<SceneItem>,
    barriers: &'a mut Vec<SceneBarrier>,
    painter_ops: &'a mut Vec<RenderOp>,
    layer_opacities: &'a mut Vec<(LayerId, f32)>,
    clips: &'a mut ClipTable,
}

/// Produces the strict painter order and records matching scene barriers for one scope.
pub(super) fn append_scope_scene(
    pipeline: &mut FramePipeline,
    range: ScopeProjectionRange,
    tile: TileGeometry,
    viewport: Rect<DevicePx>,
    painter_plan: &FramePlan,
) -> Result<(), RuntimeError> {
    let FramePipeline {
        projected_slots,
        scene_items,
        barriers,
        painter_ops,
        layer_opacities,
        clips,
        ..
    } = pipeline;
    let mut build = SceneBuild {
        items: scene_items,
        barriers,
        painter_ops,
        layer_opacities,
        clips,
    };
    let tile_rect = Rect {
        origin: Point::new(DevicePx(tile.origin_x), DevicePx(tile.origin_y)),
        size: Size::new(DevicePx(tile.width), DevicePx(tile.height)),
    };
    let scope_clip = intersect_rect(viewport, tile_rect);
    let mut active_clip = kpui_types::ClipId::NONE;
    if !is_empty(scope_clip) {
        active_clip = insert_clip(build.clips, scope_clip)?;
        push_barrier(&mut build, RenderOp::PushClip(active_clip));
    }
    let local_slots = projected_slots
        .get(range.slot_start..range.slot_start.saturating_add(range.slot_count))
        .ok_or(RuntimeError::InvalidBinding)?;
    for (index, slot) in local_slots.iter().enumerate() {
        if slot.parent_index.is_none() {
            append_slot_scene(
                &mut build,
                local_slots,
                index,
                range.first_quad,
                active_clip,
                painter_plan,
            )?;
        }
    }
    if active_clip != kpui_types::ClipId::NONE {
        push_barrier(&mut build, RenderOp::PopClip);
    }
    Ok(())
}

/// Emits one slot and descendants with group opacity and scroll clipping preserved.
fn append_slot_scene(
    build: &mut SceneBuild<'_>,
    slots: &[ProjectedSlot],
    index: usize,
    first_quad: usize,
    parent_clip: kpui_types::ClipId,
    painter_plan: &FramePlan,
) -> Result<(), RuntimeError> {
    let slot = *slots.get(index).ok_or(RuntimeError::InvalidBinding)?;
    if !slot.is_visible || is_empty(slot.clipped_bounds) {
        return Ok(());
    }
    let quad_index = first_quad.saturating_add(index);
    let quad = painter_plan
        .quads()
        .get(quad_index)
        .ok_or(RuntimeError::InvalidBinding)?;
    let layer = if slot.opacity < 1.0 {
        let id = u32::try_from(quad_index).map_err(|_| RuntimeError::InvalidBinding)?;
        let layer = LayerId(id);
        push_barrier(build, RenderOp::BeginLayer(layer));
        build.layer_opacities.push((layer, slot.opacity));
        Some(layer)
    } else {
        None
    };
    let bounds = kpui_scene::Bounds::from_xywh(
        quad.bounds[0],
        quad.bounds[1],
        quad.bounds[2],
        quad.bounds[3],
    )
    .ok_or(RuntimeError::InvalidBinding)?;
    build.items.push(SceneItem::quad(
        bounds,
        retained_quad(quad, parent_clip, slot.opacity),
    ));
    let start = u32::try_from(quad_index).map_err(|_| RuntimeError::InvalidBinding)?;
    build
        .painter_ops
        .push(RenderOp::Draw(PrimitiveRange { start, count: 1 }));

    let mut child_clip = parent_clip;
    if slot.is_scroll {
        child_clip = insert_clip(build.clips, slot.clipped_bounds)?;
        push_barrier(build, RenderOp::PushClip(child_clip));
    }
    append_slot_children(
        build,
        slots,
        slot.first_child,
        first_quad,
        child_clip,
        painter_plan,
    )?;
    if slot.is_scroll {
        push_barrier(build, RenderOp::PopClip);
    }
    if let Some(layer) = layer {
        push_barrier(build, RenderOp::EndLayer(layer));
        push_barrier(build, RenderOp::Composite(layer));
    }
    Ok(())
}

/// Walks a linked child chain while keeping its parent clip and layer scope active.
fn append_slot_children(
    build: &mut SceneBuild<'_>,
    slots: &[ProjectedSlot],
    first_child: u32,
    first_quad: usize,
    parent_clip: kpui_types::ClipId,
    painter_plan: &FramePlan,
) -> Result<(), RuntimeError> {
    let mut current = first_child;
    while current != Slot::NONE_INDEX {
        let index = usize::try_from(current).map_err(|_| RuntimeError::InvalidBinding)?;
        let child = slots.get(index).ok_or(RuntimeError::InvalidBinding)?;
        append_slot_scene(build, slots, index, first_quad, parent_clip, painter_plan)?;
        current = child.next_sibling;
    }
    Ok(())
}

/// Appends a scene barrier at the current item boundary to both frame plans.
fn push_barrier(build: &mut SceneBuild<'_>, op: RenderOp) {
    build.barriers.push(SceneBarrier {
        before_item: build.items.len(),
        op,
    });
    build.painter_ops.push(op);
}

/// Inserts a checked axis-aligned physical clip and returns its full-width identity.
fn insert_clip(
    clips: &mut ClipTable,
    bounds: Rect<DevicePx>,
) -> Result<kpui_types::ClipId, RuntimeError> {
    if is_empty(bounds) {
        return Err(RuntimeError::InvalidBinding);
    }
    clips
        .insert(ClipRecord {
            bounds: [
                bounds.origin.x.0 as f32,
                bounds.origin.y.0 as f32,
                bounds.size.width.0 as f32,
                bounds.size.height.0 as f32,
            ],
            corner_radii: [0.0; 4],
        })
        .map_err(RuntimeError::Scene)
}

/// Converts the projected upload quad into its retained logical counterpart.
fn retained_quad(
    quad: &kpui_scene::QuadInstance,
    clip: kpui_types::ClipId,
    opacity: f32,
) -> RetainedQuad {
    RetainedQuad {
        bounds: quad.bounds,
        corner_radii: quad.corner_radii_q2.map(|value| f32::from(value) * 0.25),
        border_widths: quad.border_widths_q2.map(|value| f32::from(value) * 0.25),
        bg_color_a: Color(quad.bg_color_a),
        bg_color_b: Color(quad.bg_color_b),
        border_color: Color(quad.border_color),
        transform: kpui_types::TransformId::IDENTITY,
        clip,
        opacity,
        blend_mode: kpui_scene::BlendMode::SrcOver,
    }
}

/// Intersects physical rectangles using widened edge arithmetic.
pub(super) fn intersect_rect(left: Rect<DevicePx>, right: Rect<DevicePx>) -> Rect<DevicePx> {
    let x0 = i64::from(left.origin.x.0).max(i64::from(right.origin.x.0));
    let y0 = i64::from(left.origin.y.0).max(i64::from(right.origin.y.0));
    let x1 = (i64::from(left.origin.x.0) + i64::from(left.size.width.0))
        .min(i64::from(right.origin.x.0) + i64::from(right.size.width.0));
    let y1 = (i64::from(left.origin.y.0) + i64::from(left.size.height.0))
        .min(i64::from(right.origin.y.0) + i64::from(right.size.height.0));
    if x1 <= x0 || y1 <= y0 {
        return Rect {
            origin: Point::new(DevicePx(x0 as i32), DevicePx(y0 as i32)),
            size: Size::new(DevicePx(0), DevicePx(0)),
        };
    }
    Rect {
        origin: Point::new(DevicePx(x0 as i32), DevicePx(y0 as i32)),
        size: Size::new(DevicePx((x1 - x0) as i32), DevicePx((y1 - y0) as i32)),
    }
}

/// Returns whether a physical rectangle has no positive area.
pub(super) fn is_empty(rect: Rect<DevicePx>) -> bool {
    rect.size.width.0 <= 0 || rect.size.height.0 <= 0
}
