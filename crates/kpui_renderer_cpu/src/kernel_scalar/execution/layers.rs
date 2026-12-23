// @author kongweiguang

//! Reusable isolated-layer storage and damage-limited compositing.

use kpui_render::color_pipe::round_div_255;
use kpui_scene::LayerId;
use kpui_types::Color;

use super::{LayerSlot, RenderState};
use crate::RgbaBuffer;
use crate::kernel_scalar::ScalarRenderError;
use crate::kernel_scalar::geometry::{
    ClipShape, blend_at, clip_coverage, coverage_byte, scale_premultiplied,
};

/// Acquires a reusable layer slot and captures the inherited complex clip prefix.
pub(super) fn begin_layer(
    state: &mut RenderState,
    id: LayerId,
    width: u32,
    height: u32,
    damage: &[kpui_scene::DamageRect],
) -> Result<(), ScalarRenderError> {
    if state
        .active_layers
        .iter()
        .any(|index| state.layer_pool[*index].id == Some(id))
    {
        return Err(ScalarRenderError::LayerStackMismatch);
    }
    let parent_depth = state
        .active_layers
        .last()
        .map_or(0, |index| state.layer_pool[*index].clip_depth);
    let clip_depth = state.clips.len();
    let slot_index = state.next_layer_slot;
    if slot_index == state.layer_pool.len() {
        state
            .layer_pool
            .try_reserve(1)
            .map_err(|_| ScalarRenderError::Overflow)?;
        state.layer_pool.push(LayerSlot::default());
    }
    state
        .active_layers
        .try_reserve(1)
        .map_err(|_| ScalarRenderError::Overflow)?;
    state.next_layer_slot += 1;
    let slot = &mut state.layer_pool[slot_index];
    let buffer = slot.buffer.get_or_insert_with(RgbaBuffer::empty);
    buffer.ensure_dimensions(width, height)?;
    for rect in damage {
        buffer.clear_rect(*rect, Color::TRANSPARENT);
    }
    slot.clip_tokens.clear();
    slot.clip_tokens
        .try_reserve(clip_depth)
        .map_err(|_| ScalarRenderError::Overflow)?;
    slot.clip_tokens
        .extend(state.clips.iter().map(|entry| entry.token));
    slot.composite_clips.clear();
    let complex_count = state.clips[parent_depth..]
        .iter()
        .flat_map(|entry| {
            let end = entry.first_shape + entry.shape_count;
            state.clip_shapes[entry.first_shape..end].iter()
        })
        .filter(|shape| shape.is_complex())
        .count();
    slot.composite_clips
        .try_reserve(complex_count)
        .map_err(|_| ScalarRenderError::Overflow)?;
    for entry in &state.clips[parent_depth..] {
        let end = entry
            .first_shape
            .checked_add(entry.shape_count)
            .ok_or(ScalarRenderError::Overflow)?;
        let shapes = state
            .clip_shapes
            .get(entry.first_shape..end)
            .ok_or(ScalarRenderError::Overflow)?;
        slot.composite_clips
            .extend(shapes.iter().copied().filter(|shape| shape.is_complex()));
    }
    slot.id = Some(id);
    slot.clip_depth = clip_depth;
    state.active_layers.push(slot_index);
    Ok(())
}

/// Closes the innermost layer only when its exact clip stack remains paired.
pub(super) fn end_layer(state: &mut RenderState, id: LayerId) -> Result<(), ScalarRenderError> {
    let index = state
        .active_layers
        .last()
        .copied()
        .ok_or(ScalarRenderError::LayerStackMismatch)?;
    let layer = &state.layer_pool[index];
    if layer.id != Some(id) || !state.clip_stack_matches(layer) {
        return Err(ScalarRenderError::LayerStackMismatch);
    }
    state.active_layers.pop();
    state
        .finished_layers
        .try_reserve(1)
        .map_err(|_| ScalarRenderError::Overflow)?;
    state.finished_layers.push(index);
    Ok(())
}

/// Composites the latest matching finished layer and keeps its pixel storage in the pool.
pub(super) fn composite(
    state: &mut RenderState,
    root: &mut RgbaBuffer,
    id: LayerId,
    opacity: f32,
    damage: &[kpui_scene::DamageRect],
) -> Result<(), ScalarRenderError> {
    if state
        .active_layers
        .iter()
        .any(|index| state.layer_pool[*index].id == Some(id))
    {
        return Err(ScalarRenderError::MissingFinishedLayer);
    }
    let position = state
        .finished_layers
        .iter()
        .rposition(|index| state.layer_pool[*index].id == Some(id))
        .ok_or(ScalarRenderError::MissingFinishedLayer)?;
    let source_index = state.finished_layers[position];
    if !state.clip_stack_matches(&state.layer_pool[source_index]) {
        return Err(ScalarRenderError::LayerStackMismatch);
    }
    state.finished_layers.remove(position);
    if let Some(target_index) = state.active_layers.last().copied() {
        let (target_slot, source_slot) =
            two_layer_slots_mut(&mut state.layer_pool, target_index, source_index)?;
        let target = target_slot
            .buffer
            .as_mut()
            .ok_or(ScalarRenderError::LayerStackMismatch)?;
        let source = source_slot
            .buffer
            .as_ref()
            .ok_or(ScalarRenderError::LayerStackMismatch)?;
        composite_layer(
            target,
            source,
            opacity,
            &source_slot.composite_clips,
            damage,
        )
    } else {
        let source_slot = state
            .layer_pool
            .get(source_index)
            .ok_or(ScalarRenderError::LayerStackMismatch)?;
        let source = source_slot
            .buffer
            .as_ref()
            .ok_or(ScalarRenderError::LayerStackMismatch)?;
        composite_layer(root, source, opacity, &source_slot.composite_clips, damage)
    }
}

/// Returns two distinct pooled layers as mutable references without cloning either buffer.
fn two_layer_slots_mut(
    slots: &mut [LayerSlot],
    target_index: usize,
    source_index: usize,
) -> Result<(&mut LayerSlot, &mut LayerSlot), ScalarRenderError> {
    if target_index == source_index {
        return Err(ScalarRenderError::LayerStackMismatch);
    }
    if target_index < source_index {
        let (left, right) = slots.split_at_mut(source_index);
        Ok((
            left.get_mut(target_index)
                .ok_or(ScalarRenderError::LayerStackMismatch)?,
            right
                .first_mut()
                .ok_or(ScalarRenderError::LayerStackMismatch)?,
        ))
    } else {
        let (left, right) = slots.split_at_mut(target_index);
        Ok((
            right
                .first_mut()
                .ok_or(ScalarRenderError::LayerStackMismatch)?,
            left.get_mut(source_index)
                .ok_or(ScalarRenderError::LayerStackMismatch)?,
        ))
    }
}

/// Composites group opacity and captured complex clips only inside the requested damage.
fn composite_layer(
    target: &mut RgbaBuffer,
    layer: &RgbaBuffer,
    opacity: f32,
    clip_stack: &[ClipShape],
    damage: &[kpui_scene::DamageRect],
) -> Result<(), ScalarRenderError> {
    let opacity = coverage_byte(opacity);
    if opacity == 0 {
        return Ok(());
    }
    let stride = target.width() as usize * 4;
    for rect in damage {
        let x0 = rect.x0.max(0).min(target.width() as i32) as usize;
        let y0 = rect.y0.max(0).min(target.height() as i32) as usize;
        let x1 = rect.x1.max(0).min(target.width() as i32) as usize;
        let y1 = rect.y1.max(0).min(target.height() as i32) as usize;
        for y in y0..y1 {
            for x in x0..x1 {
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
    }
    Ok(())
}

/// Returns the active offscreen target or the root framebuffer when no layer is open.
pub(super) fn active_target<'a>(
    root: &'a mut RgbaBuffer,
    layer_pool: &'a mut [LayerSlot],
    active_layers: &[usize],
) -> Result<&'a mut RgbaBuffer, ScalarRenderError> {
    let Some(index) = active_layers.last().copied() else {
        return Ok(root);
    };
    layer_pool[index]
        .buffer
        .as_mut()
        .ok_or(ScalarRenderError::LayerStackMismatch)
}
