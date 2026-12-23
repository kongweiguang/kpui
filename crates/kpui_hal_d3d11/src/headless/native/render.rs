// @author kongweiguang

//! Frame-plan operation ordering and isolated offscreen layer management.

use super::upload::{self, DrawContext};
use super::{AtlasPage, RenderTarget, create_target};
use crate::com::{
    ComPtr, bind_blend_state, bind_composite_resources, bind_composite_shaders, bind_render_target,
    bind_vertex_constant, clear_target, draw,
};
use crate::device::NativeDevice;
use crate::pipelines::PipelineSet;
use kpui_scene::{FramePlan, LayerId, PrimitiveKind, PrimitiveRange, RenderOp};

const E_INVALIDARG: i32 = 0x8007_0057u32 as i32;

/// Borrowed frame inputs shared across the painter-order operation walk.
pub(super) struct PlanInput<'a> {
    pub(super) device: &'a NativeDevice,
    pub(super) pipelines: &'a PipelineSet,
    pub(super) root_view: &'a ComPtr,
    pub(super) glyph_pages: &'a [(u16, AtlasPage)],
    pub(super) sprite_pages: &'a [(u16, AtlasPage)],
    pub(super) plan: &'a FramePlan,
    pub(super) width: u32,
    pub(super) height: u32,
}

struct LayerState<'a> {
    input: PlanInput<'a>,
    layers: Vec<(LayerId, RenderTarget)>,
    active: Vec<LayerId>,
    completed: Vec<LayerId>,
}

/// Clears the target and consumes every supported op and typed stream in original order.
pub(super) fn execute_plan(input: PlanInput<'_>) -> Result<(), i32> {
    let clear = upload::rgba_f32(input.plan.clear_color());
    bind_render_target(
        &input.device.context,
        input.root_view,
        input.width,
        input.height,
    );
    clear_target(&input.device.context, input.root_view, clear);
    let ops = ops_for_plan(input.plan)?;
    let mut state = LayerState {
        input,
        layers: Vec::new(),
        active: Vec::new(),
        completed: Vec::new(),
    };
    for op_index in 0..=ops.len() {
        execute_streams(op_index, &state)?;
        if let Some(op) = ops.get(op_index).copied() {
            execute_op(op, &mut state)?;
        }
    }
    if !state.active.is_empty() || !state.completed.is_empty() {
        return Err(E_INVALIDARG);
    }
    Ok(())
}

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

fn execute_streams(op_index: usize, state: &LayerState<'_>) -> Result<(), i32> {
    let input = &state.input;
    let target = current_view(input.root_view, &state.layers, state.active.last().copied());
    let draw_context = DrawContext {
        device: input.device,
        pipelines: input.pipelines,
        target,
        width: input.width,
        height: input.height,
    };
    for stream in input
        .plan
        .draw_streams()
        .iter()
        .filter(|stream| stream.op_index as usize == op_index)
    {
        match stream.kind {
            PrimitiveKind::Quad if input.plan.ops().is_empty() => {
                upload::draw_quads(draw_context, input.plan, stream.range)?;
            }
            PrimitiveKind::Quad => {}
            PrimitiveKind::MonoGlyph | PrimitiveKind::ClearTypeGlyph => {
                upload::draw_glyphs(
                    draw_context,
                    input.glyph_pages,
                    input.plan.glyph_instances(),
                    stream.range,
                    stream.kind == PrimitiveKind::ClearTypeGlyph
                        && state.active.is_empty()
                        && input.plan.clear_color().is_opaque(),
                )?;
            }
            PrimitiveKind::ColorSprite => upload::draw_sprites(
                draw_context,
                input.sprite_pages,
                input.plan.sprite_instances(),
                stream.range,
            )?,
            _ => return Err(E_INVALIDARG),
        }
    }
    Ok(())
}

fn execute_op(op: RenderOp, state: &mut LayerState<'_>) -> Result<(), i32> {
    let input = &state.input;
    match op {
        RenderOp::Draw(range) => {
            let target = current_view(input.root_view, &state.layers, state.active.last().copied());
            upload::draw_quads(
                DrawContext {
                    device: input.device,
                    pipelines: input.pipelines,
                    target,
                    width: input.width,
                    height: input.height,
                },
                input.plan,
                range,
            )
        }
        RenderOp::BeginLayer(id) => begin_layer(id, state),
        RenderOp::EndLayer(id) => end_layer(id, &mut state.active, &mut state.completed),
        RenderOp::Composite(id) => composite_layer(id, input.plan.layer_opacity(id), state),
        RenderOp::Barrier => Ok(()),
        RenderOp::PushClip(_) | RenderOp::PopClip => Err(E_INVALIDARG),
        RenderOp::CustomPass(_) | RenderOp::ExternalSurface(_) => Err(E_INVALIDARG),
        _ => Err(E_INVALIDARG),
    }
}

fn begin_layer(id: LayerId, state: &mut LayerState<'_>) -> Result<(), i32> {
    if state.active.contains(&id) || state.completed.contains(&id) {
        return Err(E_INVALIDARG);
    }
    let input = &state.input;
    let layer = create_target(input.device, input.width, input.height)?;
    bind_render_target(
        &input.device.context,
        &layer.view,
        input.width,
        input.height,
    );
    clear_target(&input.device.context, &layer.view, [0.0; 4]);
    state.layers.push((id, layer));
    state.active.push(id);
    Ok(())
}

fn current_view<'a>(
    root: &'a ComPtr,
    layers: &'a [(LayerId, RenderTarget)],
    active: Option<LayerId>,
) -> &'a ComPtr {
    active
        .and_then(|id| layers.iter().find(|(layer_id, _)| *layer_id == id))
        .map_or(root, |(_, layer)| &layer.view)
}

fn end_layer(
    id: LayerId,
    active: &mut Vec<LayerId>,
    completed: &mut Vec<LayerId>,
) -> Result<(), i32> {
    if active.pop() != Some(id) {
        return Err(E_INVALIDARG);
    }
    completed.push(id);
    Ok(())
}

fn composite_layer(id: LayerId, opacity: f32, state: &mut LayerState<'_>) -> Result<(), i32> {
    if !state.completed.contains(&id) {
        return Err(E_INVALIDARG);
    }
    let input = &state.input;
    let layer = state
        .layers
        .iter()
        .find(|(layer_id, _)| *layer_id == id)
        .map(|(_, layer)| layer)
        .ok_or(E_INVALIDARG)?;
    let target = current_view(input.root_view, &state.layers, state.active.last().copied());
    let constants = upload::viewport_constants(input.device, input.width, input.height, opacity)?;
    bind_render_target(&input.device.context, target, input.width, input.height);
    bind_blend_state(&input.device.context, &input.pipelines.src_over);
    bind_composite_shaders(
        &input.device.context,
        &input.pipelines.composite_vs,
        &input.pipelines.composite_ps,
    );
    bind_vertex_constant(&input.device.context, &constants);
    bind_composite_resources(&input.device.context, &layer.shader_view, &constants);
    draw(&input.device.context);
    state.completed.retain(|layer_id| *layer_id != id);
    Ok(())
}
