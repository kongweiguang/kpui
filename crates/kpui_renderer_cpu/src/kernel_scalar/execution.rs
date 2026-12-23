// @author kongweiguang

//! Ordered frame execution with reusable clip, operation, and isolated-layer storage.

mod layers;

use kpui_scene::{DrawStream, FramePlan, LayerId, PrimitiveKind, RenderOp};
use kpui_types::ClipId;

use super::ScalarRenderError;
use super::geometry::ClipShape;
use super::resources::ScalarReferenceResources;
use super::typed::{RasterScratch, draw_quad_range, draw_stream, resolve_clip_into};
use crate::RgbaBuffer;
use layers::{active_target, begin_layer, composite, end_layer};

#[derive(Clone, Copy, Debug, Default)]
struct ClipEntry {
    token: u64,
    first_shape: usize,
    shape_count: usize,
}

#[derive(Debug, Default)]
struct LayerSlot {
    id: Option<LayerId>,
    buffer: Option<RgbaBuffer>,
    clip_depth: usize,
    clip_tokens: Vec<u64>,
    composite_clips: Vec<ClipShape>,
}

#[derive(Clone, Copy, Debug)]
struct OrderedStream {
    original_index: usize,
    stream: DrawStream,
}

/// Reusable scratch state for one scalar renderer; frame reset retains every vector capacity.
#[derive(Debug, Default)]
pub(crate) struct RenderState {
    clips: Vec<ClipEntry>,
    clip_shapes: Vec<ClipShape>,
    next_clip_token: u64,
    active_layers: Vec<usize>,
    finished_layers: Vec<usize>,
    layer_pool: Vec<LayerSlot>,
    next_layer_slot: usize,
    sorted_streams: Vec<OrderedStream>,
    draw_clip_scratch: Vec<ClipShape>,
    primitive_clip_scratch: Vec<ClipShape>,
    clip_id_scratch: Vec<ClipId>,
}

impl RenderState {
    /// Clears logical frame state while retaining buffers and allocation capacity for reuse.
    fn reset(&mut self) {
        self.clips.clear();
        self.clip_shapes.clear();
        self.next_clip_token = 1;
        self.active_layers.clear();
        self.finished_layers.clear();
        self.next_layer_slot = 0;
        self.sorted_streams.clear();
        self.draw_clip_scratch.clear();
        self.primitive_clip_scratch.clear();
        self.clip_id_scratch.clear();
    }

    /// Resolves one pushed clip into reusable scratch before appending its flattened shapes.
    fn push_clip(
        &mut self,
        plan: &FramePlan,
        resources: &ScalarReferenceResources<'_>,
        id: ClipId,
    ) -> Result<(), ScalarRenderError> {
        self.primitive_clip_scratch.clear();
        resolve_clip_into(
            plan,
            resources,
            id,
            &mut self.primitive_clip_scratch,
            &mut self.clip_id_scratch,
        )?;
        let token = self.next_clip_token;
        self.next_clip_token = token.checked_add(1).ok_or(ScalarRenderError::Overflow)?;
        self.clips
            .try_reserve(1)
            .map_err(|_| ScalarRenderError::Overflow)?;
        self.clip_shapes
            .try_reserve(self.primitive_clip_scratch.len())
            .map_err(|_| ScalarRenderError::Overflow)?;
        let first_shape = self.clip_shapes.len();
        self.clip_shapes
            .extend_from_slice(&self.primitive_clip_scratch);
        self.clips.push(ClipEntry {
            token,
            first_shape,
            shape_count: self.primitive_clip_scratch.len(),
        });
        self.primitive_clip_scratch.clear();
        Ok(())
    }

    /// Builds the effective clip stack in retained scratch, deferring inherited complex masks.
    fn build_draw_clip_shapes(&mut self) -> Result<(), ScalarRenderError> {
        self.draw_clip_scratch.clear();
        let inherited_depth = self
            .active_layers
            .last()
            .map_or(0, |index| self.layer_pool[*index].clip_depth);
        let shape_count = self.clips.iter().map(|entry| entry.shape_count).sum();
        self.draw_clip_scratch
            .try_reserve(shape_count)
            .map_err(|_| ScalarRenderError::Overflow)?;
        for (index, entry) in self.clips.iter().enumerate() {
            let end = entry
                .first_shape
                .checked_add(entry.shape_count)
                .ok_or(ScalarRenderError::Overflow)?;
            let shapes = self
                .clip_shapes
                .get(entry.first_shape..end)
                .ok_or(ScalarRenderError::Overflow)?;
            if index < inherited_depth {
                self.draw_clip_scratch
                    .extend(shapes.iter().copied().map(ClipShape::rectangle_only));
            } else {
                self.draw_clip_scratch.extend_from_slice(shapes);
            }
        }
        Ok(())
    }

    /// Hashes every retained scalar scratch pointer and capacity for allocation stability checks.
    #[cfg(test)]
    pub(crate) fn pool_fingerprint(&self) -> u64 {
        let mut hash = 0xcbf2_9ce4_8422_2325;
        hash_vec(&mut hash, &self.clips);
        hash_vec(&mut hash, &self.clip_shapes);
        hash_vec(&mut hash, &self.active_layers);
        hash_vec(&mut hash, &self.finished_layers);
        hash_vec(&mut hash, &self.layer_pool);
        hash_vec(&mut hash, &self.sorted_streams);
        hash_vec(&mut hash, &self.draw_clip_scratch);
        hash_vec(&mut hash, &self.primitive_clip_scratch);
        hash_vec(&mut hash, &self.clip_id_scratch);
        for layer in &self.layer_pool {
            hash_vec(&mut hash, &layer.clip_tokens);
            hash_vec(&mut hash, &layer.composite_clips);
            if let Some(buffer) = &layer.buffer {
                hash_word(&mut hash, buffer.bytes.as_ptr() as usize as u64);
                hash_word(&mut hash, buffer.bytes.capacity() as u64);
            }
        }
        hash
    }

    /// Checks the current clip tokens against the exact stack captured by a layer.
    fn clip_stack_matches(&self, layer: &LayerSlot) -> bool {
        self.clips.len() == layer.clip_depth
            && self
                .clips
                .iter()
                .map(|entry| entry.token)
                .eq(layer.clip_tokens.iter().copied())
    }
}

/// Allocates a standalone reference image and executes the complete frame into it.
pub(super) fn render(
    plan: &FramePlan,
    resources: &ScalarReferenceResources<'_>,
) -> Result<RgbaBuffer, ScalarRenderError> {
    let (width, height) = checked_viewport(plan)?;
    let mut root = RgbaBuffer::try_new(width, height, plan.clear_color())?;
    let mut state = RenderState::default();
    let damage = [kpui_scene::DamageRect::new(
        0,
        0,
        width as i32,
        height as i32,
    )];
    render_into(plan, resources, &mut root, &mut state, &damage)?;
    Ok(root)
}

/// Executes a frame into a caller-owned buffer while touching only the requested damage strips.
pub(super) fn render_into(
    plan: &FramePlan,
    resources: &ScalarReferenceResources<'_>,
    root: &mut RgbaBuffer,
    state: &mut RenderState,
    damage: &[kpui_scene::DamageRect],
) -> Result<(), ScalarRenderError> {
    let (width, height) = checked_viewport(plan)?;
    if root.width() != width || root.height() != height {
        return Err(ScalarRenderError::InvalidViewport);
    }
    state.reset();
    for rect in damage {
        root.clear_rect(*rect, plan.clear_color());
    }
    execute_frame(plan, resources, root, state, damage)?;
    if !state.clips.is_empty() {
        return Err(ScalarRenderError::UnclosedClipStack);
    }
    if !state.active_layers.is_empty() {
        return Err(ScalarRenderError::UnclosedLayer);
    }
    if !state.finished_layers.is_empty() {
        return Err(ScalarRenderError::MissingFinishedLayer);
    }
    Ok(())
}

/// Converts a frame viewport to checked CPU raster dimensions.
fn checked_viewport(plan: &FramePlan) -> Result<(u32, u32), ScalarRenderError> {
    let viewport = plan.viewport();
    let width = u32::try_from(viewport.width.0).map_err(|_| ScalarRenderError::InvalidViewport)?;
    let height =
        u32::try_from(viewport.height.0).map_err(|_| ScalarRenderError::InvalidViewport)?;
    if width == 0 || height == 0 || width > crate::MAX_RASTER_DIM || height > crate::MAX_RASTER_DIM
    {
        return Err(ScalarRenderError::InvalidViewport);
    }
    Ok((width, height))
}

/// Interleaves typed stream records with operations in declared operation and sequence order.
fn execute_frame(
    plan: &FramePlan,
    resources: &ScalarReferenceResources<'_>,
    root: &mut RgbaBuffer,
    state: &mut RenderState,
    damage: &[kpui_scene::DamageRect],
) -> Result<(), ScalarRenderError> {
    state
        .sorted_streams
        .try_reserve(plan.draw_streams().len())
        .map_err(|_| ScalarRenderError::Overflow)?;
    for (original_index, stream) in plan.draw_streams().iter().copied().enumerate() {
        state.sorted_streams.push(OrderedStream {
            original_index,
            stream,
        });
    }
    if state
        .sorted_streams
        .iter()
        .any(|entry| entry.stream.op_index as usize > plan.ops().len())
    {
        return Err(ScalarRenderError::InvalidPrimitiveRange);
    }
    state.sorted_streams.sort_unstable_by_key(|entry| {
        (
            entry.stream.op_index,
            entry.stream.sequence,
            entry.original_index,
        )
    });
    let mut cursor = 0;
    for index in 0..=plan.ops().len() {
        let op_index = u32::try_from(index).map_err(|_| ScalarRenderError::Overflow)?;
        let mut matching_quad_draw = false;
        while state
            .sorted_streams
            .get(cursor)
            .is_some_and(|entry| entry.stream.op_index == op_index)
        {
            let stream = state.sorted_streams[cursor].stream;
            state.build_draw_clip_shapes()?;
            let RenderState {
                layer_pool,
                active_layers,
                draw_clip_scratch,
                primitive_clip_scratch,
                clip_id_scratch,
                ..
            } = state;
            let target = active_target(root, layer_pool, active_layers)?;
            let mut scratch = RasterScratch {
                clip_stack: draw_clip_scratch,
                primitive_clips: primitive_clip_scratch,
                clip_ids: clip_id_scratch,
                damage,
            };
            draw_stream(target, plan, resources, stream, &mut scratch)?;
            if stream.kind == PrimitiveKind::Quad
                && matches!(plan.ops().get(index), Some(RenderOp::Draw(range)) if *range == stream.range)
            {
                matching_quad_draw = true;
            }
            cursor += 1;
        }
        if let Some(op) = plan.ops().get(index).copied() {
            execute_op(plan, resources, root, state, op, matching_quad_draw, damage)?;
        }
    }
    if cursor != state.sorted_streams.len() {
        return Err(ScalarRenderError::InvalidPrimitiveRange);
    }
    Ok(())
}

/// Applies one painter operation without reordering it around clips or isolated layers.
fn execute_op(
    plan: &FramePlan,
    resources: &ScalarReferenceResources<'_>,
    root: &mut RgbaBuffer,
    state: &mut RenderState,
    op: RenderOp,
    matching_quad_draw: bool,
    damage: &[kpui_scene::DamageRect],
) -> Result<(), ScalarRenderError> {
    match op {
        RenderOp::Draw(_) if matching_quad_draw => Ok(()),
        RenderOp::Draw(range) => {
            state.build_draw_clip_shapes()?;
            let RenderState {
                layer_pool,
                active_layers,
                draw_clip_scratch,
                primitive_clip_scratch,
                clip_id_scratch,
                ..
            } = state;
            let target = active_target(root, layer_pool, active_layers)?;
            let mut scratch = RasterScratch {
                clip_stack: draw_clip_scratch,
                primitive_clips: primitive_clip_scratch,
                clip_ids: clip_id_scratch,
                damage,
            };
            draw_quad_range(target, plan, resources, range, 0, &mut scratch)
        }
        RenderOp::PushClip(id) => state.push_clip(plan, resources, id),
        RenderOp::PopClip => pop_clip(state),
        RenderOp::BeginLayer(id) => begin_layer(state, id, root.width(), root.height(), damage),
        RenderOp::EndLayer(id) => end_layer(state, id),
        RenderOp::Composite(id) => composite(state, root, id, plan.layer_opacity(id), damage),
        RenderOp::Barrier => Ok(()),
        RenderOp::CustomPass(_) | RenderOp::ExternalSurface(_) => {
            Err(ScalarRenderError::UnsupportedRenderOp)
        }
        _ => Err(ScalarRenderError::UnsupportedRenderOp),
    }
}

/// Removes one clip record and its flattened shapes while retaining both capacities.
fn pop_clip(state: &mut RenderState) -> Result<(), ScalarRenderError> {
    let entry = state
        .clips
        .pop()
        .ok_or(ScalarRenderError::ClipStackUnderflow)?;
    state.clip_shapes.truncate(entry.first_shape);
    Ok(())
}

/// Hashes a vector's address and capacity without allocating.
#[cfg(test)]
fn hash_vec<T>(hash: &mut u64, values: &Vec<T>) {
    hash_word(hash, values.as_ptr() as usize as u64);
    hash_word(hash, values.capacity() as u64);
}

/// Extends the pool fingerprint with one pointer or capacity value.
#[cfg(test)]
fn hash_word(hash: &mut u64, word: u64) {
    *hash ^= word;
    *hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
}
