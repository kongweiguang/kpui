// @author kongweiguang

//! Typed stream assembly kept separate from store mutation and validation.

use super::batching::plan_batches;
use super::error::SceneError;
use super::types::{BatchKey, BatchPrimitive, SceneBarrier, SceneItem, ScenePrimitive};
use crate::DamageRect;
use crate::gpu_abi::{FrameRemapper, QuadInstance};
use crate::ops::{DrawStream, PrimitiveKind, PrimitiveRange, RenderOp};
use crate::planner::targets::{PaintRole, PrimitiveSpan};
use crate::retained::{ClipRecord, ClipTable, RetainedGlyph, RetainedSprite, TransformTable};
use kpui_types::SurfaceId;

pub(super) struct FrameStreams {
    pub(super) quads: Vec<QuadInstance>,
    pub(super) glyphs: Vec<RetainedGlyph>,
    pub(super) sprites: Vec<RetainedSprite>,
    pub(super) ops: Vec<RenderOp>,
    pub(super) draw_streams: Vec<DrawStream>,
    pub(super) segments: Vec<crate::DrawSegment>,
    pub(super) source_spans: Vec<Option<PrimitiveSpan>>,
}

/// Builds isolated typed primitive ranges while preserving every hard barrier position.
pub(super) fn assemble_streams(
    legacy_quads: &[QuadInstance],
    items: &[SceneItem],
    surface: SurfaceId,
    transforms: &TransformTable,
    clips: &ClipTable,
    barriers: &[SceneBarrier],
) -> Result<FrameStreams, SceneError> {
    let mut output = SceneOutput::new(legacy_quads, items.len())?;
    let mut start = 0;
    for barrier in barriers {
        append_region(
            &items[start..barrier.before_item],
            surface,
            transforms,
            clips,
            &mut output,
        )?;
        output.ops.push(barrier.op);
        output.sequence = output
            .sequence
            .checked_add(1)
            .ok_or(SceneError::PrimitiveCountOverflow)?;
        start = barrier.before_item;
    }
    append_region(&items[start..], surface, transforms, clips, &mut output)?;
    Ok(output.finish())
}

struct SceneOutput {
    quads: Vec<QuadInstance>,
    glyphs: Vec<RetainedGlyph>,
    sprites: Vec<RetainedSprite>,
    ops: Vec<RenderOp>,
    streams: Vec<DrawStream>,
    remapper: FrameRemapper,
    sequence: u32,
    source_spans: Vec<Option<PrimitiveSpan>>,
}

impl SceneOutput {
    /// Seeds compatibility quads before the retained typed streams.
    fn new(legacy_quads: &[QuadInstance], item_count: usize) -> Result<Self, SceneError> {
        let mut output = Self {
            quads: legacy_quads.to_vec(),
            glyphs: Vec::new(),
            sprites: Vec::new(),
            ops: Vec::new(),
            streams: Vec::new(),
            remapper: FrameRemapper::new(),
            sequence: 0,
            source_spans: vec![None; item_count],
        };
        if !legacy_quads.is_empty() {
            let range = primitive_range(0, legacy_quads.len())?;
            output.ops.push(RenderOp::Draw(range));
            output.streams.push(DrawStream {
                kind: PrimitiveKind::Quad,
                range,
                segment: 0,
                op_index: 0,
                sequence: 0,
            });
            output.sequence = 1;
        }
        Ok(output)
    }

    /// Finalizes owned streams and transfers the remapper's segment tables.
    fn finish(self) -> FrameStreams {
        FrameStreams {
            quads: self.quads,
            glyphs: self.glyphs,
            sprites: self.sprites,
            ops: self.ops,
            draw_streams: self.streams,
            segments: self.remapper.segments().to_vec(),
            source_spans: self.source_spans,
        }
    }
}

fn append_region(
    items: &[SceneItem],
    surface: SurfaceId,
    transforms: &TransformTable,
    clips: &ClipTable,
    output: &mut SceneOutput,
) -> Result<(), SceneError> {
    let batch_items = to_batch_items(items, surface);
    for batch in &plan_batches(&batch_items).batches {
        append_batch(batch, items, transforms, clips, output)?;
    }
    Ok(())
}

fn to_batch_items(items: &[SceneItem], surface: SurfaceId) -> Vec<BatchPrimitive> {
    items
        .iter()
        .map(|item| BatchPrimitive {
            bounds: item.bounds,
            key: BatchKey {
                kind: item.kind,
                render_target: surface,
                atlas_page: 0,
                blend_mode: item.blend_mode,
                clip_id: item.clip(),
            },
        })
        .collect()
}

fn append_batch(
    batch: &super::types::PlannedBatch,
    items: &[SceneItem],
    transforms: &TransformTable,
    clips: &ClipTable,
    output: &mut SceneOutput,
) -> Result<(), SceneError> {
    let mut active = None;
    for source_index in &batch.source_indices {
        let item = items[*source_index];
        let mapped = output
            .remapper
            .map(item.transform(), item.clip(), transforms, clips)?;
        let index = append_item(item, mapped.packed, output)?;
        let source_span =
            PrimitiveSpan::new(index, 1, mapped.segment, item.kind, paint_role(item.kind));
        let source_slot = output
            .source_spans
            .get_mut(*source_index)
            .ok_or(SceneError::InvalidHitIndex)?;
        *source_slot = Some(source_span);
        if active.is_some_and(|chunk: StreamChunk| chunk.segment != mapped.segment) {
            close_stream(active.take(), output)?;
            output.sequence = output
                .sequence
                .checked_add(1)
                .ok_or(SceneError::PrimitiveCountOverflow)?;
        }
        let chunk = active.get_or_insert(StreamChunk {
            kind: item.kind,
            segment: mapped.segment,
            start: index,
            count: 0,
        });
        chunk.count = chunk
            .count
            .checked_add(1)
            .ok_or(SceneError::PrimitiveCountOverflow)?;
    }
    close_stream(active, output)?;
    output.sequence = output
        .sequence
        .checked_add(1)
        .ok_or(SceneError::PrimitiveCountOverflow)?;
    Ok(())
}

#[derive(Clone, Copy)]
struct StreamChunk {
    kind: PrimitiveKind,
    segment: u32,
    start: u32,
    count: u32,
}

fn close_stream(chunk: Option<StreamChunk>, output: &mut SceneOutput) -> Result<(), SceneError> {
    let Some(chunk) = chunk else {
        return Ok(());
    };
    let range = PrimitiveRange {
        start: chunk.start,
        count: chunk.count,
    };
    let op_index =
        u32::try_from(output.ops.len()).map_err(|_| SceneError::PrimitiveCountOverflow)?;
    output.streams.push(DrawStream {
        kind: chunk.kind,
        range,
        segment: chunk.segment,
        op_index,
        sequence: output.sequence,
    });
    if chunk.kind == PrimitiveKind::Quad {
        output.ops.push(RenderOp::Draw(range));
    }
    Ok(())
}

fn paint_role(kind: PrimitiveKind) -> PaintRole {
    match kind {
        PrimitiveKind::Quad => PaintRole::Fill,
        PrimitiveKind::MonoGlyph | PrimitiveKind::ClearTypeGlyph => PaintRole::Text,
        PrimitiveKind::ColorSprite => PaintRole::Fill,
    }
}

fn append_item(item: SceneItem, packed: u32, output: &mut SceneOutput) -> Result<u32, SceneError> {
    let index = match item.primitive {
        ScenePrimitive::Quad(quad) => {
            output.quads.push(QuadInstance {
                bounds: quad.bounds,
                corner_radii_q2: quantize_q2(quad.corner_radii)?,
                border_widths_q2: quantize_q2(quad.border_widths)?,
                bg_color_a: quad.bg_color_a.0,
                bg_color_b: quad.bg_color_b.0,
                border_color: quad.border_color.0,
                xform_and_clip: packed,
            });
            output.quads.len() - 1
        }
        ScenePrimitive::Glyph(glyph) => {
            output.glyphs.push(glyph);
            output.glyphs.len() - 1
        }
        ScenePrimitive::Sprite(sprite) => {
            output.sprites.push(sprite);
            output.sprites.len() - 1
        }
    };
    u32::try_from(index).map_err(|_| SceneError::PrimitiveCountOverflow)
}

fn quantize_q2(values: [f32; 4]) -> Result<[u16; 4], SceneError> {
    let mut output = [0; 4];
    for (index, value) in values.into_iter().enumerate() {
        if !value.is_finite() || value < 0.0 {
            return Err(SceneError::InvalidBounds);
        }
        output[index] = (value * 4.0).round().clamp(0.0, f32::from(u16::MAX)) as u16;
    }
    Ok(output)
}

fn primitive_range(start: usize, count: usize) -> Result<PrimitiveRange, SceneError> {
    Ok(PrimitiveRange {
        start: u32::try_from(start).map_err(|_| SceneError::PrimitiveCountOverflow)?,
        count: u32::try_from(count).map_err(|_| SceneError::PrimitiveCountOverflow)?,
    })
}

/// Converts validated clip bounds to the conservative integer table used by scalar consumers.
pub(super) fn clip_rects(clips: &ClipTable) -> Vec<DamageRect> {
    clips
        .records()
        .iter()
        .map(|clip| clip_to_damage(*clip))
        .collect()
}

fn clip_to_damage(clip: ClipRecord) -> DamageRect {
    let [x, y, width, height] = clip.bounds;
    DamageRect::new(
        x.floor().clamp(i32::MIN as f32, i32::MAX as f32) as i32,
        y.floor().clamp(i32::MIN as f32, i32::MAX as f32) as i32,
        (x + width).ceil().clamp(i32::MIN as f32, i32::MAX as f32) as i32,
        (y + height).ceil().clamp(i32::MIN as f32, i32::MAX as f32) as i32,
    )
}
