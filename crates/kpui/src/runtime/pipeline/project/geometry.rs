// @author kongweiguang

//! Small geometry and revision helpers shared by snapshot and production projection.

use kpui_scene::ClipTable;
use kpui_types::{DevicePx, ImeTargetSnapshot, Point, Rect, Revision};

use crate::runtime::RuntimeError;
use crate::runtime::pipeline::CommittedFrameInput;
use crate::runtime::projection::ProjectedSlot;

/// Chooses the caller-provided revision or the maximum committed scope revision.
pub(super) fn projection_revision(input: &CommittedFrameInput<'_>) -> Revision {
    input.frame_revision.unwrap_or_else(|| {
        input
            .scopes
            .iter()
            .filter_map(|scope| input.kernel.committed_scope_revision(*scope))
            .max()
            .unwrap_or(Revision::INITIAL)
    })
}

/// Converts checked retained clips into the integer clip table used by painter snapshots.
pub(super) fn clip_records_as_damage(clips: &ClipTable) -> Vec<kpui_scene::DamageRect> {
    clips
        .records()
        .iter()
        .map(|clip| {
            let [x, y, width, height] = clip.bounds;
            kpui_scene::DamageRect::new(
                x.floor() as i32,
                y.floor() as i32,
                (x + width).ceil() as i32,
                (y + height).ceil() as i32,
            )
        })
        .collect()
}

/// Snaps one post-signal quad rectangle to integer physical hit and IME bounds.
pub(super) fn snapped_quad_bounds(bounds: [f32; 4]) -> Result<Rect<DevicePx>, RuntimeError> {
    if !bounds.iter().all(|value| value.is_finite()) || bounds[2] < 0.0 || bounds[3] < 0.0 {
        return Err(RuntimeError::InvalidBinding);
    }
    let left = bounds[0].floor() as i32;
    let top = bounds[1].floor() as i32;
    let right = (bounds[0] + bounds[2]).ceil() as i32;
    let bottom = (bounds[1] + bounds[3]).ceil() as i32;
    Ok(Rect {
        origin: Point::new(DevicePx(left), DevicePx(top)),
        size: kpui_types::Size::new(
            DevicePx(right.saturating_sub(left).max(0)),
            DevicePx(bottom.saturating_sub(top).max(0)),
        ),
    })
}

/// Snaps the complete logical viewport once for the scene store.
pub(super) fn physical_viewport(
    input: &CommittedFrameInput<'_>,
) -> Result<Rect<DevicePx>, RuntimeError> {
    let width = input
        .scale_factor
        .snap_edge(f64::from(input.viewport.width.0))
        .map_err(|_| RuntimeError::InvalidBinding)?
        .0;
    let height = input
        .scale_factor
        .snap_edge(f64::from(input.viewport.height.0))
        .map_err(|_| RuntimeError::InvalidBinding)?
        .0;
    Ok(Rect {
        origin: Point::new(DevicePx(0), DevicePx(0)),
        size: kpui_types::Size::new(DevicePx(width), DevicePx(height)),
    })
}

/// Captures the focused scope's final snapped rectangle for the platform input method.
pub(super) fn make_ime_target(
    input: &CommittedFrameInput<'_>,
    scope: kpui_types::ScopeId,
    slots: &[ProjectedSlot],
) -> Option<ImeTargetSnapshot> {
    let session_id = input.interaction.ime_session_id?;
    let focused = input.interaction.focused?;
    let physical = slots.iter().find(|slot| slot.node_id == focused)?.bounds;
    let scale = input.scale_factor.value() as f32;
    if !scale.is_finite() || scale <= 0.0 {
        return None;
    }
    let composition = Rect::from_xywh(
        physical.origin.x.0 as f32 / scale,
        physical.origin.y.0 as f32 / scale,
        physical.size.width.0 as f32 / scale,
        physical.size.height.0 as f32 / scale,
    );
    let offset = input
        .interaction
        .ime_caret_offset
        .unwrap_or(Point::new(kpui_types::Px(0.0), kpui_types::Px(0.0)));
    let caret_x =
        (composition.origin.x.0 + offset.x.0).clamp(composition.origin.x.0, composition.max_x());
    let caret_y =
        (composition.origin.y.0 + offset.y.0).clamp(composition.origin.y.0, composition.max_y());
    let caret = Rect::from_xywh(caret_x, caret_y, 1.0 / scale, composition.size.height.0);
    Some(ImeTargetSnapshot::new(
        session_id,
        composition,
        caret,
        input
            .kernel
            .committed_scope_revision(scope)
            .unwrap_or(Revision::INITIAL),
    ))
}
