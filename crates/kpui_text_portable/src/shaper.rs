// @author kongweiguang

//! Portable paragraph shaping and layout assembly using HarfRust, Skrifa, and UAX Unicode data.

pub(crate) mod font;
mod wrapping;

use crate::fonts::FONTS;
use font::{FontChoice, GlyphRasterDescriptor, RunShapeContext, choose_font, shape_run};
use kpui_text::{
    AllocationReservation, LineMetrics, ParagraphLayoutParts, ParagraphMetrics, ParagraphRequest,
    PositionedGlyphRun, ReservationBackedBuilder, TextError, TextRange, TextSpanStyle,
};
use kpui_types::{Px, Rect, Revision, Size};
use std::collections::HashMap;
use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::sync::{Arc, Mutex};
use unicode_bidi::{BidiInfo, Level};
use unicode_segmentation::UnicodeSegmentation;

#[derive(Clone, Copy, Debug)]
struct VisualGroup {
    start: usize,
    end: usize,
    level: u8,
    style: TextSpanStyle,
    choice: FontChoice,
}

struct ParagraphShapeContext<'a> {
    request: &'a ParagraphRequest,
    family_hash: u64,
    controller: &'a kpui_text::TextMemoryController,
    reservation: &'a ReservationBackedBuilder,
    registry: &'a kpui_text::GlyphKeyRegistry,
    descriptors: &'a Mutex<HashMap<kpui_types::GlyphCacheId, GlyphRasterDescriptor>>,
}

/// Shapes a request into checked line, glyph-run, grapheme, and `BiDi` data.
pub(crate) fn shape_paragraph(
    request: &ParagraphRequest,
    registry: &kpui_text::GlyphKeyRegistry,
    descriptors: &Mutex<HashMap<kpui_types::GlyphCacheId, GlyphRasterDescriptor>>,
    controller: &kpui_text::TextMemoryController,
    reservation: &ReservationBackedBuilder,
) -> Result<ParagraphLayoutParts, TextError> {
    let estimate = request
        .text()
        .len()
        .checked_mul(96)
        .and_then(|bytes| bytes.checked_add(2048))
        .ok_or(TextError::BudgetExhausted)?;
    let _intermediate_reservation: AllocationReservation =
        reservation.reserve_allocation(estimate)?;
    validate_request(request)?;
    let text = request.text();
    let visual_ranges = make_visual_ranges(request)?;
    let boundaries = grapheme_boundaries(text);
    let bidi_levels = paragraph_bidi_levels(text, &boundaries);
    let context = ParagraphShapeContext {
        request,
        family_hash: hash_family(request),
        controller,
        reservation,
        registry,
        descriptors,
    };
    let mut lines = Vec::with_capacity(visual_ranges.len());
    let mut runs = Vec::with_capacity(text.chars().count().saturating_add(1));
    let mut paragraph_ink = None;
    let mut max_width = 0.0f32;
    let mut top = 0.0f32;
    let mut first_baseline = 0.0f32;
    let mut last_baseline = 0.0f32;
    for (line_index, (start, end)) in visual_ranges.into_iter().enumerate() {
        let shaped = shape_visual_line((start, end), line_index as u32, top, &context)?;
        if line_index == 0 {
            first_baseline = shaped.metrics.baseline_y.0;
        }
        last_baseline = shaped.metrics.baseline_y.0;
        max_width = max_width.max(shaped.metrics.advance_width.0);
        merge_bounds(&mut paragraph_ink, shaped.metrics.ink_bounds);
        top += shaped.metrics.height.0;
        lines.push(shaped.metrics);
        runs.extend(shaped.runs);
    }
    if lines.is_empty() {
        return Err(TextError::InvalidLayoutMetrics);
    }
    let metrics = ParagraphMetrics::new_checked(
        Size::new(Px(max_width), Px(top)),
        bounds_rect(paragraph_ink, top),
        Px(first_baseline),
        Px(last_baseline),
        lines.len() as u32,
        false,
    )?;
    Ok(
        ParagraphLayoutParts::new(Arc::clone(request.shared_text()), metrics, lines, runs)
            .with_source_revision(request.revision())
            .with_shape_revision(Revision(u64::from(request.font_collection_revision())))
            .with_scale_factor(request.scale_factor())
            .with_grapheme_boundaries(boundaries)
            .with_bidi_levels(bidi_levels),
    )
}

#[derive(Debug)]
struct ShapedLine {
    metrics: LineMetrics,
    runs: Vec<PositionedGlyphRun>,
}

/// Produces mandatory hard lines first, then applies UAX #14 and grapheme-safe wrapping.
fn make_visual_ranges(request: &ParagraphRequest) -> Result<Vec<(usize, usize)>, TextError> {
    let mut ranges = Vec::new();
    for (start, end) in wrapping::hard_line_ranges(request.text()) {
        let segment = &request.text()[start..end];
        ranges.extend(wrapping::wrap_segment(
            segment,
            start,
            request.max_width().map(|width| width.0),
            request.wrap_mode(),
            request.base_style().font_size().0,
        )?);
    }
    Ok(ranges)
}

/// Shapes one visual line and returns its metrics and visually ordered runs.
fn shape_visual_line(
    range: (usize, usize),
    line_index: u32,
    top: f32,
    context: &ParagraphShapeContext<'_>,
) -> Result<ShapedLine, TextError> {
    let (start, end) = range;
    let request = context.request;
    let line_text = &request.text()[start..end];
    let bidi = BidiInfo::new(line_text, None);
    let groups = visual_groups(
        request,
        line_text,
        start,
        &bidi,
        context.controller,
        context.family_hash,
    );
    let line_height = groups
        .iter()
        .map(|group| group.style.font_size().0 * group.style.line_height_factor())
        .fold(
            request.base_style().font_size().0 * request.base_style().line_height_factor(),
            f32::max,
        )
        .ceil()
        .max(1.0);
    let baseline = top + line_height * 0.8;
    let shaped = shape_visual_groups(line_text, start, line_index, baseline, groups, context)?;
    Ok(ShapedLine {
        metrics: LineMetrics {
            line_index,
            range: TextRange::new(start, end),
            top_y: Px(top),
            height: Px(line_height),
            baseline_y: Px(baseline),
            advance_width: Px(shaped.advance),
            ink_bounds: line_ink_rect(shaped.ink, top, line_height),
        },
        runs: shaped.runs,
    })
}

#[derive(Debug)]
struct LineShape {
    runs: Vec<PositionedGlyphRun>,
    advance: f32,
    ink: Option<(f32, f32, f32, f32)>,
}

/// Shapes each style and direction group and unions its ink bounds on one line.
fn shape_visual_groups(
    line_text: &str,
    line_start: usize,
    line_index: u32,
    baseline: f32,
    groups: Vec<VisualGroup>,
    context: &ParagraphShapeContext<'_>,
) -> Result<LineShape, TextError> {
    let mut runs = Vec::with_capacity(groups.len());
    let mut line_ink = None;
    let mut cursor_x = 0.0f32;
    for group in groups {
        let shaped = shape_run(
            &line_text[group.start..group.end],
            RunShapeContext {
                choice: group.choice,
                global_start: line_start + group.start,
                baseline,
                x_origin: cursor_x,
                bidi_level: group.level,
                locale: context.request.locale(),
                scale_factor: context.request.scale_factor(),
                style: group.style,
                reservation: context.reservation,
            },
            context.registry,
            context.descriptors,
        )?;
        merge_bounds(&mut line_ink, shaped.ink_bounds);
        cursor_x += shaped.advance;
        runs.push(
            PositionedGlyphRun::new(line_index, group.style, shaped.glyphs)
                .with_font_binding(shaped.binding, shaped.resource)
                .with_glyph_key_leases(shaped.key_leases),
        );
    }
    Ok(LineShape {
        runs,
        advance: cursor_x,
        ink: line_ink,
    })
}

/// Hashes the family selector for revision-scoped negative font lookup keys.
fn hash_family(request: &ParagraphRequest) -> u64 {
    let mut hasher = DefaultHasher::new();
    request.font_family().hash(&mut hasher);
    hasher.finish()
}

/// Converts an accumulated paragraph ink box or empty paragraph into a rectangle.
fn bounds_rect(bounds: Option<(f32, f32, f32, f32)>, height: f32) -> Rect<Px> {
    bounds.map_or(
        Rect::from_xywh(0.0, 0.0, 0.0, height),
        |(left, top, right, bottom)| {
            Rect::from_xywh(left, top, (right - left).max(0.0), (bottom - top).max(0.0))
        },
    )
}

/// Converts a line ink accumulator into geometry at its true vertical origin.
fn line_ink_rect(bounds: Option<(f32, f32, f32, f32)>, top: f32, height: f32) -> Rect<Px> {
    bounds.map_or(
        Rect::from_xywh(0.0, top, 0.0, height),
        |(left, y0, right, y1)| {
            Rect::from_xywh(left, y0, (right - left).max(0.0), (y1 - y0).max(0.0))
        },
    )
}

/// Rejects invalid base style, span ranges, and wrap widths before invoking font parsing.
fn validate_request(request: &ParagraphRequest) -> Result<(), TextError> {
    let style = request.base_style();
    if !style.font_size().0.is_finite()
        || style.font_size().0 <= 0.0
        || !style.line_height_factor().is_finite()
        || style.line_height_factor() <= 0.0
    {
        return Err(TextError::InvalidFontSize);
    }
    if let Some(width) = request.max_width()
        && (!width.0.is_finite() || width.0 < 0.0)
    {
        return Err(TextError::InvalidMaxWidth);
    }
    let mut previous_end = 0usize;
    for span in request.spans() {
        let range = span.range();
        if range.start < previous_end
            || range.start > range.end
            || range.end > request.text().len()
            || !request.text().is_char_boundary(range.start)
            || !request.text().is_char_boundary(range.end)
        {
            return Err(TextError::InvalidTextRange {
                start: range.start,
                end: range.end,
                len: request.text().len(),
            });
        }
        if !span.style().font_size().0.is_finite()
            || span.style().font_size().0 <= 0.0
            || !span.style().line_height_factor().is_finite()
            || span.style().line_height_factor() <= 0.0
        {
            return Err(TextError::InvalidFontSize);
        }
        previous_end = range.end;
    }
    Ok(())
}

/// Creates visually ordered font and style groups for a single wrapped line.
fn visual_groups(
    request: &ParagraphRequest,
    text: &str,
    global_start: usize,
    bidi: &BidiInfo<'_>,
    controller: &kpui_text::TextMemoryController,
    family_hash: u64,
) -> Vec<VisualGroup> {
    let mut groups: Vec<VisualGroup> = Vec::new();
    for (start, cluster) in text.grapheme_indices(true) {
        let end = start + cluster.len();
        let style = style_at(request, global_start + start);
        let primary = cluster
            .chars()
            .find(|ch| *ch != '\u{200d}' && !matches!(*ch as u32, 0xfe00..=0xfe0f))
            .unwrap_or(' ');
        let choice = if controller.is_missing_font(
            primary as u32,
            family_hash,
            request.font_collection_revision(),
        ) {
            FontChoice {
                asset: FONTS[0],
                missing: true,
            }
        } else {
            choose_font(cluster, style)
        };
        if choice.missing {
            controller.record_missing_font(
                primary as u32,
                family_hash,
                request.font_collection_revision(),
            );
        }
        let level = bidi.levels.get(start).map_or(0, Level::number);
        if let Some(last) = groups.last_mut()
            && last.end == start
            && last.level == level
            && last.choice.asset.id == choice.asset.id
            && last.choice.missing == choice.missing
            && same_shaping_style(last.style, style)
        {
            last.end = end;
        } else {
            groups.push(VisualGroup {
                start,
                end,
                level,
                style,
                choice,
            });
        }
    }
    if groups.len() < 2 {
        return groups;
    }
    let levels: Vec<Level> = groups
        .iter()
        .map(|group| {
            Level::new(group.level).unwrap_or_else(|_| {
                if group.level % 2 == 0 {
                    Level::ltr()
                } else {
                    Level::rtl()
                }
            })
        })
        .collect();
    let visual_order = BidiInfo::reorder_visual(&levels);
    visual_order
        .into_iter()
        .filter_map(|index| groups.get(index).copied())
        .collect()
}

/// Returns the last covering style span or the request base style.
fn style_at(request: &ParagraphRequest, offset: usize) -> TextSpanStyle {
    request
        .spans()
        .iter()
        .find(|span| offset >= span.range().start && offset < span.range().end)
        .map_or_else(|| request.base_style(), |span| *span.style())
}

/// Compares all shaping fields while allowing color-only spans to form separate visual runs.
fn same_shaping_style(left: TextSpanStyle, right: TextSpanStyle) -> bool {
    left.font_size().0.to_bits() == right.font_size().0.to_bits()
        && left.line_height_factor().to_bits() == right.line_height_factor().to_bits()
        && left.weight() == right.weight()
        && left.is_italic() == right.is_italic()
        && left.variation_hash() == right.variation_hash()
        && left.color() == right.color()
}

/// Returns ordered UTF-8 offsets for every extended grapheme cluster.
fn grapheme_boundaries(text: &str) -> Vec<u32> {
    let mut boundaries: Vec<u32> = text
        .grapheme_indices(true)
        .map(|(offset, _)| offset as u32)
        .collect();
    if boundaries.is_empty() {
        boundaries.push(0);
    }
    if boundaries.last().copied() != Some(text.len() as u32) {
        boundaries.push(text.len() as u32);
    }
    boundaries
}

/// Resolves one UAX #9 level per grapheme cluster, including hard-break clusters.
fn paragraph_bidi_levels(text: &str, boundaries: &[u32]) -> Vec<u8> {
    let bidi = BidiInfo::new(text, None);
    boundaries
        .windows(2)
        .map(|pair| bidi.levels.get(pair[0] as usize).map_or(0, Level::number))
        .collect()
}

/// Unions a nonempty line or glyph rectangle into a simple finite bounds accumulator.
fn merge_bounds(accumulator: &mut Option<(f32, f32, f32, f32)>, bounds: Rect<Px>) {
    if bounds.size.width.0 <= 0.0 || bounds.size.height.0 <= 0.0 {
        return;
    }
    *accumulator = Some(match *accumulator {
        Some((left, top, right, bottom)) => (
            left.min(bounds.origin.x.0),
            top.min(bounds.origin.y.0),
            right.max(bounds.max_x()),
            bottom.max(bounds.max_y()),
        ),
        None => (
            bounds.origin.x.0,
            bounds.origin.y.0,
            bounds.max_x(),
            bounds.max_y(),
        ),
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Confirms UTF-8 boundaries include the full family emoji as one grapheme cluster.
    #[test]
    fn grapheme_table_keeps_zwj_family_intact() {
        let text = "A👨‍👩‍👧‍👦B";
        let boundaries = grapheme_boundaries(text);
        assert_eq!(boundaries.len(), 4);
        assert_eq!(boundaries[2] as usize - boundaries[1] as usize, "👨‍👩‍👧‍👦".len());
    }
}
