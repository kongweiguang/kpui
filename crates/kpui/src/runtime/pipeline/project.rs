// @author kongweiguang

//! Shared committed projection, scene barriers, and deterministic batching assembly.

use kpui_scene::{CommitDelta, FramePlan, SceneInput};
use kpui_types::{Color, DevicePx, ImeTargetSnapshot, Point, Rect, Revision, Size};

use super::scene;
use super::{
    CommittedFrameInput, DerivedFrameSnapshot, FramePipeline, HitRegion, ScopeProjectionRange,
};
use crate::runtime::projection::{ProjectionCapture, ProjectionContext};
use crate::runtime::{RuntimeError, frame, presentation};

struct ProjectionOutput {
    layout_boxes: Vec<(kpui_types::NodeId, kpui_layout::LayoutBox)>,
    snapped_bounds: Vec<(kpui_types::NodeId, Rect<DevicePx>)>,
    hit_regions: Vec<HitRegion>,
    quads: Vec<kpui_scene::QuadInstance>,
}

/// Rebuilds all derived output from committed slots while reusing only pipeline-owned scratch.
pub(super) fn project_snapshot(
    pipeline: &mut FramePipeline,
    input: &CommittedFrameInput<'_>,
) -> Result<DerivedFrameSnapshot, RuntimeError> {
    reset_scratch(pipeline);
    let slot_count = input.kernel.live_slot_count();
    let mut output = ProjectionOutput {
        layout_boxes: Vec::with_capacity(slot_count),
        snapped_bounds: Vec::with_capacity(slot_count),
        hit_regions: Vec::with_capacity(slot_count),
        quads: Vec::with_capacity(slot_count),
    };
    project_scopes(pipeline, input, &mut output)?;

    let revision = projection_revision(input);
    let clear_color = input
        .palette
        .get(kpui_style::ThemeTokenId::BACKGROUND)
        .unwrap_or(Color::BLACK);
    let painter_plan = build_painter_plan(pipeline, input, &mut output, clear_color, revision)?;
    let (painter_plan, frame_plan) =
        build_scene_plan(pipeline, input, painter_plan, clear_color, revision)?;
    let ime_target = make_ime_target(input, &output.snapped_bounds, &pipeline.scope_ranges);
    Ok(DerivedFrameSnapshot {
        layout_boxes: output.layout_boxes,
        snapped_bounds: output.snapped_bounds,
        hit_regions: output.hit_regions,
        ime_target,
        painter_plan,
        frame_plan,
        scale_factor: input.scale_factor,
    })
}

/// Projects every committed scope into logical geometry and painter-ordered quads.
fn project_scopes(
    pipeline: &mut FramePipeline,
    input: &CommittedFrameInput<'_>,
    output: &mut ProjectionOutput,
) -> Result<(), RuntimeError> {
    let context = ProjectionContext {
        kernel: input.kernel,
        styles: input.styles,
        palette: input.palette,
        viewport: input.viewport,
        scale: input.scale_factor,
        text_backend: input.text_backend,
        interaction: &input.interaction,
    };
    for (scope_index, scope) in input.scopes.iter().copied().enumerate() {
        let tile = super::super::projection::tile_geometry(
            input.viewport,
            input.scale_factor,
            scope_index,
            input.tile_columns,
        )?;
        let first_quad = output.quads.len();
        let mut capture = ProjectionCapture {
            layout_boxes: &mut output.layout_boxes,
            snapped_bounds: &mut output.snapped_bounds,
            hit_regions: &mut output.hit_regions,
            slot_scratch: &mut pipeline.slot_scratch,
            clip_scratch: &mut pipeline.clip_scratch,
        };
        super::super::projection::append_scope_projection(
            &mut pipeline.layout,
            scope,
            &context,
            tile,
            &mut output.quads,
            Some(&mut capture),
        )?;
        let slot_start = pipeline.projected_slots.len();
        pipeline
            .projected_slots
            .extend_from_slice(&pipeline.slot_scratch);
        pipeline.scope_ranges.push(ScopeProjectionRange {
            scope,
            scope_index,
            first_quad,
            slot_start,
            slot_count: pipeline.slot_scratch.len(),
        });
    }
    Ok(())
}

/// Applies signal values and refreshes geometry used by hit and IME snapshots.
fn build_painter_plan(
    pipeline: &mut FramePipeline,
    input: &CommittedFrameInput<'_>,
    output: &mut ProjectionOutput,
    clear_color: Color,
    revision: Revision,
) -> Result<FramePlan, RuntimeError> {
    let mut painter_plan = frame::make_frame_plan(
        core::mem::take(&mut output.quads),
        input.viewport,
        input.scale_factor,
        clear_color,
        revision,
    )?;
    build_signal_scratch(pipeline, input, painter_plan.quads())?;
    presentation::apply_projected_signals_to_plan(
        &mut painter_plan,
        &pipeline.binding_scratch,
        input.signals,
    )?;
    refresh_projected_geometry(
        pipeline,
        &painter_plan,
        &mut output.snapped_bounds,
        &mut output.hit_regions,
    )?;
    Ok(painter_plan)
}

/// Builds retained scene operations and the final frame plan for one projected snapshot.
fn build_scene_plan(
    pipeline: &mut FramePipeline,
    input: &CommittedFrameInput<'_>,
    mut painter_plan: FramePlan,
    clear_color: Color,
    revision: Revision,
) -> Result<(FramePlan, FramePlan), RuntimeError> {
    let viewport = physical_viewport(input)?;
    for index in 0..pipeline.scope_ranges.len() {
        let range = pipeline.scope_ranges[index];
        let tile = super::super::projection::tile_geometry(
            input.viewport,
            input.scale_factor,
            range.scope_index,
            input.tile_columns,
        )?;
        scene::append_scope_scene(pipeline, range, tile, viewport, &painter_plan)?;
    }

    painter_plan = painter_plan
        .with_ops(pipeline.painter_ops.clone())
        .with_clips(clip_records_as_damage(&pipeline.clips));
    for (layer, opacity) in pipeline.layer_opacities.iter().copied() {
        painter_plan = painter_plan.with_layer_opacity(layer, opacity);
    }
    pipeline.scene.set_clear_color(clear_color);
    let scene_input = SceneInput::new(
        kpui_types::SurfaceId::INVALID,
        viewport,
        &pipeline.scene_items,
        &pipeline.transforms,
        &pipeline.clips,
    )
    .with_barriers(&pipeline.barriers);
    let delta = CommitDelta::new().with_revision(revision);
    pipeline
        .scene
        .update(&scene_input, &delta)
        .map_err(RuntimeError::Scene)?;
    let mut frame_plan = pipeline
        .scene
        .plan(kpui_types::SurfaceId::INVALID, viewport)
        .map_err(RuntimeError::Scene)?;
    for (layer, opacity) in pipeline.layer_opacities.iter().copied() {
        frame_plan = frame_plan.with_layer_opacity(layer, opacity);
    }
    Ok((painter_plan, frame_plan))
}

/// Clears only projection-owned scratch; the persistent layout engine and scene store remain owned.
fn reset_scratch(pipeline: &mut FramePipeline) {
    pipeline.scene_items.clear();
    pipeline.barriers.clear();
    pipeline.binding_scratch.clear();
    pipeline.slot_scratch.clear();
    pipeline.projected_slots.clear();
    pipeline.scope_ranges.clear();
    pipeline.clip_scratch.clear();
    pipeline.painter_ops.clear();
    pipeline.layer_opacities.clear();
    pipeline.clips = kpui_scene::ClipTable::new();
    pipeline.transforms = kpui_scene::TransformTable::new();
}

/// Builds the complete binding view from committed scope payloads and the base quad table.
fn build_signal_scratch(
    pipeline: &mut FramePipeline,
    input: &CommittedFrameInput<'_>,
    quads: &[kpui_scene::QuadInstance],
) -> Result<(), RuntimeError> {
    for range in pipeline.scope_ranges.iter().copied() {
        let bindings = input
            .kernel
            .committed_scope_prop_bindings(range.scope)
            .ok_or(RuntimeError::InvalidBinding)?;
        for binding in bindings {
            let target_slot = binding.target_slot as usize;
            if target_slot >= range.slot_count {
                return Err(RuntimeError::InvalidBinding);
            }
            let quad_index = range.first_quad.saturating_add(target_slot);
            let base_bounds = quads
                .get(quad_index)
                .ok_or(RuntimeError::InvalidBinding)?
                .bounds;
            pipeline.binding_scratch.push(presentation::BindingEntry {
                scope: range.scope,
                binding: *binding,
                quad_index,
                base_bounds,
            });
        }
    }
    Ok(())
}

/// Reconciles final signal-mutated quad geometry with owned layout and hit-test snapshots.
fn refresh_projected_geometry(
    pipeline: &mut FramePipeline,
    plan: &FramePlan,
    snapped_bounds: &mut [(kpui_types::NodeId, Rect<DevicePx>)],
    hit_regions: &mut [HitRegion],
) -> Result<(), RuntimeError> {
    for range in pipeline.scope_ranges.iter().copied() {
        for slot_index in 0..range.slot_count {
            let output_index = range.slot_start.saturating_add(slot_index);
            let quad_index = range.first_quad.saturating_add(slot_index);
            let quad = plan
                .quads()
                .get(quad_index)
                .ok_or(RuntimeError::InvalidBinding)?;
            let bounds = snapped_quad_bounds(quad.bounds)?;
            let slot = pipeline
                .projected_slots
                .get_mut(output_index)
                .ok_or(RuntimeError::InvalidBinding)?;
            slot.bounds = bounds;
            slot.clipped_bounds = scene::intersect_rect(bounds, slot.clip_bounds);
            let layout_entry = snapped_bounds
                .get_mut(output_index)
                .ok_or(RuntimeError::InvalidBinding)?;
            layout_entry.1 = bounds;
            let hit = hit_regions
                .get_mut(output_index)
                .ok_or(RuntimeError::InvalidBinding)?;
            hit.bounds = slot.clipped_bounds;
            hit.is_visible = slot.is_visible && !scene::is_empty(slot.clipped_bounds);
        }
    }
    Ok(())
}

/// Returns the maximum committed scope revision for deterministic cold and warm projections.
fn projection_revision(input: &CommittedFrameInput<'_>) -> Revision {
    input
        .scopes
        .iter()
        .filter_map(|scope| input.kernel.committed_scope_revision(*scope))
        .max()
        .unwrap_or(Revision::INITIAL)
}

/// Snaps the physical viewport dimensions once for both frame plans.
fn physical_viewport(input: &CommittedFrameInput<'_>) -> Result<Rect<DevicePx>, RuntimeError> {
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
        size: Size::new(DevicePx(width), DevicePx(height)),
    })
}

/// Converts all retained clip records into the integer clip table consumed by legacy operations.
fn clip_records_as_damage(clips: &kpui_scene::ClipTable) -> Vec<kpui_scene::DamageRect> {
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

/// Snaps a potentially signal-offset quad to an integer outer bound for hit and IME snapshots.
fn snapped_quad_bounds(bounds: [f32; 4]) -> Result<Rect<DevicePx>, RuntimeError> {
    if !bounds.iter().all(|value| value.is_finite()) || bounds[2] < 0.0 || bounds[3] < 0.0 {
        return Err(RuntimeError::InvalidBinding);
    }
    let left = bounds[0].floor() as i32;
    let top = bounds[1].floor() as i32;
    let right = (bounds[0] + bounds[2]).ceil() as i32;
    let bottom = (bounds[1] + bounds[3]).ceil() as i32;
    Ok(Rect {
        origin: Point::new(DevicePx(left), DevicePx(top)),
        size: Size::new(
            DevicePx(right.saturating_sub(left).max(0)),
            DevicePx(bottom.saturating_sub(top).max(0)),
        ),
    })
}

/// Projects focused snapped geometry into the platform-neutral IME snapshot contract.
fn make_ime_target(
    input: &CommittedFrameInput<'_>,
    snapped_bounds: &[(kpui_types::NodeId, Rect<DevicePx>)],
    ranges: &[ScopeProjectionRange],
) -> Option<ImeTargetSnapshot> {
    let session_id = input.interaction.ime_session_id?;
    let focused = input.interaction.focused?;
    let index = snapped_bounds
        .iter()
        .position(|(node, _)| *node == focused)?;
    let (_, physical) = snapped_bounds.get(index)?;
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
    let caret_width = 1.0 / scale;
    let caret = Rect::from_xywh(caret_x, caret_y, caret_width, composition.size.height.0);
    let revision = ranges
        .iter()
        .find(|range| index >= range.slot_start && index < range.slot_start + range.slot_count)
        .and_then(|range| input.kernel.committed_scope_revision(range.scope))
        .unwrap_or(Revision::INITIAL);
    Some(ImeTargetSnapshot::new(
        session_id,
        composition,
        caret,
        revision,
    ))
}
