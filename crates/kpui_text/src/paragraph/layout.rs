// @author kongweiguang

//! Checked immutable layout construction and payload-backed geometry accessors.

use super::{
    LineMetrics, OwnedParagraphPayload, ParagraphLayoutParts, ParagraphRequest, PositionedGlyph,
    PositionedGlyphRun, ShapedParagraphGeometry,
};
use crate::cache::PayloadReservationToken;
use crate::{ParagraphMetrics, TextError};
use kpui_types::{Color, Revision, ScaleFactor};
use std::sync::Arc;
/// Lightweight revisioned view over shared paragraph geometry.
#[derive(Clone, Debug)]
pub struct ParagraphLayout {
    geometry: Arc<ShapedParagraphGeometry>,
    source_revision: Revision,
    shape_revision: Revision,
    run_colors: Arc<[Color]>,
}

impl PartialEq for ParagraphLayout {
    /// Compares layout data and revisions rather than allocation identity.
    fn eq(&self, other: &Self) -> bool {
        self.source_revision == other.source_revision
            && self.shape_revision == other.shape_revision
            && self.geometry == other.geometry
            && self.run_colors == other.run_colors
    }
}

impl ParagraphLayout {
    /// Validates every component before publishing an immutable layout snapshot.
    pub fn build_checked(parts: ParagraphLayoutParts) -> Result<Self, TextError> {
        Self::build_checked_with_token(parts, PayloadReservationToken::untracked())
    }

    /// Validates parts and attaches a reservation acquired before geometry allocation.
    pub(crate) fn build_checked_with_token(
        parts: ParagraphLayoutParts,
        payload_token: PayloadReservationToken,
    ) -> Result<Self, TextError> {
        let (
            text,
            metrics,
            lines,
            runs,
            source_revision,
            shape_revision,
            scale_factor,
            grapheme_boundaries,
            bidi_levels,
        ) = parts.into_fields();
        let boundaries = grapheme_boundaries.unwrap_or_else(|| scalar_boundaries(&text));
        let cluster_count = boundaries.len().saturating_sub(1);
        let levels = bidi_levels.unwrap_or_else(|| vec![0; cluster_count]);
        validate_layout_parts(
            &text,
            &metrics,
            &lines,
            &runs,
            scale_factor,
            &boundaries,
            &levels,
        )?;
        let payload = OwnedParagraphPayload {
            text,
            scale_factor,
            metrics,
            lines: lines.into_boxed_slice(),
            runs: runs.into_iter().collect::<Vec<_>>().into_boxed_slice(),
            grapheme_boundaries: boundaries.into_boxed_slice(),
            bidi_levels: levels.into_boxed_slice(),
        };
        payload_token.shrink_to(payload.capacity_bytes())?;
        let layout = Self::from_payload(payload, source_revision, shape_revision, payload_token);
        layout.geometry.payload_token.handoff()?;
        Ok(layout)
    }

    /// Creates a revision wrapper around already validated geometry and its accounting token.
    pub(crate) fn from_payload(
        payload: OwnedParagraphPayload,
        source_revision: Revision,
        shape_revision: Revision,
        payload_token: PayloadReservationToken,
    ) -> Self {
        let run_colors: Arc<[Color]> = payload
            .runs
            .iter()
            .map(|run| run.style().color())
            .collect::<Vec<_>>()
            .into();
        Self {
            geometry: Arc::new(ShapedParagraphGeometry {
                payload: Box::new(payload),
                payload_token,
            }),
            source_revision,
            shape_revision,
            run_colors,
        }
    }

    /// Creates a wrapper around shared geometry with caller-specific revision metadata.
    pub(crate) fn from_geometry(
        geometry: Arc<ShapedParagraphGeometry>,
        source_revision: Revision,
        shape_revision: Revision,
    ) -> Self {
        let run_colors: Arc<[Color]> = geometry
            .runs()
            .iter()
            .map(|run| run.style().color())
            .collect::<Vec<_>>()
            .into();
        Self {
            geometry,
            source_revision,
            shape_revision,
            run_colors,
        }
    }

    /// Estimates an allocation ceiling from scalar count before any shaping buffers are created.
    pub(crate) fn estimated_payload_capacity(text: &str) -> usize {
        let scalars = text.chars().count();
        let line_slots = scalars.saturating_add(1);
        size_of::<OwnedParagraphPayload>()
            .saturating_add(text.len())
            .saturating_add(line_slots.saturating_mul(size_of::<LineMetrics>()))
            .saturating_add(line_slots.saturating_mul(size_of::<PositionedGlyphRun>()))
            .saturating_add(text.len().saturating_mul(size_of::<PositionedGlyph>()))
            .saturating_add(line_slots.saturating_mul(size_of::<u32>()))
            .saturating_add(scalars)
    }

    /// Binds current request colors to cached shaping geometry without changing its shape key.
    pub(crate) fn with_request_colors(&self, request: &ParagraphRequest) -> Self {
        let colors: Vec<Color> = self
            .runs()
            .iter()
            .map(|run| {
                let offset = run.glyphs().first().map_or_else(
                    || {
                        self.lines()
                            .get(run.line_index() as usize)
                            .map_or(0, |line| line.range.start)
                    },
                    |glyph| glyph.byte_offset,
                );
                request
                    .spans()
                    .iter()
                    .find(|span| offset >= span.range().start && offset < span.range().end)
                    .map_or_else(|| request.base_style().color(), |span| span.style().color())
            })
            .collect();
        Self {
            geometry: Arc::clone(&self.geometry),
            source_revision: request.revision(),
            shape_revision: self.shape_revision,
            run_colors: colors.into(),
        }
    }

    /// Reuses one layout's current run colors while rebinding a winning cached geometry.
    pub(crate) fn with_run_colors_from(&self, other: &Self) -> Self {
        Self {
            geometry: Arc::clone(&self.geometry),
            source_revision: other.source_revision,
            shape_revision: self.shape_revision,
            run_colors: Arc::clone(&other.run_colors),
        }
    }

    /// Returns the paint color bound to a visual run for this source revision.
    #[must_use]
    pub fn run_color(&self, run_index: usize) -> Option<Color> {
        self.run_colors.get(run_index).copied()
    }

    /// Returns the shared immutable geometry allocation for cache identity and weak-lifetime probes.
    #[must_use]
    pub const fn shared_geometry(&self) -> &Arc<ShapedParagraphGeometry> {
        &self.geometry
    }
    /// Returns the laid-out UTF-8 text.
    #[must_use]
    pub fn text(&self) -> &str {
        self.geometry.text()
    }
    /// Returns the current source revision metadata.
    #[must_use]
    pub const fn source_revision(&self) -> Revision {
        self.source_revision
    }
    /// Returns the shaping revision metadata.
    #[must_use]
    pub const fn shape_revision(&self) -> Revision {
        self.shape_revision
    }
    /// Returns the scale factor captured during shaping.
    #[must_use]
    pub fn scale_factor(&self) -> ScaleFactor {
        self.geometry.scale_factor()
    }
    /// Returns paragraph advance and ink metrics.
    #[must_use]
    pub fn metrics(&self) -> &ParagraphMetrics {
        self.geometry.metrics()
    }
    /// Returns visual line metrics.
    #[must_use]
    pub fn lines(&self) -> &[LineMetrics] {
        self.geometry.lines()
    }
    /// Returns visual glyph runs.
    #[must_use]
    pub fn runs(&self) -> &[PositionedGlyphRun] {
        self.geometry.runs()
    }
    /// Returns ordered grapheme boundaries including text endpoints.
    #[must_use]
    pub fn grapheme_boundaries(&self) -> &[u32] {
        self.geometry.grapheme_boundaries()
    }
    /// Returns the `BiDi` embedding level for each grapheme cluster.
    #[must_use]
    pub fn bidi_levels(&self) -> &[u8] {
        self.geometry.bidi_levels()
    }
}

/// Derives scalar boundaries for callers that do not provide UAX #29 cluster data.
fn scalar_boundaries(text: &str) -> Vec<u32> {
    let mut boundaries = Vec::with_capacity(text.chars().count().saturating_add(1));
    boundaries.push(0);
    for (offset, ch) in text.char_indices() {
        if offset != 0 {
            boundaries.push(offset as u32);
        }
        let end = offset.saturating_add(ch.len_utf8());
        if end < text.len() {
            boundaries.push(end as u32);
        }
    }
    if text.is_empty() {
        return boundaries;
    }
    boundaries.push(text.len() as u32);
    boundaries.dedup();
    boundaries
}

/// Checks metrics, source coverage, glyph positions, grapheme boundaries, and `BiDi` cardinality.
fn validate_layout_parts(
    text: &str,
    metrics: &ParagraphMetrics,
    lines: &[LineMetrics],
    runs: &[PositionedGlyphRun],
    scale_factor: ScaleFactor,
    boundaries: &[u32],
    levels: &[u8],
) -> Result<(), TextError> {
    let advance = metrics.advance_bounds();
    if lines.is_empty()
        || metrics.line_count() as usize != lines.len()
        || !advance.width.0.is_finite()
        || !advance.height.0.is_finite()
        || advance.width.0 < 0.0
        || advance.height.0 < 0.0
        || !metrics.ink_bounds().is_valid_finite()
        || !metrics.first_baseline().0.is_finite()
        || !metrics.last_baseline().0.is_finite()
        || !scale_factor.get().is_finite()
    {
        return Err(TextError::InvalidLayoutMetrics);
    }
    for (index, line) in lines.iter().enumerate() {
        validate_line(index, line, lines.len(), text)?;
    }
    validate_line_coverage(text, lines)?;
    for run in runs {
        validate_run(run, lines.len(), text)?;
    }
    validate_graphemes(text, boundaries)?;
    if levels.len() != boundaries.len().saturating_sub(1) || levels.iter().any(|level| *level > 125)
    {
        return Err(TextError::InvalidLayoutMetrics);
    }
    Ok(())
}

/// Ensures ordered lines cover all text except explicit hard-break separators.
fn validate_line_coverage(text: &str, lines: &[LineMetrics]) -> Result<(), TextError> {
    if lines.first().is_none_or(|line| line.range.start != 0)
        || lines.last().is_none_or(|line| line.range.end != text.len())
    {
        return Err(TextError::InvalidLayoutMetrics);
    }
    for pair in lines.windows(2) {
        let previous = pair[0].range;
        let next = pair[1].range;
        if next.start < previous.end || !is_empty_or_hard_break(&text[previous.end..next.start]) {
            return Err(TextError::InvalidLayoutMetrics);
        }
    }
    Ok(())
}

/// Accepts only Unicode hard-break tokens in gaps between line ranges.
fn is_empty_or_hard_break(gap: &str) -> bool {
    gap.is_empty() || matches!(gap, "\n" | "\r\n" | "\u{2028}" | "\u{2029}")
}

/// Checks line indices, byte boundaries, and finite nonnegative geometry.
fn validate_line(
    index: usize,
    line: &LineMetrics,
    line_count: usize,
    text: &str,
) -> Result<(), TextError> {
    if line.line_index as usize != index {
        return Err(TextError::InvalidLineIndex {
            line_index: line.line_index,
            line_count,
        });
    }
    if line.range.start > line.range.end
        || line.range.end > text.len()
        || !text.is_char_boundary(line.range.start)
        || !text.is_char_boundary(line.range.end)
    {
        return Err(TextError::InvalidTextRange {
            start: line.range.start,
            end: line.range.end,
            len: text.len(),
        });
    }
    if !line.top_y.0.is_finite()
        || !line.height.0.is_finite()
        || line.height.0 < 0.0
        || !line.baseline_y.0.is_finite()
        || !line.advance_width.0.is_finite()
        || line.advance_width.0 < 0.0
        || !line.ink_bounds.is_valid_finite()
    {
        return Err(TextError::InvalidLayoutMetrics);
    }
    Ok(())
}

/// Checks each run's line, style, glyph ranges, and finite positions.
fn validate_run(run: &PositionedGlyphRun, line_count: usize, text: &str) -> Result<(), TextError> {
    if run.line_index() as usize >= line_count {
        return Err(TextError::InvalidLineIndex {
            line_index: run.line_index(),
            line_count,
        });
    }
    let style = run.style();
    if !style.font_size().0.is_finite()
        || style.font_size().0 <= 0.0
        || !style.line_height_factor().is_finite()
        || style.line_height_factor() <= 0.0
    {
        return Err(TextError::InvalidFontSize);
    }
    if run.font_binding().is_some() != run.font_resource_lease().is_some() {
        return Err(TextError::InvalidLayoutMetrics);
    }
    if let Some(binding) = run.font_binding() {
        let resource = run
            .font_resource_lease()
            .ok_or(TextError::InvalidLayoutMetrics)?;
        if !binding.matches(resource) || binding.raster_size_q6() == 0 {
            return Err(TextError::InvalidLayoutMetrics);
        }
        if run.glyph_key_leases_len() != run.glyphs().len() {
            return Err(TextError::InvalidLayoutMetrics);
        }
        for (index, glyph) in run.glyphs().iter().enumerate() {
            let key_lease = run
                .glyph_key_lease(index)
                .ok_or(TextError::InvalidLayoutMetrics)?;
            if key_lease.glyph_id() != glyph.cache_id {
                return Err(TextError::InvalidLayoutMetrics);
            }
        }
    }
    for glyph in run.glyphs() {
        let end = glyph
            .byte_offset
            .checked_add(usize::from(glyph.char_byte_len))
            .ok_or(TextError::InvalidLayoutMetrics)?;
        if end > text.len()
            || !text.is_char_boundary(glyph.byte_offset)
            || !text.is_char_boundary(end)
        {
            return Err(TextError::InvalidTextRange {
                start: glyph.byte_offset,
                end,
                len: text.len(),
            });
        }
        if !glyph.x.0.is_finite()
            || !glyph.baseline_y.0.is_finite()
            || !glyph.advance.0.is_finite()
            || glyph.advance.0 < 0.0
            || !glyph.ink_rect.is_valid_finite()
        {
            return Err(TextError::InvalidLayoutMetrics);
        }
    }
    Ok(())
}

/// Checks the boundary table's endpoints, monotonicity, range, and UTF-8 alignment.
fn validate_graphemes(text: &str, boundaries: &[u32]) -> Result<(), TextError> {
    if text.len() > u32::MAX as usize
        || boundaries.first().copied() != Some(0)
        || boundaries.last().copied() != Some(text.len() as u32)
    {
        return Err(TextError::InvalidLayoutMetrics);
    }
    if boundaries.windows(2).any(|pair| pair[0] >= pair[1])
        || boundaries
            .iter()
            .any(|offset| !text.is_char_boundary(*offset as usize))
    {
        return Err(TextError::InvalidLayoutMetrics);
    }
    if text.is_empty() && boundaries != [0] {
        return Err(TextError::InvalidLayoutMetrics);
    }
    Ok(())
}
