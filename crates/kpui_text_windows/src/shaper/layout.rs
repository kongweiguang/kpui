// @author kongweiguang

//! DirectWrite paragraph wrapping and checked layout assembly.

use super::{analysis, fallback, grapheme, runs, wrapping};
use crate::TextError;
use crate::cache_bridge::{BackendInner, FontSnapshot};
use crate::com::analysis_sink::{AnalysisData, AnalysisSource};
use crate::utf16::Utf16Text;
use grapheme::{grapheme_bidi_levels, grapheme_boundaries};
use kpui_text::{
    ParagraphLayoutParts, ParagraphMetrics, ParagraphRequest, ReservationBackedBuilder, TextRange,
};
use kpui_types::{Px, Rect, Revision, Size};
use std::sync::Arc;
use wrapping::{WrapInput, split_hard_lines, wrap_hard_line};

/// Shapes text with DirectWrite and publishes only checked, fully owned paragraph geometry.
pub(crate) fn shape_paragraph(
    inner: &BackendInner,
    snapshot: &FontSnapshot,
    request: &ParagraphRequest,
    font_revision: Revision,
    reservation: &ReservationBackedBuilder,
) -> Result<ParagraphLayoutParts, TextError> {
    let estimate = request
        .text()
        .len()
        .checked_mul(160)
        .and_then(|bytes| bytes.checked_add(4096))
        .ok_or(TextError::BudgetExhausted)?;
    let _intermediate_reservation = reservation.reserve_allocation(estimate)?;
    if request.text().len() > u32::MAX as usize {
        return Err(TextError::BudgetExhausted);
    }
    let mapped =
        Utf16Text::new_reserved(request.text(), reservation).ok_or(TextError::BudgetExhausted)?;
    let (source, analysis) = analysis::analyze(inner, request, &mapped, reservation)?;
    let context = NativeShapeContext {
        inner,
        snapshot,
        request,
        source: &source,
        analysis: &analysis,
        mapped: &mapped,
        font_revision,
        reservation,
    };
    let hard_lines = split_hard_lines(request.text())?;
    let mut shaped = NativeParagraphGeometry {
        lines: Vec::with_capacity(hard_lines.len()),
        runs: Vec::new(),
        line_top: 0.0,
        max_advance: 0.0,
        paragraph_ink: None,
    };
    for hard_line in hard_lines {
        let ranges = wrap_hard_line(
            WrapInput {
                text: request.text(),
                start: hard_line.start_byte,
                end: hard_line.end_byte,
                max_width: request.max_width().map(|width| width.0),
                mode: request.wrap_mode(),
                mapped: &mapped,
                breakpoints: &analysis.breaks,
            },
            |start, end| {
                context
                    .shape_range(TextRange::new(start, end), 0, 0.0)
                    .map(|line| line.metrics.advance_width.0)
            },
        )?;
        for (start, end) in ranges {
            let line_index =
                u32::try_from(shaped.lines.len()).map_err(|_| TextError::BudgetExhausted)?;
            let line =
                context.shape_range(TextRange::new(start, end), line_index, shaped.line_top)?;
            shaped.line_top += line.metrics.height.0;
            shaped.max_advance = shaped.max_advance.max(line.metrics.advance_width.0);
            shaped.paragraph_ink = union_optional(shaped.paragraph_ink, line.metrics.ink_bounds);
            shaped.lines.push(line.metrics);
            shaped.runs.extend(line.runs);
        }
    }
    finish_layout_parts(request, font_revision, &mapped, &analysis, shaped)
}

struct NativeShapeContext<'a> {
    inner: &'a BackendInner,
    snapshot: &'a FontSnapshot,
    request: &'a ParagraphRequest,
    source: &'a AnalysisSource,
    analysis: &'a AnalysisData,
    mapped: &'a Utf16Text,
    font_revision: Revision,
    reservation: &'a ReservationBackedBuilder,
}

impl NativeShapeContext<'_> {
    /// Shapes one checked UTF-8 range through fallback mapping and DirectWrite.
    fn shape_range(
        &self,
        range: TextRange,
        line_index: u32,
        top: f32,
    ) -> Result<runs::ShapedLine, TextError> {
        let start_unit = self
            .mapped
            .byte_to_unit(range.start)
            .ok_or(TextError::InvalidLayoutMetrics)? as usize;
        let end_unit = self
            .mapped
            .byte_to_unit(range.end)
            .ok_or(TextError::InvalidLayoutMetrics)? as usize;
        let segments = fallback::map_line(fallback::FallbackLine {
            inner: self.inner,
            snapshot: self.snapshot,
            request: self.request,
            source: self.source,
            analysis: self.analysis,
            mapped: self.mapped,
            start_unit,
            end_unit,
            font_revision: self.font_revision,
        })?;
        runs::shape_line(
            self.inner,
            runs::LineShapeInput {
                request: self.request,
                analysis: self.analysis,
                mapped: self.mapped,
                segments: &segments,
                line_index,
                range,
                top,
                font_revision: self.font_revision,
                reservation: self.reservation,
            },
        )
    }
}

struct NativeParagraphGeometry {
    lines: Vec<kpui_text::LineMetrics>,
    runs: Vec<kpui_text::PositionedGlyphRun>,
    line_top: f32,
    max_advance: f32,
    paragraph_ink: Option<Rect<Px>>,
}

/// Builds checked paragraph metrics and public layout parts from shaped visual lines.
fn finish_layout_parts(
    request: &ParagraphRequest,
    font_revision: Revision,
    mapped: &Utf16Text,
    analysis: &AnalysisData,
    shaped: NativeParagraphGeometry,
) -> Result<ParagraphLayoutParts, TextError> {
    let line_count = u32::try_from(shaped.lines.len()).map_err(|_| TextError::BudgetExhausted)?;
    let first_baseline = shaped.lines.first().map_or(0.0, |line| line.baseline_y.0);
    let last_baseline = shaped
        .lines
        .last()
        .map_or(first_baseline, |line| line.baseline_y.0);
    let ink_bounds = shaped
        .paragraph_ink
        .unwrap_or_else(|| Rect::from_xywh(0.0, 0.0, 0.0, 0.0));
    let metrics = ParagraphMetrics::new_checked(
        Size::new(Px(shaped.max_advance), Px(shaped.line_top)),
        ink_bounds,
        Px(first_baseline),
        Px(last_baseline),
        line_count,
        false,
    )?;
    let boundaries = grapheme_boundaries(request.text());
    let levels = grapheme_bidi_levels(&boundaries, analysis, mapped);
    Ok(ParagraphLayoutParts::new(
        Arc::clone(request.shared_text()),
        metrics,
        shaped.lines,
        shaped.runs,
    )
    .with_source_revision(request.revision())
    .with_shape_revision(font_revision)
    .with_scale_factor(request.scale_factor())
    .with_grapheme_boundaries(boundaries)
    .with_bidi_levels(levels))
}

/// Expands a rectangle union without changing the original allocation or coordinate space.
fn union_optional(current: Option<Rect<Px>>, next: Rect<Px>) -> Option<Rect<Px>> {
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
