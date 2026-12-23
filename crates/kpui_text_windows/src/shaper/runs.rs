// @author kongweiguang

//! Glyph shaping, cluster mapping, run reordering, and overhang measurement.

mod resources;

use super::{GlyphShapeInput, NativeGlyphs, fallback::FontSegment, shape_glyphs};
use crate::TextError;
use crate::cache_bridge::{BackendInner, GlyphRunDescriptor};
use crate::com;
use crate::com::analysis_sink::AnalysisData;
use crate::utf16::Utf16Text;
use kpui_text::{
    FontResourceLease, GlyphKeyLease, LineMetrics, ParagraphRequest, PositionedGlyph,
    PositionedGlyphRun, ReservationBackedBuilder, RunFontBinding, TextRange, TextSpanStyle,
    quantize_px_q6,
};
use kpui_types::{Px, Rect};
use resources::{cluster_ranges, glyph_cluster_range, measure_ink, raster_key, variation_instance};

#[derive(Debug)]
pub(crate) struct ShapedLine {
    pub(crate) metrics: LineMetrics,
    pub(crate) runs: Vec<PositionedGlyphRun>,
}

#[derive(Debug)]
struct DraftGlyph {
    cache_id: kpui_types::GlyphCacheId,
    key_lease: GlyphKeyLease,
    glyph_id: u16,
    byte_offset: usize,
    byte_len: u8,
    advance: f32,
    advance_offset: f32,
    baseline_offset: f32,
    ink_relative: Rect<Px>,
}

#[derive(Debug)]
struct DraftRun {
    style: TextSpanStyle,
    resource: FontResourceLease,
    binding: RunFontBinding,
    bidi_level: u8,
    glyphs: Vec<DraftGlyph>,
    ascent: f32,
    descent: f32,
    height: f32,
}

/// Inputs for shaping and positioning one visual line.
pub(crate) struct LineShapeInput<'a> {
    pub(crate) request: &'a ParagraphRequest,
    pub(crate) analysis: &'a AnalysisData,
    pub(crate) mapped: &'a Utf16Text,
    pub(crate) segments: &'a [FontSegment],
    pub(crate) line_index: u32,
    pub(crate) range: TextRange,
    pub(crate) top: f32,
    pub(crate) font_revision: kpui_types::Revision,
    pub(crate) reservation: &'a ReservationBackedBuilder,
}

/// Shapes every font segment and positions its runs in visual order on one line.
pub(crate) fn shape_line(
    inner: &BackendInner,
    input: LineShapeInput<'_>,
) -> Result<ShapedLine, TextError> {
    let LineShapeInput {
        request,
        analysis: _analysis,
        mapped,
        segments,
        line_index,
        range,
        top,
        font_revision,
        reservation,
    } = input;
    let start_byte = range.start;
    let end_byte = range.end;
    let mut drafts = Vec::with_capacity(segments.len());
    for segment in segments {
        drafts.push(shape_segment(
            inner,
            request,
            mapped,
            segment,
            font_revision,
            reservation,
        )?);
    }
    reorder_runs(&mut drafts);
    let (ascent, descent, target_height) = line_vertical_metrics(request, &drafts);
    let line_height = target_height.max(1.0);
    let baseline = top + (line_height - ascent - descent).max(0.0) * 0.5 + ascent;
    let mut pen = 0.0f32;
    let mut positioned = Vec::with_capacity(drafts.len());
    let mut line_ink = None;
    for draft in drafts {
        let mut glyphs = Vec::with_capacity(draft.glyphs.len());
        let mut key_leases = Vec::with_capacity(draft.glyphs.len());
        for glyph in draft.glyphs {
            let glyph_x = pen + glyph.advance_offset;
            let glyph_baseline = baseline - glyph.baseline_offset;
            let ink = translate(glyph.ink_relative, glyph_x, glyph_baseline);
            line_ink = union_rect(line_ink, ink);
            glyphs.push(PositionedGlyph {
                cache_id: glyph.cache_id,
                glyph_id: u32::from(glyph.glyph_id),
                byte_offset: glyph.byte_offset,
                char_byte_len: glyph.byte_len,
                x: Px(glyph_x),
                baseline_y: Px(glyph_baseline),
                advance: Px(glyph.advance),
                ink_rect: ink,
            });
            key_leases.push(glyph.key_lease);
            pen += glyph.advance;
        }
        if !glyphs.is_empty() {
            positioned.push(
                PositionedGlyphRun::new(line_index, draft.style, glyphs)
                    .with_font_binding(draft.binding, draft.resource)
                    .with_glyph_key_leases(key_leases),
            );
        }
    }
    let ink_bounds = line_ink.unwrap_or_else(|| Rect::from_xywh(0.0, top, 0.0, 0.0));
    Ok(ShapedLine {
        metrics: LineMetrics {
            line_index,
            range: TextRange::new(start_byte, end_byte),
            top_y: Px(top),
            height: Px(line_height),
            baseline_y: Px(baseline),
            advance_width: Px(pen.max(0.0)),
            ink_bounds,
        },
        runs: positioned,
    })
}

/// Calls DirectWrite `GetGlyphs` and `GetGlyphPlacements` for one validated fallback run.
fn shape_segment(
    inner: &BackendInner,
    request: &ParagraphRequest,
    mapped: &Utf16Text,
    segment: &FontSegment,
    font_revision: kpui_types::Revision,
    reservation: &ReservationBackedBuilder,
) -> Result<DraftRun, TextError> {
    let text = &mapped.units()[segment.start_unit..segment.end_unit];
    let locale: Vec<u16> = request.locale().encode_utf16().collect();
    let em_size = segment.style.font_size().0 * segment.font_scale;
    let shaped = shape_glyphs(GlyphShapeInput {
        analyzer: &inner.analyzer,
        text,
        face: &segment.face,
        script: &segment.script,
        rtl: !segment.bidi_level.is_multiple_of(2),
        locale: &locale,
        em_size,
        reservation,
    })?;
    let physical_scale = request.scale_factor().get() as f32;
    let variation = variation_instance(segment.style)?;
    let raster_size_q6 = quantize_px_q6(Px(em_size), request.scale_factor())?;
    let binding = RunFontBinding::new(
        segment.resource.resource_id(),
        font_revision.0,
        0,
        variation,
        raster_size_q6,
        u16::from(segment.style.is_italic()),
    );
    let glyphs = build_glyph_drafts(
        GlyphDraftContext {
            inner,
            request,
            mapped,
            segment,
            font_revision,
            em_size,
            physical_scale,
        },
        &shaped,
    )?;
    let metrics = com::face_metrics(&segment.face);
    let units = f32::from(metrics.design_units_per_em.max(1));
    let ascent = f32::from(metrics.ascent) * em_size / units;
    let descent = f32::from(metrics.descent) * em_size / units;
    let font_height = ascent + descent + f32::from(metrics.line_gap).max(0.0) * em_size / units;
    Ok(DraftRun {
        style: segment.style,
        resource: segment.resource.clone(),
        binding,
        bidi_level: segment.bidi_level,
        glyphs,
        ascent,
        descent,
        height: (segment.style.font_size().0 * segment.style.line_height_factor()).max(font_height),
    })
}

struct GlyphDraftContext<'a> {
    inner: &'a BackendInner,
    request: &'a ParagraphRequest,
    mapped: &'a Utf16Text,
    segment: &'a FontSegment,
    font_revision: kpui_types::Revision,
    em_size: f32,
    physical_scale: f32,
}

/// Interns and measures each native glyph while preserving its UTF-8 cluster range.
fn build_glyph_drafts(
    context: GlyphDraftContext<'_>,
    shaped: &NativeGlyphs,
) -> Result<Vec<DraftGlyph>, TextError> {
    let clusters = cluster_ranges(context.segment, context.mapped, &shaped.clusters);
    let mut glyphs = Vec::with_capacity(shaped.count);
    for glyph_index in 0..shaped.count {
        let (unit_start, unit_end) = glyph_cluster_range(
            glyph_index,
            shaped,
            &clusters,
            context.segment.start_unit,
            context.segment.end_unit,
        );
        let byte_start = context
            .mapped
            .unit_to_byte(unit_start)
            .unwrap_or(context.segment.start_byte);
        let cluster_end = context.mapped.unit_to_byte(unit_end).unwrap_or(byte_start);
        let scalar_end = context
            .mapped
            .next_scalar_unit(unit_start)
            .unwrap_or(unit_end);
        let scalar_byte_end = context
            .mapped
            .unit_to_byte(scalar_end)
            .unwrap_or(cluster_end);
        let cluster_len = cluster_end.saturating_sub(byte_start);
        let byte_len = if cluster_len > 0 && cluster_len <= usize::from(u8::MAX) {
            cluster_len
        } else {
            scalar_byte_end
                .saturating_sub(byte_start)
                .min(usize::from(u8::MAX))
        };
        let glyph_id = shaped.indices[glyph_index];
        let advance = shaped.advances[glyph_index];
        let offset = shaped.offsets[glyph_index];
        let relative_ink = measure_ink(
            context.inner,
            &context.segment.face,
            glyph_id,
            context.em_size,
            context.physical_scale,
        )?;
        let (key, variation) = raster_key(
            context.segment,
            glyph_id,
            context.em_size,
            context.request.scale_factor(),
            context.font_revision,
        )?;
        let binding = RunFontBinding::new(
            context.segment.resource.resource_id(),
            context.font_revision.0,
            0,
            variation,
            key.size_q6(),
            u16::from(context.segment.style.is_italic()),
        );
        let descriptor = GlyphRunDescriptor {
            resource: context.segment.resource.clone(),
            binding,
            key_lease: None,
            glyph_id,
            font_em_size: context.em_size,
            scale: context.physical_scale,
            ink_bounds: relative_ink,
        };
        let key_lease = context.inner.intern_descriptor(key, descriptor)?;
        glyphs.push(DraftGlyph {
            cache_id: key_lease.glyph_id(),
            key_lease,
            glyph_id,
            byte_offset: byte_start,
            byte_len: byte_len as u8,
            advance,
            advance_offset: offset.advance_offset,
            baseline_offset: offset.ascender_offset,
            ink_relative: relative_ink,
        });
    }
    Ok(glyphs)
}

/// Reorders logical runs using the UAX #9 descending-level reversal rule.
fn reorder_runs(runs: &mut [DraftRun]) {
    let Some(max_level) = runs.iter().map(|run| run.bidi_level).max() else {
        return;
    };
    let Some(min_odd) = runs
        .iter()
        .map(|run| run.bidi_level)
        .filter(|level| level % 2 == 1)
        .min()
    else {
        return;
    };
    for level in (min_odd..=max_level).rev() {
        let mut start = 0;
        while start < runs.len() {
            while start < runs.len() && runs[start].bidi_level < level {
                start += 1;
            }
            let mut end = start;
            while end < runs.len() && runs[end].bidi_level >= level {
                end += 1;
            }
            runs[start..end].reverse();
            start = end;
        }
    }
}

/// Computes one shared baseline and line height from all selected fallback faces.
fn line_vertical_metrics(request: &ParagraphRequest, runs: &[DraftRun]) -> (f32, f32, f32) {
    if runs.is_empty() {
        let style = request.base_style();
        let ascent = style.font_size().0 * 0.8;
        let descent = style.font_size().0 * 0.2;
        return (
            ascent,
            descent,
            (style.font_size().0 * style.line_height_factor()).max(1.0),
        );
    }
    let ascent = runs.iter().map(|run| run.ascent).fold(0.0, f32::max);
    let descent = runs.iter().map(|run| run.descent).fold(0.0, f32::max);
    let height = runs.iter().map(|run| run.height).fold(0.0, f32::max);
    (ascent, descent, height.max(ascent + descent))
}

/// Translates a glyph-local ink rectangle to its final line position.
fn translate(rect: Rect<Px>, x: f32, baseline: f32) -> Rect<Px> {
    Rect::from_xywh(
        x + rect.origin.x.0,
        baseline + rect.origin.y.0,
        rect.size.width.0,
        rect.size.height.0,
    )
}

/// Unions nonempty ink rectangles and leaves empty glyphs out of the damage bounds.
fn union_rect(current: Option<Rect<Px>>, next: Rect<Px>) -> Option<Rect<Px>> {
    if next.size.width.0 <= 0.0 || next.size.height.0 <= 0.0 {
        return current;
    }
    Some(match current {
        None => next,
        Some(old) => {
            let left = old.origin.x.0.min(next.origin.x.0);
            let top = old.origin.y.0.min(next.origin.y.0);
            let right = old.max_x().max(next.max_x());
            let bottom = old.max_y().max(next.max_y());
            Rect::from_xywh(left, top, right - left, bottom - top)
        }
    })
}
