// @author kongweiguang

//! Shared committed projection, sparse scene assembly, and checked frame plans.

mod geometry;

use geometry::{
    clip_records_as_damage, make_ime_target, physical_viewport, projection_revision,
    snapped_quad_bounds,
};
use kpui_scene::{CommitDelta, FramePlan, HitEntry, HitIndex, SceneInput};
use kpui_types::{Color, DevicePx, ImeTargetSnapshot, Rect, Revision};

use super::scene;
use super::{CommittedFrameInput, DerivedFrameSnapshot, FramePipeline, HitRegion};
use crate::runtime::projection::{ProjectionCapture, ProjectionContext};
use crate::runtime::{RuntimeError, frame, presentation};

struct ProjectionOutput {
    layout_boxes: Vec<(kpui_types::NodeId, kpui_layout::LayoutBox)>,
    snapped_bounds: Vec<(kpui_types::NodeId, Rect<DevicePx>)>,
    hit_regions: Vec<HitRegion>,
    quads: Vec<kpui_scene::QuadInstance>,
}

struct ProjectedFrame {
    output: ProjectionOutput,
    painter_plan: Option<FramePlan>,
    frame_plan: FramePlan,
    ime_target: Option<ImeTargetSnapshot>,
    hit_bounds: Vec<Rect<DevicePx>>,
    hit_index: HitIndex,
}

/// Builds the full immutable layout, interaction, IME, and render snapshot.
pub(super) fn project_snapshot(
    pipeline: &mut FramePipeline,
    input: &CommittedFrameInput<'_>,
) -> Result<DerivedFrameSnapshot, RuntimeError> {
    let projected = project(pipeline, input, true)?;
    let painter_plan = projected.painter_plan.ok_or(RuntimeError::InvalidBinding)?;
    Ok(DerivedFrameSnapshot {
        layout_boxes: projected.output.layout_boxes,
        snapped_bounds: projected.output.snapped_bounds,
        hit_bounds: projected.hit_bounds,
        hit_index: projected.hit_index,
        presentation_targets: projected.frame_plan.presentation_targets().to_vec(),
        primitive_spans: projected.frame_plan.primitive_spans().to_vec(),
        ime_target: projected.ime_target,
        painter_plan,
        frame_plan: projected.frame_plan,
        scale_factor: input.scale_factor,
    })
}

/// Builds only retained scene output for the production runtime hot path.
pub(super) fn project_frame_plan(
    pipeline: &mut FramePipeline,
    input: &CommittedFrameInput<'_>,
) -> Result<FramePlan, RuntimeError> {
    Ok(project(pipeline, input, false)?.frame_plan)
}

/// Runs one scope at a time and keeps snapshot-only collections behind an explicit capture flag.
fn project(
    pipeline: &mut FramePipeline,
    input: &CommittedFrameInput<'_>,
    capture_snapshot: bool,
) -> Result<ProjectedFrame, RuntimeError> {
    reset_scratch(pipeline);
    let slot_count = if capture_snapshot {
        input.kernel.live_slot_count()
    } else {
        0
    };
    let mut output = ProjectionOutput {
        layout_boxes: Vec::with_capacity(slot_count),
        snapped_bounds: Vec::with_capacity(slot_count),
        hit_regions: Vec::new(),
        quads: Vec::new(),
    };
    let revision = projection_revision(input);
    let clear_color = input
        .palette
        .get(kpui_style::ThemeTokenId::BACKGROUND)
        .unwrap_or(Color::BLACK);
    let viewport = physical_viewport(input)?;
    let mut ime_target = None;
    project_scopes(
        pipeline,
        input,
        &mut output,
        revision,
        viewport,
        capture_snapshot,
        &mut ime_target,
    )?;
    let painter_plan = if capture_snapshot {
        Some(make_painter_plan(
            pipeline,
            input,
            &output,
            clear_color,
            revision,
        )?)
    } else {
        None
    };
    let frame_plan = build_scene_plan(pipeline, input, clear_color, revision)?;
    let hit_bounds = output
        .hit_regions
        .iter()
        .map(|region| region.bounds)
        .collect::<Vec<_>>();
    let hit_entries = output
        .hit_regions
        .iter()
        .enumerate()
        .filter(|(_, region)| region.is_visible)
        .map(|(index, region)| {
            Ok(HitEntry {
                node: region.node_id,
                layout_index: u32::try_from(index).map_err(|_| RuntimeError::InvalidBinding)?,
                paint_order: u32::try_from(index).map_err(|_| RuntimeError::InvalidBinding)?,
            })
        })
        .collect::<Result<Vec<_>, RuntimeError>>()?;
    let hit_index = HitIndex::new(hit_entries, &hit_bounds).map_err(RuntimeError::Scene)?;
    pipeline.current_hit_bounds.clone_from(&hit_bounds);
    pipeline.current_hit_index.clone_from(&hit_index);
    Ok(ProjectedFrame {
        output,
        painter_plan,
        frame_plan,
        ime_target,
        hit_bounds,
        hit_index,
    })
}

/// Projects, signals, clips, and appends each scope before reusing the local slot scratch.
fn project_scopes(
    pipeline: &mut FramePipeline,
    input: &CommittedFrameInput<'_>,
    output: &mut ProjectionOutput,
    revision: Revision,
    viewport: Rect<DevicePx>,
    capture_snapshot: bool,
    ime_target: &mut Option<ImeTargetSnapshot>,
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
        let quad_start = output.quads.len();
        let snapped_start = output.snapped_bounds.len();
        pipeline.slot_scratch.clear();
        {
            let mut capture = ProjectionCapture {
                layout_boxes: capture_snapshot.then_some(&mut output.layout_boxes),
                snapped_bounds: capture_snapshot.then_some(&mut output.snapped_bounds),
                slot_scratch: &mut pipeline.slot_scratch,
                clip_scratch: &mut pipeline.clip_scratch,
            };
            super::super::projection::append_scope_projection(
                &mut pipeline.layout,
                scope,
                &context,
                tile,
                &mut output.quads,
                &mut capture,
            )?;
        }
        let binding_start = pipeline.binding_scratch.len();
        build_scope_signal_scratch(pipeline, input, scope, revision, &output.quads)?;
        presentation::apply_projected_signals_to_quads(
            &mut output.quads,
            pipeline
                .binding_scratch
                .get(binding_start..)
                .ok_or(RuntimeError::InvalidBinding)?,
            input.signals,
        )?;
        refresh_scope_geometry(
            pipeline,
            output,
            quad_start,
            snapped_start,
            capture_snapshot,
        )?;
        if ime_target.is_none() {
            *ime_target = make_ime_target(input, scope, &pipeline.slot_scratch);
        }
        scene::append_scope_scene(pipeline, tile, viewport, &output.quads, capture_snapshot)?;
    }
    Ok(())
}

/// Adds signal targets for one scope using owner IDs and absolute quad indices.
fn build_scope_signal_scratch(
    pipeline: &mut FramePipeline,
    input: &CommittedFrameInput<'_>,
    scope: kpui_types::ScopeId,
    revision: Revision,
    quads: &[kpui_scene::QuadInstance],
) -> Result<(), RuntimeError> {
    let bindings = input
        .kernel
        .committed_scope_prop_bindings(scope)
        .ok_or(RuntimeError::InvalidBinding)?;
    for binding in bindings {
        let slot_index =
            usize::try_from(binding.target_slot).map_err(|_| RuntimeError::InvalidBinding)?;
        let projected = pipeline
            .slot_scratch
            .get(slot_index)
            .ok_or(RuntimeError::InvalidBinding)?;
        let quad_index = projected.quad_index.ok_or(RuntimeError::InvalidBinding)?;
        let base_bounds = quads
            .get(quad_index)
            .ok_or(RuntimeError::InvalidBinding)?
            .bounds;
        let first_span =
            u32::try_from(pipeline.span_scratch.len()).map_err(|_| RuntimeError::InvalidBinding)?;
        let span = kpui_scene::PrimitiveSpan::new(
            u32::try_from(quad_index).map_err(|_| RuntimeError::InvalidBinding)?,
            1,
            0,
            kpui_scene::PrimitiveKind::Quad,
            kpui_scene::PaintRole::Dynamic,
        );
        let target = kpui_scene::PresentationTargetId::new(
            scope,
            projected.node_id,
            revision.get(),
            first_span,
            1,
            kpui_types::TransformId::IDENTITY,
        );
        pipeline.target_scratch.push(target);
        pipeline.span_scratch.push(span);
        pipeline.binding_scratch.push(presentation::BindingEntry {
            scope,
            binding: *binding,
            target: Some(target),
            span: Some(span),
            base_bounds,
        });
    }
    Ok(())
}

/// Refreshes one scope's clipped geometry, snapshot bounds, inspect bounds, and interactive hits.
fn refresh_scope_geometry(
    pipeline: &mut FramePipeline,
    output: &mut ProjectionOutput,
    quad_start: usize,
    snapped_start: usize,
    capture_snapshot: bool,
) -> Result<(), RuntimeError> {
    for index in 0..pipeline.slot_scratch.len() {
        let slot = pipeline
            .slot_scratch
            .get_mut(index)
            .ok_or(RuntimeError::InvalidBinding)?;
        let bounds = if let Some(quad_index) = slot.quad_index {
            if quad_index < quad_start {
                return Err(RuntimeError::InvalidBinding);
            }
            let quad = output
                .quads
                .get(quad_index)
                .ok_or(RuntimeError::InvalidBinding)?;
            snapped_quad_bounds(quad.bounds)?
        } else {
            slot.bounds
        };
        slot.bounds = bounds;
        slot.clipped_bounds = scene::intersect_rect(bounds, slot.clip_bounds);
        if capture_snapshot {
            let output_index = snapped_start
                .checked_add(index)
                .ok_or(RuntimeError::InvalidBinding)?;
            let entry = output
                .snapped_bounds
                .get_mut(output_index)
                .ok_or(RuntimeError::InvalidBinding)?;
            entry.1 = bounds;
        }
        #[cfg(feature = "inspect")]
        pipeline.inspect_bounds.push((slot.node_id, bounds));
        if slot.is_interactive {
            output.hit_regions.push(HitRegion {
                node_id: slot.node_id,
                bounds: slot.clipped_bounds,
                is_visible: slot.is_visible && !scene::is_empty(slot.clipped_bounds),
            });
        }
    }
    Ok(())
}

/// Builds the declaration-order compatibility plan only for callers requesting a full snapshot.
fn make_painter_plan(
    pipeline: &FramePipeline,
    input: &CommittedFrameInput<'_>,
    output: &ProjectionOutput,
    clear_color: Color,
    revision: Revision,
) -> Result<FramePlan, RuntimeError> {
    let mut painter_plan = frame::make_frame_plan(
        output.quads.clone(),
        input.viewport,
        input.scale_factor,
        clear_color,
        revision,
    )?
    .with_ops(pipeline.painter_ops.clone())
    .with_clips(clip_records_as_damage(&pipeline.clips));
    for (layer, opacity) in pipeline.layer_opacities.iter().copied() {
        painter_plan = painter_plan.with_layer_opacity(layer, opacity);
    }
    Ok(painter_plan)
}

/// Builds retained scene operations and a full-viewport compatibility frame after scope streaming.
fn build_scene_plan(
    pipeline: &mut FramePipeline,
    input: &CommittedFrameInput<'_>,
    clear_color: Color,
    revision: Revision,
) -> Result<FramePlan, RuntimeError> {
    remap_presentation_spans(pipeline)?;
    let viewport = physical_viewport(input)?;
    pipeline.scene.set_clear_color(clear_color);
    let scene_input = SceneInput::new(
        kpui_types::SurfaceId::INVALID,
        viewport,
        &pipeline.scene_items,
        &pipeline.transforms,
        &pipeline.clips,
    )
    .with_barriers(&pipeline.barriers)
    .with_presentation_targets(&pipeline.target_scratch, &pipeline.span_scratch);
    let delta = CommitDelta::new()
        .with_revision(revision)
        .with_full_damage();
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
    pipeline.target_scratch = frame_plan.presentation_targets().to_vec();
    pipeline.span_scratch = frame_plan.primitive_spans().to_vec();
    Ok(frame_plan)
}

/// Resolves each presentation owner to its pre-batching scene primitive.
fn remap_presentation_spans(pipeline: &mut FramePipeline) -> Result<(), RuntimeError> {
    for binding in &mut pipeline.binding_scratch {
        let target = binding.target.ok_or(RuntimeError::InvalidBinding)?;
        let source = pipeline
            .scene_items
            .iter()
            .position(|item| item.owner() == Some(target.owner()))
            .ok_or(RuntimeError::InvalidBinding)?;
        let source_index = u32::try_from(source).map_err(|_| RuntimeError::InvalidBinding)?;
        let item = pipeline
            .scene_items
            .get(source)
            .ok_or(RuntimeError::InvalidBinding)?;
        let span = kpui_scene::PrimitiveSpan::new(
            source_index,
            1,
            0,
            item.kind,
            kpui_scene::PaintRole::Dynamic,
        );
        let span_index =
            usize::try_from(target.first_span()).map_err(|_| RuntimeError::InvalidBinding)?;
        let slot = pipeline
            .span_scratch
            .get_mut(span_index)
            .ok_or(RuntimeError::InvalidBinding)?;
        *slot = span;
        binding.span = Some(span);
    }
    Ok(())
}

/// Clears scratch records while retaining only reusable per-scope capacities.
fn reset_scratch(pipeline: &mut FramePipeline) {
    pipeline.target_scratch.clear();
    pipeline.span_scratch.clear();
    pipeline.scene_items.clear();
    pipeline.barriers.clear();
    pipeline.binding_scratch.clear();
    pipeline.slot_scratch.clear();
    pipeline.clip_scratch.clear();
    pipeline.painter_ops.clear();
    pipeline.layer_opacities.clear();
    pipeline.clips = kpui_scene::ClipTable::new();
    pipeline.transforms = kpui_scene::TransformTable::new();
    pipeline.current_hit_bounds.clear();
    #[cfg(feature = "inspect")]
    pipeline.inspect_bounds.clear();
}
