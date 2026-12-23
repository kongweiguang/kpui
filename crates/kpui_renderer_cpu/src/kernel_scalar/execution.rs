// @author kongweiguang

//! Ordered frame execution, strict clip/layer validation, and isolated compositing.

use kpui_render::color_pipe::round_div_255;
use kpui_scene::{FramePlan, LayerId, PrimitiveKind, RenderOp};
use kpui_types::Color;

use super::ScalarRenderError;
use super::geometry::{ClipShape, blend_at, clip_coverage, coverage_byte, scale_premultiplied};
use super::resources::ScalarReferenceResources;
use super::typed::{draw_quad_range, draw_stream, resolve_clip};
use crate::RgbaBuffer;

#[derive(Clone, Copy)]
struct ClipEntry {
    token: u64,
    shape: ClipShape,
}

struct ActiveLayer {
    id: LayerId,
    buffer: RgbaBuffer,
    applied_clip_tokens: Vec<u64>,
}

struct RenderState {
    clips: Vec<ClipEntry>,
    next_clip_token: u64,
    active_layers: Vec<ActiveLayer>,
    finished_layers: Vec<ActiveLayer>,
}

impl RenderState {
    /// Creates empty operation stacks and reserves the first stable clip-stack token.
    fn new() -> Self {
        Self {
            clips: Vec::new(),
            next_clip_token: 1,
            active_layers: Vec::new(),
            finished_layers: Vec::new(),
        }
    }

    /// Pushes a clip with a unique token so layer composition can avoid multiplying it twice.
    fn push_clip(&mut self, shape: ClipShape) -> Result<(), ScalarRenderError> {
        let token = self.next_clip_token;
        self.next_clip_token = token.checked_add(1).ok_or(ScalarRenderError::Overflow)?;
        self.clips.push(ClipEntry { token, shape });
        Ok(())
    }

    /// Returns active clip masks and records them as applied to the innermost layer's pixels.
    fn draw_clip_shapes(&mut self) -> Vec<ClipShape> {
        let shapes = self.clips.iter().map(|entry| entry.shape).collect();
        if let Some(layer) = self.active_layers.last_mut() {
            for entry in &self.clips {
                if !layer.applied_clip_tokens.contains(&entry.token) {
                    layer.applied_clip_tokens.push(entry.token);
                }
            }
        }
        shapes
    }
}

/// Validates the viewport, initializes the clear buffer, and executes the complete frame.
pub(super) fn render(
    plan: &FramePlan,
    resources: &ScalarReferenceResources<'_>,
) -> Result<RgbaBuffer, ScalarRenderError> {
    let viewport = plan.viewport();
    let width = u32::try_from(viewport.width.0).map_err(|_| ScalarRenderError::InvalidViewport)?;
    let height =
        u32::try_from(viewport.height.0).map_err(|_| ScalarRenderError::InvalidViewport)?;
    let mut root = RgbaBuffer::try_new(width, height, plan.clear_color())?;
    let mut state = RenderState::new();
    execute_frame(plan, resources, &mut root, &mut state)?;
    if !state.clips.is_empty() {
        return Err(ScalarRenderError::UnclosedClipStack);
    }
    if !state.active_layers.is_empty() {
        return Err(ScalarRenderError::UnclosedLayer);
    }
    Ok(root)
}

/// Interleaves typed stream records with operations by their declared operation index and sequence.
fn execute_frame(
    plan: &FramePlan,
    resources: &ScalarReferenceResources<'_>,
    root: &mut RgbaBuffer,
    state: &mut RenderState,
) -> Result<(), ScalarRenderError> {
    let mut streams = plan.draw_streams().to_vec();
    if streams
        .iter()
        .any(|stream| stream.op_index as usize > plan.ops().len())
    {
        return Err(ScalarRenderError::InvalidPrimitiveRange);
    }
    streams.sort_by_key(|stream| (stream.op_index, stream.sequence));
    let mut cursor = 0;
    for index in 0..=plan.ops().len() {
        let op_index = u32::try_from(index).map_err(|_| ScalarRenderError::Overflow)?;
        let mut matching_quad_draw = false;
        while streams
            .get(cursor)
            .is_some_and(|stream| stream.op_index == op_index)
        {
            let stream = streams[cursor];
            let clips = state.draw_clip_shapes();
            draw_stream(
                active_target(root, &mut state.active_layers),
                plan,
                resources,
                stream,
                &clips,
            )?;
            if stream.kind == PrimitiveKind::Quad
                && matches!(plan.ops().get(index), Some(RenderOp::Draw(range)) if *range == stream.range)
            {
                matching_quad_draw = true;
            }
            cursor += 1;
        }
        if let Some(op) = plan.ops().get(index).copied() {
            execute_op(plan, resources, root, state, op, matching_quad_draw)?;
        }
    }
    if cursor != streams.len() {
        return Err(ScalarRenderError::InvalidPrimitiveRange);
    }
    Ok(())
}

/// Applies one explicit painter operation without reordering it around barriers or draw streams.
fn execute_op(
    plan: &FramePlan,
    resources: &ScalarReferenceResources<'_>,
    root: &mut RgbaBuffer,
    state: &mut RenderState,
    op: RenderOp,
    matching_quad_draw: bool,
) -> Result<(), ScalarRenderError> {
    match op {
        RenderOp::Draw(_) if matching_quad_draw => Ok(()),
        RenderOp::Draw(range) => {
            let clips = state.draw_clip_shapes();
            draw_quad_range(
                active_target(root, &mut state.active_layers),
                plan,
                resources,
                range,
                0,
                &clips,
            )
        }
        RenderOp::PushClip(id) => {
            let shape = resolve_clip(plan, resources, id)?.unwrap_or(ClipShape {
                rect: None,
                rounded: None,
            });
            state.push_clip(shape)
        }
        RenderOp::PopClip => state
            .clips
            .pop()
            .map(|_| ())
            .ok_or(ScalarRenderError::ClipStackUnderflow),
        RenderOp::BeginLayer(id) => begin_layer(state, id, root.width(), root.height()),
        RenderOp::EndLayer(id) => end_layer(state, id),
        RenderOp::Composite(id) => composite(state, root, id, plan.layer_opacity(id)),
        RenderOp::Barrier => Ok(()),
        RenderOp::CustomPass(_) | RenderOp::ExternalSurface(_) => {
            Err(ScalarRenderError::UnsupportedRenderOp)
        }
        _ => Err(ScalarRenderError::UnsupportedRenderOp),
    }
}

/// Opens a transparent full-frame buffer and rejects an already active layer identifier.
fn begin_layer(
    state: &mut RenderState,
    id: LayerId,
    width: u32,
    height: u32,
) -> Result<(), ScalarRenderError> {
    if state.active_layers.iter().any(|layer| layer.id == id) {
        return Err(ScalarRenderError::LayerStackMismatch);
    }
    let buffer = RgbaBuffer::try_new(width, height, Color::TRANSPARENT)?;
    state.active_layers.push(ActiveLayer {
        id,
        buffer,
        applied_clip_tokens: Vec::new(),
    });
    Ok(())
}

/// Closes only the matching innermost active layer and retains it for one later composite.
fn end_layer(state: &mut RenderState, id: LayerId) -> Result<(), ScalarRenderError> {
    if state
        .active_layers
        .last()
        .is_none_or(|layer| layer.id != id)
    {
        return Err(ScalarRenderError::LayerStackMismatch);
    }
    let layer = state
        .active_layers
        .pop()
        .ok_or(ScalarRenderError::LayerStackMismatch)?;
    state.finished_layers.push(layer);
    Ok(())
}

/// Composites and consumes the most recently finished layer with the requested identifier.
fn composite(
    state: &mut RenderState,
    root: &mut RgbaBuffer,
    id: LayerId,
    opacity: f32,
) -> Result<(), ScalarRenderError> {
    if state.active_layers.iter().any(|layer| layer.id == id) {
        return Err(ScalarRenderError::MissingFinishedLayer);
    }
    let index = state
        .finished_layers
        .iter()
        .rposition(|layer| layer.id == id)
        .ok_or(ScalarRenderError::MissingFinishedLayer)?;
    let layer = state.finished_layers.remove(index);
    let composite_clips = state
        .clips
        .iter()
        .filter(|entry| !layer.applied_clip_tokens.contains(&entry.token))
        .copied()
        .collect::<Vec<_>>();
    let clip_shapes = composite_clips
        .iter()
        .map(|entry| entry.shape)
        .collect::<Vec<_>>();
    let mut applied_tokens = layer.applied_clip_tokens;
    applied_tokens.extend(composite_clips.iter().map(|entry| entry.token));
    let target = active_target(root, &mut state.active_layers);
    composite_layer(target, &layer.buffer, opacity, &clip_shapes);
    if let Some(parent) = state.active_layers.last_mut() {
        for token in applied_tokens {
            if !parent.applied_clip_tokens.contains(&token) {
                parent.applied_clip_tokens.push(token);
            }
        }
    }
    Ok(())
}

/// Applies group opacity once, then source-over blends the isolated image under active clips.
fn composite_layer(
    target: &mut RgbaBuffer,
    layer: &RgbaBuffer,
    opacity: f32,
    clip_stack: &[ClipShape],
) {
    let opacity = coverage_byte(opacity);
    if opacity == 0 {
        return;
    }
    let stride = target.width() as usize * 4;
    for y in 0..target.height() as usize {
        for x in 0..target.width() as usize {
            let mask = coverage_byte(clip_coverage(x as u32, y as u32, clip_stack, None));
            let factor = round_div_255(u32::from(opacity) * u32::from(mask));
            if factor == 0 {
                continue;
            }
            let index = y * stride + x * 4;
            let source = [
                layer.bytes()[index],
                layer.bytes()[index + 1],
                layer.bytes()[index + 2],
                layer.bytes()[index + 3],
            ];
            blend_at(target, index, scale_premultiplied(source, factor));
        }
    }
}

/// Selects the innermost active offscreen buffer or the root framebuffer.
fn active_target<'a>(
    root: &'a mut RgbaBuffer,
    layers: &'a mut [ActiveLayer],
) -> &'a mut RgbaBuffer {
    layers.last_mut().map_or(root, |layer| &mut layer.buffer)
}
