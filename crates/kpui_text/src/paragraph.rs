// @author kongweiguang

//! Zero-lifetime shared text request `ParagraphRequest` (`Arc<str>`) and immutable `ParagraphLayout` with a public checked constructor as the single layout source of truth.

mod query;

use crate::{ParagraphMetrics, TextError};
use kpui_types::{Color, GlyphCacheId, Px, Rect, Revision, ScaleFactor};
use query::validate_layout_parts;
use std::sync::Arc;

/// Paragraph automatic line-wrapping policy.
#[non_exhaustive]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum WrapMode {
    /// Breaks only on explicit `\n` hard newlines without wrapping at the right edge (default).
    #[default]
    NoWrap,
    /// Prefers wrapping at whitespace and word boundaries, falling back to character breaks for overlong words.
    WordWrap,
    /// Wraps at any Unicode scalar character boundary.
    CharacterWrap,
}

/// Valid UTF-8 half-open byte range `start..end`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct TextRange {
    pub start: usize,
    pub end: usize,
}

impl TextRange {
    /// Constructs a UTF-8 byte range.
    #[inline]
    #[must_use]
    pub const fn new(start: usize, end: usize) -> Self {
        Self { start, end }
    }

    /// Returns whether the range is empty (collapsed caret).
    #[inline]
    #[must_use]
    pub const fn is_empty(self) -> bool {
        self.end <= self.start
    }
}

/// Visual caret affinity at a soft-wrap boundary.
#[non_exhaustive]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum CaretAffinity {
    /// Attaches to the end of the preceding line at the wrap point.
    Upstream,
    /// Attaches to the start of the following line at the wrap point (default).
    #[default]
    Downstream,
}

/// Caret position jointly identified by logical byte offset and visual line affinity.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct CaretPosition {
    pub byte_offset: usize,
    pub line_index: u32,
    pub affinity: CaretAffinity,
}

/// Text span typeface and line-spacing style (private fields with Seam Builder pattern).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TextSpanStyle {
    font_size: Px,
    line_height_factor: f32,
    color: Color,
    weight: u16,
    italic: bool,
}

impl Default for TextSpanStyle {
    fn default() -> Self {
        Self::new(Px(14.0))
    }
}

impl TextSpanStyle {
    /// Constructs a default regular span style at the given logical font size (line-height factor `1.4`, weight `400`).
    #[must_use]
    pub const fn new(font_size: Px) -> Self {
        Self {
            font_size,
            line_height_factor: 1.4,
            color: Color::WHITE,
            weight: 400,
            italic: false,
        }
    }

    /// Sets the line-height multiplier relative to font size.
    #[must_use]
    pub const fn with_line_height_factor(mut self, factor: f32) -> Self {
        self.line_height_factor = factor;
        self
    }

    /// Sets the premultiplied text color.
    #[must_use]
    pub const fn with_color(mut self, color: Color) -> Self {
        self.color = color;
        self
    }

    /// Sets the `OpenType` font weight (`100..=900`).
    #[must_use]
    pub const fn with_weight(mut self, weight: u16) -> Self {
        self.weight = weight;
        self
    }

    /// Sets whether italic style is enabled (triggers horizontal ink overhang expansion).
    #[must_use]
    pub const fn with_italic(mut self, italic: bool) -> Self {
        self.italic = italic;
        self
    }

    /// Returns the logical font size.
    #[must_use]
    pub const fn font_size(&self) -> Px {
        self.font_size
    }

    /// Returns the line-height factor.
    #[must_use]
    pub const fn line_height_factor(&self) -> f32 {
        self.line_height_factor
    }

    /// Returns the premultiplied text color.
    #[must_use]
    pub const fn color(&self) -> Color {
        self.color
    }

    /// Returns the font weight.
    #[must_use]
    pub const fn weight(&self) -> u16 {
        self.weight
    }

    /// Returns whether italic style is enabled.
    #[must_use]
    pub const fn is_italic(&self) -> bool {
        self.italic
    }
}

/// Zero-lifetime shared text request snapshot passed to `TextBackend::layout_paragraph` (zero-copy via `Arc<str>`).
#[derive(Clone, Debug, PartialEq)]
pub struct ParagraphRequest {
    text: Arc<str>,
    base_style: TextSpanStyle,
    font_family: Option<Arc<str>>,
    locale: Option<Arc<str>>,
    opentype_features: u64,
    max_width: Option<Px>,
    wrap_mode: WrapMode,
    scale_factor: ScaleFactor,
    revision: Revision,
}

impl ParagraphRequest {
    /// Constructs a layout request from shared text (accepts `&str`, `String`, or `Arc<str>`) and base span style.
    #[must_use]
    pub fn new(text: impl Into<Arc<str>>, base_style: TextSpanStyle) -> Self {
        Self {
            text: text.into(),
            base_style,
            font_family: None,
            locale: None,
            opentype_features: 0,
            max_width: None,
            wrap_mode: WrapMode::NoWrap,
            scale_factor: ScaleFactor::STANDARD_1X,
            revision: Revision::INITIAL,
        }
    }

    /// Convenience constructor using the default regular style at the given logical font size.
    #[must_use]
    pub fn with_default_style(text: impl Into<Arc<str>>, default_size: Px) -> Self {
        Self::new(text, TextSpanStyle::new(default_size))
    }

    /// Sets the preferred font family name.
    #[must_use]
    pub fn with_font_family(mut self, family: impl Into<Arc<str>>) -> Self {
        self.font_family = Some(family.into());
        self
    }

    /// Sets the `BCP-47` locale tag (used for CJK variant glyph selection and cache key differentiation).
    #[must_use]
    pub fn with_locale(mut self, locale: impl Into<Arc<str>>) -> Self {
        self.locale = Some(locale.into());
        self
    }

    /// Sets the `OpenType` feature bit digest.
    #[must_use]
    pub const fn with_opentype_features(mut self, features: u64) -> Self {
        self.opentype_features = features;
        self
    }

    /// Sets the maximum wrap width (`None` means no horizontal limit, though `\n` hard newlines still force breaks).
    #[must_use]
    pub const fn with_max_width(mut self, max_width: Option<Px>) -> Self {
        self.max_width = max_width;
        self
    }

    /// Sets the automatic line-wrapping mode.
    #[must_use]
    pub const fn with_wrap_mode(mut self, wrap_mode: WrapMode) -> Self {
        self.wrap_mode = wrap_mode;
        self
    }

    /// Sets the physical DPI scale factor.
    #[must_use]
    pub const fn with_scale_factor(mut self, scale_factor: ScaleFactor) -> Self {
        self.scale_factor = scale_factor;
        self
    }

    /// Attaches the source text revision number.
    #[must_use]
    pub const fn with_revision(mut self, revision: Revision) -> Self {
        self.revision = revision;
        self
    }

    /// Returns the paragraph UTF-8 source text slice.
    #[must_use]
    pub fn text(&self) -> &str {
        &self.text
    }

    /// Returns the shared `Arc<str>` text handle (`O(1)` refcount sharing with `ParagraphLayout` and cache keys).
    #[must_use]
    pub const fn shared_text(&self) -> &Arc<str> {
        &self.text
    }

    /// Returns the base span style.
    #[must_use]
    pub const fn base_style(&self) -> TextSpanStyle {
        self.base_style
    }

    /// Returns the effective font family name (defaults to `"system-ui"`).
    #[must_use]
    pub fn font_family(&self) -> &str {
        self.font_family.as_deref().unwrap_or("system-ui")
    }

    /// Returns the effective locale tag (defaults to `"und"`).
    #[must_use]
    pub fn locale(&self) -> &str {
        self.locale.as_deref().unwrap_or("und")
    }

    /// Returns the `OpenType` feature bit digest.
    #[must_use]
    pub const fn opentype_features(&self) -> u64 {
        self.opentype_features
    }

    /// Returns the maximum wrap width limit.
    #[must_use]
    pub const fn max_width(&self) -> Option<Px> {
        self.max_width
    }

    /// Returns the wrap mode.
    #[must_use]
    pub const fn wrap_mode(&self) -> WrapMode {
        self.wrap_mode
    }

    /// Returns the target physical scale factor.
    #[must_use]
    pub const fn scale_factor(&self) -> ScaleFactor {
        self.scale_factor
    }

    /// Returns the source text revision.
    #[must_use]
    pub const fn revision(&self) -> Revision {
        self.revision
    }
}

/// Exact geometry and byte-range metrics for a single visual layout line.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LineMetrics {
    pub line_index: u32,
    pub range: TextRange,
    pub top_y: Px,
    pub height: Px,
    pub baseline_y: Px,
    pub advance_width: Px,
    pub ink_bounds: Rect<Px>,
}

/// Positioned glyph record carrying its logical `GlyphCacheId`, source byte offset, advance, and overhang-inclusive ink rect.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PositionedGlyph {
    pub cache_id: GlyphCacheId,
    pub glyph_id: u32,
    pub byte_offset: usize,
    pub char_byte_len: u8,
    pub x: Px,
    pub baseline_y: Px,
    pub advance: Px,
    pub ink_rect: Rect<Px>,
}

/// Contiguous run of glyphs sharing typeface attributes within a single visual line.
#[derive(Clone, Debug, PartialEq)]
pub struct PositionedGlyphRun {
    line_index: u32,
    style: TextSpanStyle,
    glyphs: Vec<PositionedGlyph>,
}

impl PositionedGlyphRun {
    /// Constructs a single-line glyph run.
    #[must_use]
    pub const fn new(line_index: u32, style: TextSpanStyle, glyphs: Vec<PositionedGlyph>) -> Self {
        Self {
            line_index,
            style,
            glyphs,
        }
    }

    /// Owning visual line index.
    #[must_use]
    pub const fn line_index(&self) -> u32 {
        self.line_index
    }

    /// Typeface style of this run.
    #[must_use]
    pub const fn style(&self) -> TextSpanStyle {
        self.style
    }

    /// Slice of positioned glyphs.
    #[must_use]
    pub fn glyphs(&self) -> &[PositionedGlyph] {
        &self.glyphs
    }
}

/// Immutable complete paragraph layout result (private fields with public checked constructor `build_checked`, open to external `TextBackend` implementations).
#[derive(Clone, Debug, PartialEq)]
pub struct ParagraphLayout {
    text: Arc<str>,
    revision: Revision,
    metrics: ParagraphMetrics,
    lines: Vec<LineMetrics>,
    runs: Vec<PositionedGlyphRun>,
}

impl ParagraphLayout {
    /// Constructs an immutable `ParagraphLayout` after validating finite geometry, contiguous line indices, and UTF-8 scalar boundaries (fixes `P0-01` closed construction for external `TextBackend` impls).
    pub fn build_checked(
        text: impl Into<Arc<str>>,
        revision: Revision,
        metrics: ParagraphMetrics,
        lines: Vec<LineMetrics>,
        runs: Vec<PositionedGlyphRun>,
    ) -> Result<Self, TextError> {
        let text: Arc<str> = text.into();
        validate_layout_parts(&text, &metrics, &lines, &runs)?;
        Ok(Self {
            text,
            revision,
            metrics,
            lines,
            runs,
        })
    }

    /// Returns the laid-out immutable UTF-8 text slice.
    #[must_use]
    pub fn text(&self) -> &str {
        &self.text
    }

    /// Returns the shared `Arc<str>` text handle.
    #[must_use]
    pub const fn shared_text(&self) -> &Arc<str> {
        &self.text
    }

    /// Returns the source revision used when generating this layout.
    #[must_use]
    pub const fn revision(&self) -> Revision {
        self.revision
    }

    /// Returns the paragraph summary metrics (`advance_bounds` and `ink_bounds`).
    #[must_use]
    pub const fn metrics(&self) -> &ParagraphMetrics {
        &self.metrics
    }

    /// Returns the visual line metrics slice ordered vertically.
    #[must_use]
    pub fn lines(&self) -> &[LineMetrics] {
        &self.lines
    }

    /// Returns the glyph runs used to build scene `RetainedGlyph` entries.
    #[must_use]
    pub fn runs(&self) -> &[PositionedGlyphRun] {
        &self.runs
    }
}
