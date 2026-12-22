// @author kongweiguang

//! Builder for the nine checked pieces required to publish paragraph geometry.

use super::{LineMetrics, PositionedGlyphRun};
use crate::ParagraphMetrics;
use kpui_types::{Revision, ScaleFactor};
use std::sync::Arc;

pub(super) type ParagraphLayoutPartFields = (
    Arc<str>,
    ParagraphMetrics,
    Vec<LineMetrics>,
    Vec<PositionedGlyphRun>,
    Revision,
    Revision,
    ScaleFactor,
    Option<Vec<u32>>,
    Option<Vec<u8>>,
);

/// Private-field assembly object for external and built-in text backends.
#[derive(Clone, Debug)]
#[non_exhaustive]
pub struct ParagraphLayoutParts {
    text: Arc<str>,
    source_revision: Revision,
    shape_revision: Revision,
    scale_factor: ScaleFactor,
    metrics: ParagraphMetrics,
    lines: Vec<LineMetrics>,
    runs: Vec<PositionedGlyphRun>,
    grapheme_boundaries: Option<Vec<u32>>,
    bidi_levels: Option<Vec<u8>>,
}

impl ParagraphLayoutParts {
    /// Creates required paragraph text, metrics, lines, and positioned glyph runs.
    #[must_use]
    pub fn new(
        text: impl Into<Arc<str>>,
        metrics: ParagraphMetrics,
        lines: Vec<LineMetrics>,
        runs: Vec<PositionedGlyphRun>,
    ) -> Self {
        Self {
            text: text.into(),
            source_revision: Revision::INITIAL,
            shape_revision: Revision::INITIAL,
            scale_factor: ScaleFactor::STANDARD_1X,
            metrics,
            lines,
            runs,
            grapheme_boundaries: None,
            bidi_levels: None,
        }
    }
    /// Sets the caller's text revision independently from reusable geometry.
    #[must_use]
    pub const fn with_source_revision(mut self, revision: Revision) -> Self {
        self.source_revision = revision;
        self
    }
    /// Sets the shaping generation associated with the geometry.
    #[must_use]
    pub const fn with_shape_revision(mut self, revision: Revision) -> Self {
        self.shape_revision = revision;
        self
    }
    /// Sets the physical display scale captured by shaping.
    #[must_use]
    pub const fn with_scale_factor(mut self, scale_factor: ScaleFactor) -> Self {
        self.scale_factor = scale_factor;
        self
    }
    /// Supplies the ordered extended grapheme cluster boundary table.
    #[must_use]
    pub fn with_grapheme_boundaries(mut self, boundaries: impl Into<Vec<u32>>) -> Self {
        self.grapheme_boundaries = Some(boundaries.into());
        self
    }
    /// Supplies one UAX #9 embedding level per grapheme cluster.
    #[must_use]
    pub fn with_bidi_levels(mut self, levels: impl Into<Vec<u8>>) -> Self {
        self.bidi_levels = Some(levels.into());
        self
    }

    /// Moves all fields to the checked layout constructor.
    pub(super) fn into_fields(self) -> ParagraphLayoutPartFields {
        (
            self.text,
            self.metrics,
            self.lines,
            self.runs,
            self.source_revision,
            self.shape_revision,
            self.scale_factor,
            self.grapheme_boundaries,
            self.bidi_levels,
        )
    }
}
