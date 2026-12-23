// @author kongweiguang

//! Immutable paragraph geometry, checked construction parts, and caret-facing value types.

mod layout;
mod parts;
mod query;
mod request;

pub use layout::ParagraphLayout;

pub use parts::ParagraphLayoutParts;
pub use request::{
    DetachedGlyphBinding, LineMetrics, ParagraphRequest, PositionedGlyph, PositionedGlyphRun,
    TextSpan, TextSpanStyle,
};

use crate::ParagraphMetrics;
use crate::cache::PayloadReservationToken;
use core::mem::size_of;
use kpui_types::{Px, ScaleFactor};
use std::sync::Arc;

/// Paragraph automatic line-wrapping policy.
#[non_exhaustive]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum WrapMode {
    /// Breaks only at explicit hard line separators.
    #[default]
    NoWrap,
    /// Prefers word opportunities and falls back to grapheme boundaries.
    Word,
    /// Compatibility spelling for the word-wrapping policy.
    WordWrap,
    /// Wraps at grapheme boundaries.
    CharacterWrap,
}

/// Valid UTF-8 half-open byte range `start..end`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct TextRange {
    pub start: usize,
    pub end: usize,
}

impl TextRange {
    /// Creates a UTF-8 byte range.
    #[must_use]
    pub const fn new(start: usize, end: usize) -> Self {
        Self { start, end }
    }
    /// Returns whether this range is empty.
    #[must_use]
    pub const fn is_empty(self) -> bool {
        self.end <= self.start
    }
}

/// Visual side selected at soft-wrap and `BiDi` boundaries.
#[non_exhaustive]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum CaretAffinity {
    /// Attaches to the preceding logical cluster's visual trailing edge.
    Upstream,
    /// Attaches to the following logical cluster's visual leading edge.
    #[default]
    Downstream,
}

/// Logical caret address with an optional visual line choice at a wrap boundary.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct CaretPosition {
    byte_offset: usize,
    line_index: u32,
    affinity: CaretAffinity,
}

impl CaretPosition {
    /// Creates a caret address with explicit line and affinity.
    #[must_use]
    pub const fn new(byte_offset: usize, line_index: u32, affinity: CaretAffinity) -> Self {
        Self {
            byte_offset,
            line_index,
            affinity,
        }
    }
    /// Creates a logical caret address without selecting a visual line.
    #[must_use]
    pub const fn at_offset(byte_offset: usize, affinity: CaretAffinity) -> Self {
        Self::new(byte_offset, 0, affinity)
    }
    /// Returns the UTF-8 byte offset.
    #[must_use]
    pub const fn byte_offset(self) -> usize {
        self.byte_offset
    }
    /// Returns the preferred visual line index.
    #[must_use]
    pub const fn line_index(self) -> u32 {
        self.line_index
    }
    /// Returns the visual affinity.
    #[must_use]
    pub const fn affinity(self) -> CaretAffinity {
        self.affinity
    }
}

/// Resolved horizontal caret location for one logical address.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct VisualCaret {
    position: CaretPosition,
    x: Px,
}

impl VisualCaret {
    /// Returns the corresponding logical byte offset, line, and affinity.
    #[must_use]
    pub const fn position(self) -> CaretPosition {
        self.position
    }
    /// Returns the paragraph-local horizontal coordinate.
    #[must_use]
    pub const fn x(self) -> Px {
        self.x
    }
}

/// Owned geometry data whose payload is deallocated before its accounting token refunds bytes.
#[derive(Debug, PartialEq)]
pub(crate) struct OwnedParagraphPayload {
    text: Arc<str>,
    scale_factor: ScaleFactor,
    metrics: ParagraphMetrics,
    lines: Box<[LineMetrics]>,
    runs: Box<[PositionedGlyphRun]>,
    grapheme_boundaries: Box<[u32]>,
    bidi_levels: Box<[u8]>,
}

impl OwnedParagraphPayload {
    /// Counts the fixed payload record and each owned slice's live capacity.
    pub(crate) fn capacity_bytes(&self) -> usize {
        size_of::<Self>()
            .saturating_add(self.text.len())
            .saturating_add(self.lines.len().saturating_mul(size_of::<LineMetrics>()))
            .saturating_add(
                self.runs
                    .iter()
                    .map(|run| run.glyph_capacity_bytes())
                    .sum::<usize>(),
            )
            .saturating_add(
                self.grapheme_boundaries
                    .len()
                    .saturating_mul(size_of::<u32>()),
            )
            .saturating_add(self.bidi_levels.len())
    }
}

/// Shared immutable paragraph shaping result and its cache or transient byte lease.
#[derive(Debug)]
pub struct ShapedParagraphGeometry {
    payload: Box<OwnedParagraphPayload>,
    payload_token: PayloadReservationToken,
}

impl ShapedParagraphGeometry {
    /// Returns the source text held by this geometry.
    #[must_use]
    pub fn text(&self) -> &str {
        &self.payload.text
    }
    /// Returns whether this geometry currently holds resident cache-funded capacity.
    pub(crate) fn is_resident(&self) -> bool {
        self.payload_token.is_resident()
    }

    /// Marks an evicted payload as externally pinned when another strong reference survives.
    pub(crate) fn mark_evicted(&self, externally_pinned: bool) {
        self.payload_token.mark_evicted(externally_pinned);
    }
    /// Returns the requested physical scale.
    #[must_use]
    pub const fn scale_factor(&self) -> ScaleFactor {
        self.payload.scale_factor
    }
    /// Returns measured paragraph bounds and baselines.
    #[must_use]
    pub const fn metrics(&self) -> &ParagraphMetrics {
        &self.payload.metrics
    }
    /// Returns visual line metrics.
    #[must_use]
    pub fn lines(&self) -> &[LineMetrics] {
        &self.payload.lines
    }
    /// Returns shaped glyph runs.
    #[must_use]
    pub fn runs(&self) -> &[PositionedGlyphRun] {
        &self.payload.runs
    }
    /// Returns grapheme boundary offsets including both text endpoints.
    #[must_use]
    pub fn grapheme_boundaries(&self) -> &[u32] {
        &self.payload.grapheme_boundaries
    }
    /// Returns one resolved `BiDi` embedding level per grapheme cluster.
    #[must_use]
    pub fn bidi_levels(&self) -> &[u8] {
        &self.payload.bidi_levels
    }
}

impl PartialEq for ShapedParagraphGeometry {
    /// Compares geometry content while ignoring cache accounting ownership.
    fn eq(&self, other: &Self) -> bool {
        self.payload == other.payload
    }
}
