// @author kongweiguang

//! Frame-plan reconstruction that keeps render operation indices stable.

use std::collections::HashSet;

use kpui_scene::{DamageRect, FramePlan, LayerId, PrimitiveRange, RenderOp};

/// Rebuilds all exposed `FramePlan` components while preserving operation indices.
pub(super) fn rebuild_plan(
    source: &FramePlan,
    old_ops: &[RenderOp],
    culled: &HashSet<(usize, usize)>,
) -> Option<FramePlan> {
    let mut quads = Vec::with_capacity(source.quads().len());
    let mut ops = Vec::with_capacity(old_ops.len());
    for (op_index, op) in old_ops.iter().copied().enumerate() {
        let RenderOp::Draw(range) = op else {
            ops.push(op);
            continue;
        };
        let start = u32::try_from(quads.len()).ok()?;
        let source_start = usize::try_from(range.start).ok()?;
        let range_count = usize::try_from(range.count).ok()?;
        let mut kept = 0_u32;
        for range_offset in 0..range_count {
            if culled.contains(&(op_index, range_offset)) {
                continue;
            }
            let quad = *source
                .quads()
                .get(source_start.checked_add(range_offset)?)?;
            quads.push(quad);
            kept = kept.checked_add(1)?;
        }
        ops.push(RenderOp::Draw(PrimitiveRange { start, count: kept }));
    }
    let mut rebuilt = FramePlan::new(source.viewport(), source.clear_color(), source.revision())
        .with_quads(quads)
        .with_glyph_instances(source.glyph_instances().to_vec())
        .with_sprite_instances(source.sprite_instances().to_vec())
        .with_retained_glyphs(source.retained_glyphs().to_vec())
        .with_retained_sprites(source.retained_sprites().to_vec())
        .with_clips(copy_clips(source))
        .with_ops(ops)
        .with_draw_streams(
            source.draw_streams().to_vec(),
            source.draw_segments().to_vec(),
        )
        .with_damage(source.damage().to_vec());
    for layer in layers_in(old_ops) {
        rebuilt = rebuilt.with_layer_opacity(layer, source.layer_opacity(layer));
    }
    Some(rebuilt)
}

/// Copies contiguous clip records through the public indexed lookup.
fn copy_clips(plan: &FramePlan) -> Vec<DamageRect> {
    let mut clips = Vec::new();
    let mut raw = 1_u32;
    while let Some(rect) = plan.clip_rect(raw) {
        clips.push(rect);
        let Some(next) = raw.checked_add(1) else {
            break;
        };
        raw = next;
    }
    clips
}

/// Collects layer IDs whose opacity affects the operation stream.
fn layers_in(ops: &[RenderOp]) -> Vec<LayerId> {
    let mut layers = Vec::new();
    for op in ops {
        let layer = match op {
            RenderOp::BeginLayer(layer)
            | RenderOp::EndLayer(layer)
            | RenderOp::Composite(layer) => Some(*layer),
            _ => None,
        };
        if let Some(layer) = layer
            && !layers.contains(&layer)
        {
            layers.push(layer);
        }
    }
    layers
}
