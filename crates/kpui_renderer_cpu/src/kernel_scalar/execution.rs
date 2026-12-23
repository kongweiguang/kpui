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

#[derive(Clone)]
struct ClipEntry {
    token: u64,
    shapes: Vec<ClipShape>,
}

struct ActiveLayer {
    id: LayerId,
    buffer: RgbaBuffer,
    clip_depth: usize,
    clip_tokens: Vec<u64>,
    composite_clips: Vec<ClipShape>,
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
    fn push_clip(&mut self, shapes: Vec<ClipShape>) -> Result<(), ScalarRenderError> {
        let token = self.next_clip_token;
        self.next_clip_token = token.checked_add(1).ok_or(ScalarRenderError::Overflow)?;
        self.clips.push(ClipEntry { token, shapes });
        Ok(())
    }

    /// Returns hard inherited rectangles and only the clip suffix owned by the active layer.
    fn draw_clip_shapes(&self) -> Vec<ClipShape> {
        let Some(layer) = self.active_layers.last() else {
            return self
                .clips
                .iter()
                .flat_map(|entry| entry.shapes.iter().copied())
                .collect();
        };
        let mut shapes = self.clips[..layer.clip_depth]
            .iter()
            .flat_map(|entry| entry.shapes.iter().copied())
            .map(ClipShape::rectangle_only)
            .filter(|shape| shape.rect.is_some())
            .collect::<Vec<_>>();
        shapes.extend(
            self.clips[layer.clip_depth..]
                .iter()
                .flat_map(|entry| entry.shapes.iter().copied()),
        );
        shapes
    }

    /// Verifies that a layer still owns the exact clip stack prefix captured at entry.
    fn clip_stack_matches(&self, layer: &ActiveLayer) -> bool {
        self.clips.len() == layer.clip_depth
            && self
                .clips
                .iter()
                .map(|entry| entry.token)
                .eq(layer.clip_tokens.iter().copied())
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
    if !state.finished_layers.is_empty() {
        return Err(ScalarRenderError::MissingFinishedLayer);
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
        RenderOp::PushClip(id) => state.push_clip(resolve_clip(plan, resources, id)?),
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

fn begin_layer(
    state: &mut RenderState,
    id: LayerId,
    width: u32,
    height: u32,
) -> Result<(), ScalarRenderError> {
    if state.active_layers.iter().any(|layer| layer.id == id) {
        return Err(ScalarRenderError::LayerStackMismatch);
    }
    let parent_depth = state
        .active_layers
        .last()
        .map_or(0, |layer| layer.clip_depth);
    let clip_depth = state.clips.len();
    let composite_clips = state.clips[parent_depth..clip_depth]
        .iter()
        .flat_map(|entry| entry.shapes.iter().copied())
        .filter(|shape| shape.is_complex())
        .collect();
    let clip_tokens = state.clips.iter().map(|entry| entry.token).collect();
    let buffer = RgbaBuffer::try_new(width, height, Color::TRANSPARENT)?;
    state.active_layers.push(ActiveLayer {
        id,
        buffer,
        clip_depth,
        clip_tokens,
        composite_clips,
    });
    Ok(())
}

/// Closes the matching layer only when its inherited clip stack is still paired.
fn end_layer(state: &mut RenderState, id: LayerId) -> Result<(), ScalarRenderError> {
    let Some(layer) = state.active_layers.last() else {
        return Err(ScalarRenderError::LayerStackMismatch);
    };
    if layer.id != id || !state.clip_stack_matches(layer) {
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
    if !state.clip_stack_matches(&state.finished_layers[index]) {
        return Err(ScalarRenderError::LayerStackMismatch);
    }
    let layer = state.finished_layers.remove(index);
    let target = active_target(root, &mut state.active_layers);
    composite_layer(target, &layer.buffer, opacity, &layer.composite_clips)
}

/// Applies group opacity and its captured complex clip prefix once to the finished layer.
fn composite_layer(
    target: &mut RgbaBuffer,
    layer: &RgbaBuffer,
    opacity: f32,
    clip_stack: &[ClipShape],
) -> Result<(), ScalarRenderError> {
    let opacity = coverage_byte(opacity);
    if opacity == 0 {
        return Ok(());
    }
    let stride = target.width() as usize * 4;
    for y in 0..target.height() as usize {
        for x in 0..target.width() as usize {
            let mask = coverage_byte(clip_coverage(x as u32, y as u32, clip_stack, &[])?);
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
    Ok(())
}

/// Selects the innermost active offscreen buffer or the root framebuffer.
fn active_target<'a>(
    root: &'a mut RgbaBuffer,
    layers: &'a mut [ActiveLayer],
) -> &'a mut RgbaBuffer {
    layers.last_mut().map_or(root, |layer| &mut layer.buffer)
}
