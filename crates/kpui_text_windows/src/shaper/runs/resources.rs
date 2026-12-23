// @author kongweiguang

//! DirectWrite cluster conversion, canonical font identity, and ink measurement.

use super::union_rect;
use crate::cache_bridge::BackendInner;
use crate::com::{self, ComPtr, vtables::*};
use crate::shaper::NativeGlyphs;
use crate::shaper::fallback::FontSegment;
use crate::utf16::Utf16Text;
use kpui_text::{
    GlyphRasterKey, RasterMode, RasterTransformClass, TextError, TextSpanStyle,
    VariationAxisCoordinate, VariationInstanceId, quantize_px_q6,
};
use kpui_types::{Px, Rect, ScaleFactor};
use std::collections::HashMap;
use std::sync::Arc;

/// Maps each DirectWrite cluster-map value to the UTF-16 range of its source characters.
pub(super) fn cluster_ranges(
    segment: &FontSegment,
    mapped: &Utf16Text,
    cluster_map: &[u16],
) -> HashMap<u16, (usize, usize)> {
    let mut clusters = HashMap::new();
    let mut unit = segment.start_unit;
    while unit < segment.end_unit {
        let local = unit - segment.start_unit;
        let cluster = cluster_map.get(local).copied().unwrap_or(0);
        let next = mapped
            .next_scalar_unit(unit)
            .unwrap_or(segment.end_unit)
            .min(segment.end_unit);
        clusters
            .entry(cluster)
            .and_modify(|range: &mut (usize, usize)| range.1 = next)
            .or_insert((unit, next));
        unit = next;
    }
    clusters
}

/// Finds the source cluster that owns a glyph despite malformed native cluster maps.
pub(super) fn glyph_cluster_range(
    glyph_index: usize,
    shaped: &NativeGlyphs,
    clusters: &HashMap<u16, (usize, usize)>,
    segment_start: usize,
    segment_end: usize,
) -> (usize, usize) {
    let mut starts = Vec::new();
    for (index, properties) in shaped.properties.iter().enumerate().take(shaped.count) {
        if properties.bits & (1 << 4) != 0 || index == 0 {
            starts.push(index);
        }
    }
    let group = starts
        .iter()
        .copied()
        .take_while(|start| *start <= glyph_index)
        .last()
        .unwrap_or(0);
    let cluster = shaped
        .clusters
        .iter()
        .copied()
        .find(|value| usize::from(*value) == group)
        .or_else(|| {
            shaped
                .clusters
                .iter()
                .copied()
                .find(|value| usize::from(*value) <= group)
        })
        .unwrap_or(0);
    clusters
        .get(&cluster)
        .copied()
        .unwrap_or((segment_start, segment_end))
}

/// Measures four phase bounds at the canonical glyph origin without run placement offsets.
pub(super) fn measure_ink(
    inner: &BackendInner,
    face: &Arc<ComPtr<IDWriteFontFace>>,
    glyph: u16,
    em_size: f32,
    scale: f32,
) -> Result<Rect<Px>, TextError> {
    let canonical_advance = com::canonical_glyph_advance(face.as_ref(), glyph, em_size)?;
    let mut union = None;
    for phase in 0..=3 {
        let analysis = com::create_glyph_analysis(
            &inner.factory,
            com::GlyphAnalysisInput {
                face: face.as_ref(),
                glyph,
                em_size,
                advance: canonical_advance,
                offset: DWriteGlyphOffset::default(),
                scale,
                phase_q2: phase,
            },
        )?;
        let rect = com::alpha_bounds(&analysis, true)?;
        let width = rect.right.saturating_sub(rect.left).max(0) as f32 / scale;
        let height = rect.bottom.saturating_sub(rect.top).max(0) as f32 / scale;
        union = union_rect(
            union,
            Rect::from_xywh(
                rect.left as f32 / scale,
                rect.top as f32 / scale,
                width,
                height,
            ),
        );
    }
    Ok(union.unwrap_or_else(|| Rect::from_xywh(0.0, 0.0, 0.0, 0.0)))
}

/// Builds the full raster key from a stable lease ID and exact 64-bit font generation.
pub(super) fn raster_key(
    segment: &FontSegment,
    glyph: u16,
    em_size: f32,
    scale_factor: ScaleFactor,
    revision: kpui_types::Revision,
) -> Result<(GlyphRasterKey, VariationInstanceId), TextError> {
    let size_q6 = quantize_px_q6(Px(em_size), scale_factor)?;
    let variation = variation_instance(segment.style)?;
    let key = GlyphRasterKey::new(segment.resource.resource_id().get(), glyph, size_q6)
        .with_font_resource_revision(revision.0)
        .with_variation_hash(segment.style.variation_hash())
        .with_variation_instance(variation)
        .with_weight(segment.style.weight())
        .with_italic(segment.style.is_italic())
        .with_raster_mode(RasterMode::Grayscale)
        .with_subpixel_phase_q2(0)
        .with_transform_class(RasterTransformClass::Identity);
    Ok((key, variation))
}

/// Interns the requested weight as an exact normalized `wght` coordinate.
pub(super) fn variation_instance(style: TextSpanStyle) -> Result<VariationInstanceId, TextError> {
    if !style.variation_instance().is_empty() {
        return Ok(style.variation_instance());
    }
    let normalized = ((f32::from(style.weight()) - 500.0) / 400.0).clamp(-1.0, 1.0);
    kpui_text::global_variation_registry().intern(&[VariationAxisCoordinate::new(
        u32::from_be_bytes(*b"wght"),
        normalized,
    )])
}
