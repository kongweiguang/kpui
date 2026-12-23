// @author kongweiguang

//! Frame-plan operation ordering, scissor clipping, and isolated layer composition.

use super::upload::{self, DrawContext, ScissorRect};
use super::{AtlasPage, RenderTarget, create_target};
use crate::com::{
    ComPtr, bind_blend_state, bind_composite_resources, bind_composite_shaders, bind_render_target,
    bind_vertex_constant, clear_target, draw,
};
use crate::device::NativeDevice;
use crate::pipelines::PipelineSet;
use kpui_scene::{FramePlan, LayerId, PrimitiveKind, PrimitiveRange, RenderOp, TransformClass};
use kpui_types::ClipId;

const E_INVALIDARG: i32 = 0x8007_0057u32 as i32;
const E_UNSUPPORTED_TRANSFORM: i32 = 0x8000_4001u32 as i32;

/// Borrowed frame inputs shared across the painter-order operation walk.
pub(super) struct PlanInput<'a> {
    pub(super) device: &'a NativeDevice,
    pub(super) pipelines: &'a PipelineSet,
    pub(super) scissor_state: &'a ComPtr,
    pub(super) root_view: &'a ComPtr,
    pub(super) glyph_pages: &'a [(u16, AtlasPage)],
    pub(super) sprite_pages: &'a [(u16, AtlasPage)],
    pub(super) plan: &'a FramePlan,
    pub(super) width: u32,
    pub(super) height: u32,
}

struct LayerFrame {
    id: LayerId,
    target: RenderTarget,
    clip_prefix: Vec<ClipId>,
    clip_depth: usize,
}

struct LayerState<'a> {
    input: PlanInput<'a>,
    layers: Vec<LayerFrame>,
    active: Vec<LayerId>,
    completed: Vec<LayerId>,
    clip_stack: Vec<ClipId>,
    scissor_stack: Vec<ScissorRect>,
    scissor: ScissorRect,
}

/// Clears the target and consumes supported ops in painter order with clip-stack validation.
pub(super) fn execute_plan(input: PlanInput<'_>) -> Result<(), i32> {
    let clear = upload::rgba_f32(input.plan.clear_color());
    let full = ScissorRect::full(input.width, input.height);
    bind_render_target(
        &input.device.context,
        input.root_view,
        input.width,
        input.height,
    );
    upload::bind_scissor(&input.device.context, input.scissor_state, full);
    clear_target(&input.device.context, input.root_view, clear);
    let ops = ops_for_plan(input.plan)?;
    let mut state = LayerState {
        input,
        layers: Vec::new(),
        active: Vec::new(),
        completed: Vec::new(),
        clip_stack: Vec::new(),
        scissor_stack: Vec::new(),
        scissor: full,
    };
    for op_index in 0..=ops.len() {
        execute_streams(op_index, &state)?;
        if let Some(op) = ops.get(op_index).copied() {
            execute_op(op_index, op, &mut state)?;
        }
    }
    if !state.active.is_empty()
        || !state.completed.is_empty()
        || !state.clip_stack.is_empty()
        || !state.scissor_stack.is_empty()
    {
        return Err(E_INVALIDARG);
    }
    Ok(())
}

/// Uses a compatibility Draw op only when a typed quad stream does not own that exact range.
fn ops_for_plan(plan: &FramePlan) -> Result<Vec<RenderOp>, i32> {
    if plan
        .draw_streams()
        .iter()
        .any(|stream| stream.op_index as usize > plan.ops().len())
    {
        return Err(E_INVALIDARG);
    }
    if plan.ops().is_empty() && !plan.quads().is_empty() {
        return Ok(vec![RenderOp::Draw(PrimitiveRange {
            start: 0,
            count: u32::try_from(plan.quads().len()).map_err(|_| E_INVALIDARG)?,
        })]);
    }
    Ok(plan.ops().to_vec())
}

/// Executes all typed streams assigned to one operation index using its local remap segment.
fn execute_streams(op_index: usize, state: &LayerState<'_>) -> Result<(), i32> {
    let input = &state.input;
    let target = current_view(input.root_view, &state.layers, state.active.last().copied());
    let active_clips = state.active_clip_suffix();
    let excluded_clips = state.deferred_clip_prefixes();
    for stream in input
        .plan
        .draw_streams()
        .iter()
        .filter(|stream| stream.op_index as usize == op_index)
    {
        let context = DrawContext {
            device: input.device,
            pipelines: input.pipelines,
            target,
            scissor_state: input.scissor_state,
            scissor: state.scissor,
            segment: Some(stream.segment),
            active_clips: &active_clips,
            excluded_clips: &excluded_clips,
            width: input.width,
            height: input.height,
        };
        match stream.kind {
            PrimitiveKind::Quad => upload::draw_quads(context, input.plan, stream.range)?,
            PrimitiveKind::MonoGlyph | PrimitiveKind::ClearTypeGlyph => {
                let can_use_cleartype = stream.kind == PrimitiveKind::ClearTypeGlyph
                    && state.active.is_empty()
                    && active_clips.is_empty()
                    && input.plan.clear_color().is_opaque();
                upload::draw_glyphs(
                    context,
                    input.glyph_pages,
                    input.plan.glyph_instances(),
                    stream.range,
                    stream.kind,
                    can_use_cleartype,
                    input.plan,
                )?;
            }
            PrimitiveKind::ColorSprite => upload::draw_sprites(
                context,
                input.sprite_pages,
                input.plan.sprite_instances(),
                stream.range,
                input.plan,
            )?,
            _ => return Err(E_INVALIDARG),
        }
    }
    Ok(())
}

/// Executes one ordering operation, including paired clip-stack and layer transitions.
fn execute_op(op_index: usize, op: RenderOp, state: &mut LayerState<'_>) -> Result<(), i32> {
    let input = &state.input;
    match op {
        RenderOp::Draw(range) => {
            let has_typed_quad = input.plan.draw_streams().iter().any(|stream| {
                stream.op_index as usize == op_index
                    && stream.kind == PrimitiveKind::Quad
                    && stream.range == range
            });
            if has_typed_quad {
                return Ok(());
            }
            let target = current_view(input.root_view, &state.layers, state.active.last().copied());
            let active_clips = state.active_clip_suffix();
            let excluded_clips = state.deferred_clip_prefixes();
            upload::draw_quads(
                DrawContext {
                    device: input.device,
                    pipelines: input.pipelines,
                    target,
                    scissor_state: input.scissor_state,
                    scissor: state.scissor,
                    segment: None,
                    active_clips: &active_clips,
                    excluded_clips: &excluded_clips,
                    width: input.width,
                    height: input.height,
                },
                input.plan,
                range,
            )
        }
        RenderOp::PushClip(id) => push_clip(id, state),
        RenderOp::PopClip => pop_clip(state),
        RenderOp::BeginLayer(id) => begin_layer(id, state),
        RenderOp::EndLayer(id) => end_layer(id, state),
        RenderOp::Composite(id) => composite_layer(id, input.plan.layer_opacity(id), state),
        RenderOp::Barrier => Ok(()),
        RenderOp::CustomPass(_) | RenderOp::ExternalSurface(_) => Err(E_INVALIDARG),
        _ => Err(E_INVALIDARG),
    }
}

/// Pushes a clip token and narrows the current conservative hardware scissor.
fn push_clip(id: ClipId, state: &mut LayerState<'_>) -> Result<(), i32> {
    let next = clip_scissor(
        state.input.plan,
        id,
        state.scissor,
        state.input.width,
        state.input.height,
    )?;
    state.scissor_stack.push(state.scissor);
    state.clip_stack.push(id);
    state.scissor = next;
    Ok(())
}

/// Pops one clip token while preventing a layer from consuming inherited prefix state.
fn pop_clip(state: &mut LayerState<'_>) -> Result<(), i32> {
    let minimum_depth = state
        .active
        .last()
        .and_then(|id| state.layer(*id))
        .map_or(0, |layer| layer.clip_depth);
    if state.clip_stack.len() <= minimum_depth {
        return Err(E_INVALIDARG);
    }
    state.clip_stack.pop().ok_or(E_INVALIDARG)?;
    state.scissor = state.scissor_stack.pop().ok_or(E_INVALIDARG)?;
    Ok(())
}

/// Opens a transparent layer and captures only the complex clips not deferred by its parent.
fn begin_layer(id: LayerId, state: &mut LayerState<'_>) -> Result<(), i32> {
    if state.active.contains(&id) || state.completed.contains(&id) {
        return Err(E_INVALIDARG);
    }
    let parent_depth = state
        .active
        .last()
        .and_then(|active| state.layer(*active))
        .map_or(0, |parent| parent.clip_depth);
    if state.clip_stack.len() < parent_depth {
        return Err(E_INVALIDARG);
    }
    let clip_prefix = state.clip_stack[parent_depth..].to_vec();
    let input = &state.input;
    let target = create_target(input.device, input.width, input.height)?;
    bind_render_target(
        &input.device.context,
        &target.view,
        input.width,
        input.height,
    );
    upload::bind_scissor(&input.device.context, input.scissor_state, state.scissor);
    clear_target(&input.device.context, &target.view, [0.0; 4]);
    state.layers.push(LayerFrame {
        id,
        target,
        clip_prefix,
        clip_depth: state.clip_stack.len(),
    });
    state.active.push(id);
    Ok(())
}

/// Marks the innermost layer complete only when its clip stack returns to its entry depth.
fn end_layer(id: LayerId, state: &mut LayerState<'_>) -> Result<(), i32> {
    if state.active.last().copied() != Some(id)
        || state
            .layer(id)
            .is_none_or(|layer| layer.clip_depth != state.clip_stack.len())
    {
        return Err(E_INVALIDARG);
    }
    state.active.pop();
    state.completed.push(id);
    Ok(())
}

/// Composites a finished layer with its captured clip prefix applied once.
fn composite_layer(id: LayerId, opacity: f32, state: &mut LayerState<'_>) -> Result<(), i32> {
    if state.completed.last().copied() != Some(id) {
        return Err(E_INVALIDARG);
    }
    let layer_index = state
        .layers
        .iter()
        .position(|layer| layer.id == id)
        .ok_or(E_INVALIDARG)?;
    let target = current_view(
        state.input.root_view,
        &state.layers,
        state.active.last().copied(),
    );
    let prefix = state.layers[layer_index].clip_prefix.clone();
    let excluded = state.deferred_clip_prefixes();
    let input = &state.input;
    let _tables = super::tables::bind_frame_tables(
        &input.device.device,
        &input.device.context,
        input.plan,
        None,
        &prefix,
        &excluded,
    )?;
    let clip_root = if prefix.iter().any(|clip| *clip != ClipId::NONE) {
        1
    } else {
        0
    };
    let constants = upload::viewport_constants_with_clip(
        input.device,
        input.width,
        input.height,
        opacity,
        clip_root,
    )?;
    let layer = &state.layers[layer_index].target;
    bind_render_target(&input.device.context, target, input.width, input.height);
    upload::bind_scissor(&input.device.context, input.scissor_state, state.scissor);
    bind_blend_state(&input.device.context, &input.pipelines.src_over);
    bind_composite_shaders(
        &input.device.context,
        &input.pipelines.composite_vs,
        &input.pipelines.composite_ps,
    );
    bind_vertex_constant(&input.device.context, &constants);
    bind_composite_resources(&input.device.context, &layer.shader_view, &constants);
    draw(&input.device.context);
    state.completed.pop();
    state.layers.remove(layer_index);
    Ok(())
}

/// Returns the active render target or the root target when no layer is open.
fn current_view<'a>(
    root: &'a ComPtr,
    layers: &'a [LayerFrame],
    active: Option<LayerId>,
) -> &'a ComPtr {
    active
        .and_then(|id| layers.iter().find(|layer| layer.id == id))
        .map_or(root, |layer| &layer.target.view)
}

impl LayerState<'_> {
    /// Returns a stored layer by identity without changing active/completed state.
    fn layer(&self, id: LayerId) -> Option<&LayerFrame> {
        self.layers.iter().find(|layer| layer.id == id)
    }

    /// Returns only clips introduced inside the current isolated target.
    fn active_clip_suffix(&self) -> Vec<ClipId> {
        let start = self
            .active
            .last()
            .and_then(|id| self.layer(*id))
            .map_or(0, |layer| layer.clip_depth);
        self.clip_stack.get(start..).unwrap_or_default().to_vec()
    }

    /// Returns clip prefixes still deferred to active ancestor composites.
    fn deferred_clip_prefixes(&self) -> Vec<ClipId> {
        self.active
            .iter()
            .filter_map(|id| self.layer(*id))
            .flat_map(|layer| layer.clip_prefix.iter().copied())
            .collect()
    }
}

/// Converts an explicit clip chain to a conservative integer scissor rectangle.
fn clip_scissor(
    plan: &FramePlan,
    id: ClipId,
    mut scissor: ScissorRect,
    width: u32,
    height: u32,
) -> Result<ScissorRect, i32> {
    let mut current = Some(id);
    let mut visited = Vec::new();
    while let Some(clip_id) = current {
        if clip_id == ClipId::NONE {
            break;
        }
        if visited.contains(&clip_id) {
            return Err(E_INVALIDARG);
        }
        visited.push(clip_id);
        if let Some(record) = plan.executable_clip(clip_id) {
            let transform = plan
                .transform_record(record.transform())
                .ok_or(E_INVALIDARG)?;
            if transform.classification() == TransformClass::GeneralAffine {
                return Err(E_UNSUPPORTED_TRANSFORM);
            }
            let bounds =
                world_bounds(record.local_bounds(), transform.world_from_local().coeffs())?;
            scissor = scissor.intersect(conservative_scissor(bounds, width, height)?);
            current = record.parent();
        } else if let Some(rect) = plan.clip_rect(clip_id.0) {
            scissor = scissor.intersect(ScissorRect {
                left: rect.x0.max(0),
                top: rect.y0.max(0),
                right: rect.x1.min(width as i32),
                bottom: rect.y1.min(height as i32),
            });
            current = None;
        } else {
            return Err(E_INVALIDARG);
        }
    }
    Ok(scissor)
}

/// Maps axis-aligned local bounds through a checked transform into world-space extents.
fn world_bounds(bounds: [f32; 4], matrix: [f32; 6]) -> Result<[f32; 4], i32> {
    let [x, y, width, height] = bounds;
    let [a, b, c, d, tx, ty] = matrix;
    let mut minimum_x = f32::INFINITY;
    let mut minimum_y = f32::INFINITY;
    let mut maximum_x = f32::NEG_INFINITY;
    let mut maximum_y = f32::NEG_INFINITY;
    for [local_x, local_y] in [
        [x, y],
        [x + width, y],
        [x, y + height],
        [x + width, y + height],
    ] {
        let world_x = a * local_x + c * local_y + tx;
        let world_y = b * local_x + d * local_y + ty;
        if !world_x.is_finite() || !world_y.is_finite() {
            return Err(E_INVALIDARG);
        }
        minimum_x = minimum_x.min(world_x);
        minimum_y = minimum_y.min(world_y);
        maximum_x = maximum_x.max(world_x);
        maximum_y = maximum_y.max(world_y);
    }
    Ok([
        minimum_x,
        minimum_y,
        maximum_x - minimum_x,
        maximum_y - minimum_y,
    ])
}

/// Floors the conservative minima and ceils maxima before clipping to the physical target.
fn conservative_scissor(bounds: [f32; 4], width: u32, height: u32) -> Result<ScissorRect, i32> {
    if !bounds.iter().all(|value| value.is_finite()) || bounds[2] < 0.0 || bounds[3] < 0.0 {
        return Err(E_INVALIDARG);
    }
    let left = bounds[0].floor().clamp(0.0, width as f32) as i32;
    let top = bounds[1].floor().clamp(0.0, height as f32) as i32;
    let right = (bounds[0] + bounds[2]).ceil().clamp(0.0, width as f32) as i32;
    let bottom = (bounds[1] + bounds[3]).ceil().clamp(0.0, height as f32) as i32;
    Ok(ScissorRect {
        left,
        top,
        right,
        bottom,
    })
}
