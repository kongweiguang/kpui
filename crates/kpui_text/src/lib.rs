// @author kongweiguang

#![deny(unsafe_code)]

//! Immutable text layout contracts, checked construction, and cache accounting.

pub mod cache;
mod conformance;
mod font;
pub mod keys;
pub mod paragraph;
mod raster_types;
pub mod session;
pub mod shaper;
mod variation;

pub use raster_types::{GlyphBitmap, GlyphPixelFormat, GlyphRasterRequest};

use core::fmt;
use kpui_types::{Px, Rect, Size};
use std::sync::Arc;

pub use cache::{
    AllocationReservation, FontLookupResult, IntoFontRevision, MAX_LIVE_TEXT_ENTRIES,
    MAX_NEGATIVE_FONT_ENTRIES, MAX_SINGLE_PARAGRAPH_BYTES, MissingFontGuard,
    ReservationBackedBuilder, TEXT_CACHE_BUDGET_BYTES, TRANSIENT_TEXT_BUDGET_BYTES,
    TextLayoutCache, TextMemoryController, TextMemorySnapshot,
};
pub use conformance::run_text_backend_conformance;
pub use font::{FontResourceId, FontResourceLease, RunFontBinding};
pub use keys::{
    GlyphKeyLease, GlyphKeyRegistry, GlyphRasterKey, NamespacedGlyphId, ParagraphKey,
    ParagraphShapeKey, RasterMode, RasterTransformClass, RegistryId, ShapeKey, quantize_px_q6,
    resolve_grayscale_fallback,
};
pub use paragraph::{
    CaretAffinity, CaretPosition, LineMetrics, ParagraphLayout, ParagraphLayoutParts,
    ParagraphRequest, PositionedGlyph, PositionedGlyphRun, ShapedParagraphGeometry, TextRange,
    TextSpan, TextSpanStyle, VisualCaret, WrapMode,
};
pub use shaper::{DeterministicMetricsModel, layout_with_metrics_model, rasterize_synthetic_glyph};
pub use variation::{
    VariationAxisCoordinate, VariationInstanceId, VariationInstanceRegistry,
    global_variation_registry,
};

/// Explicit dual-track text profile: production desktop uses zero-dictionary native OS shaping, while headless CI uses a pinned portable backend.
#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TextProfile {
    /// OS native text layout service (e.g., Windows `DirectWrite`).
    Native,
    /// Cross-platform bit-exact fixed-metrics text layout service (for `TestHost` and headless regression tests).
    PinnedPortable,
}

/// Errors from layout, caret addressing, rasterization, and UTF-16 encoding boundaries (maps to diagnostic `KUI022`).
#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TextError {
    /// Font size or line height is non-finite or `<= 0.0`.
    InvalidFontSize,
    /// Maximum wrap width is non-finite or `< 0.0`.
    InvalidMaxWidth,
    /// UTF-8 byte range is inverted, out of bounds, or not aligned to scalar char boundaries.
    InvalidTextRange {
        start: usize,
        end: usize,
        len: usize,
    },
    /// OS IME supplied an inverted UTF-16 range or one exceeding the text's total UTF-16 code units.
    InvalidUtf16Range {
        start_utf16: usize,
        end_utf16: usize,
        total_utf16: usize,
    },
    /// OS IME supplied a UTF-16 offset splitting a surrogate pair.
    SurrogateMidpointUtf16(usize),
    /// Glyph rasterization request has invalid font size or dimensions.
    InvalidRasterRequest,
    /// Glyph raster coverage bytes do not match the selected pixel format and dimensions.
    InvalidRasterBuffer,
    /// The font collection changed during shaping and a bounded retry was exhausted.
    StaleFontRevision,
    /// `ParagraphLayout::build_checked` received non-finite/negative metrics or geometry, or a mismatched line count.
    InvalidLayoutMetrics,
    /// Visual line index is non-contiguous or a glyph run references an out-of-bounds `line_index`.
    InvalidLineIndex { line_index: u32, line_count: usize },
    /// Underlying text layout service is temporarily unavailable.
    BackendUnavailable,
    /// A bounded text allocation would exceed its cache or transient ledger.
    BudgetExhausted,
    /// A variable-font axis coordinate was non-finite, out of normalized range, or duplicated.
    InvalidVariation,
    /// Embedded font bytes do not match their pinned manifest digest.
    FontManifestHashMismatch,
    /// A delayed composition message belongs to a previous input method session.
    StaleImeSession { current: u64, received: u64 },
    /// A composition update was based on a document revision that is no longer current.
    StaleDocumentRevision { current: u64, received: u64 },
    /// A new composition was requested while another composition is still active.
    CompositionAlreadyActive,
    /// A composition-only operation was requested when no composition is active.
    CompositionNotActive,
}

impl fmt::Display for TextError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidFontSize => write!(f, "font size must be finite and > 0.0"),
            Self::InvalidMaxWidth => write!(f, "max paragraph width must be finite and >= 0.0"),
            Self::InvalidTextRange { start, end, len } => {
                write!(f, "invalid UTF-8 range {start}..{end} for text len {len}")
            }
            Self::InvalidUtf16Range {
                start_utf16,
                end_utf16,
                total_utf16,
            } => write!(
                f,
                "invalid UTF-16 range {start_utf16}..{end_utf16} (total {total_utf16})"
            ),
            Self::SurrogateMidpointUtf16(off) => {
                write!(f, "UTF-16 offset {off} splits a surrogate pair")
            }
            Self::InvalidRasterRequest => write!(f, "glyph raster request dimensions are invalid"),
            Self::InvalidRasterBuffer => {
                write!(
                    f,
                    "glyph raster coverage length does not match its pixel format"
                )
            }
            Self::StaleFontRevision => {
                write!(f, "font collection changed during paragraph shaping")
            }
            Self::InvalidLayoutMetrics => {
                write!(f, "paragraph layout metrics or glyph bounds are invalid")
            }
            Self::InvalidLineIndex {
                line_index,
                line_count,
            } => write!(
                f,
                "invalid line_index {line_index} for paragraph with {line_count} lines"
            ),
            Self::BackendUnavailable => write!(f, "text backend is unavailable"),
            Self::BudgetExhausted => write!(f, "text payload memory budget is exhausted"),
            Self::InvalidVariation => write!(f, "variable-font axis coordinates are invalid"),
            Self::FontManifestHashMismatch => {
                write!(f, "embedded font bytes do not match the pinned manifest")
            }
            Self::StaleImeSession { current, received } => write!(
                f,
                "stale IME session {received}; current session is {current}"
            ),
            Self::StaleDocumentRevision { current, received } => write!(
                f,
                "stale document revision {received}; current revision is {current}"
            ),
            Self::CompositionAlreadyActive => write!(f, "an IME composition is already active"),
            Self::CompositionNotActive => write!(f, "no IME composition is active"),
        }
    }
}

impl core::error::Error for TextError {}

/// Immutable paragraph summary metrics shared by measurement, painting, caret hit-testing, IME candidate positioning, and `KUI004` clipping diagnostics.
#[derive(Clone, Debug, PartialEq)]
pub struct ParagraphMetrics {
    advance_bounds: Size<Px>,
    ink_bounds: Rect<Px>,
    first_baseline: Px,
    last_baseline: Px,
    line_count: u32,
    truncated: bool,
}

impl ParagraphMetrics {
    /// Constructs a unified paragraph metrics snapshot, requiring both `advance_bounds` (for layout) and `ink_bounds` (for damage tracking and anti-clipping).
    #[must_use]
    pub const fn new(
        advance_bounds: Size<Px>,
        ink_bounds: Rect<Px>,
        first_baseline: Px,
        last_baseline: Px,
        line_count: u32,
    ) -> Self {
        Self {
            advance_bounds,
            ink_bounds,
            first_baseline,
            last_baseline,
            line_count,
            truncated: false,
        }
    }

    /// Constructs and validates a paragraph metrics snapshot before layout publication.
    pub fn new_checked(
        advance_bounds: Size<Px>,
        ink_bounds: Rect<Px>,
        first_baseline: Px,
        last_baseline: Px,
        line_count: u32,
        truncated: bool,
    ) -> Result<Self, TextError> {
        if !advance_bounds.width.0.is_finite()
            || !advance_bounds.height.0.is_finite()
            || advance_bounds.width.0 < 0.0
            || advance_bounds.height.0 < 0.0
            || !ink_bounds.is_valid_finite()
            || !first_baseline.0.is_finite()
            || !last_baseline.0.is_finite()
            || line_count == 0
        {
            return Err(TextError::InvalidLayoutMetrics);
        }
        Ok(Self {
            advance_bounds,
            ink_bounds,
            first_baseline,
            last_baseline,
            line_count,
            truncated,
        })
    }

    /// Marks whether the paragraph was truncated/ellipsized due to line or width limits.
    #[must_use]
    pub const fn with_truncated(mut self, truncated: bool) -> Self {
        self.truncated = truncated;
        self
    }

    /// Returns the advance bounding size used for layout positioning.
    #[must_use]
    pub const fn advance_bounds(&self) -> Size<Px> {
        self.advance_bounds
    }

    /// Returns the true ink bounding box including italic overhang and anti-aliasing fringes (sole source of truth for dirty-rect tracking).
    #[must_use]
    pub const fn ink_bounds(&self) -> Rect<Px> {
        self.ink_bounds
    }

    /// Returns the first line's baseline Y offset.
    #[must_use]
    pub const fn first_baseline(&self) -> Px {
        self.first_baseline
    }

    /// Returns the last line's baseline Y offset.
    #[must_use]
    pub const fn last_baseline(&self) -> Px {
        self.last_baseline
    }

    /// Returns the total visual line count (always `>= 1`).
    #[must_use]
    pub const fn line_count(&self) -> u32 {
        self.line_count
    }

    /// Returns whether the paragraph was truncated.
    #[must_use]
    pub const fn is_truncated(&self) -> bool {
        self.truncated
    }
}

/// One of the eight open extension points: thread-safe layout and glyph rasterization strategy contract (decouples layout/scene engines from platform font services).
pub trait TextBackend: fmt::Debug + Send + Sync + 'static {
    /// Returns the deterministic or native profile of this backend.
    fn profile(&self) -> TextProfile;

    /// Declares whether `layout_paragraph` may be called concurrently on background worker threads (thread-affine native backends may override to `false`).
    fn supports_background_shaping(&self) -> bool {
        true
    }

    /// Produces the single immutable `Arc<ParagraphLayout>` source of truth shared by measurement, painting, hit-testing, and IME candidate positioning.
    fn layout_paragraph(
        &self,
        request: &ParagraphRequest,
    ) -> Result<Arc<ParagraphLayout>, TextError>;

    /// Rasterizes a single glyph bitmap at the requested physical scale factor and subpixel phase.
    fn rasterize(&self, request: &GlyphRasterRequest) -> Result<GlyphBitmap, TextError>;
}

/// Safely clamps a UTF-16 code unit offset from an OS IME to a valid UTF-8 scalar char boundary.
///
/// Constraint: external IMEs may supply offsets splitting a surrogate pair during abnormal composition states;
/// this snaps downward to the start of the enclosing Unicode scalar value to eliminate slice-boundary panics.
#[must_use]
pub fn clamp_utf16_to_char_boundary(text: &str, target_utf16: usize) -> usize {
    let mut u16_acc = 0usize;
    for (byte_idx, ch) in text.char_indices() {
        if u16_acc >= target_utf16 {
            return byte_idx;
        }
        let step = ch.len_utf16();
        if u16_acc + step > target_utf16 {
            return byte_idx;
        }
        u16_acc += step;
    }
    text.len()
}

/// Backward-compatible alias for `clamp_utf16_to_char_boundary`.
#[inline]
#[must_use]
pub fn utf16_offset_to_utf8_clamped(text: &str, target_utf16: usize) -> usize {
    clamp_utf16_to_char_boundary(text, target_utf16)
}

/// Strictly validates a UTF-16 half-open range `[start_utf16, end_utf16)` submitted by an OS IME and losslessly converts it to a UTF-8 `TextRange`.
///
/// Rationale: unlike the forgiving clamping helper, selection replacement and composition rollback must reject split surrogate pairs or stale out-of-bounds ranges (`KUI022`) to prevent silently truncating user text.
pub fn validate_utf16_range(
    text: &str,
    start_utf16: usize,
    end_utf16: usize,
) -> Result<TextRange, TextError> {
    if start_utf16 > end_utf16 {
        let total_utf16 = text.encode_utf16().count();
        return Err(TextError::InvalidUtf16Range {
            start_utf16,
            end_utf16,
            total_utf16,
        });
    }
    let mut u16_acc = 0usize;
    let mut resolved_start = None;
    let mut resolved_end = None;

    for (byte_idx, ch) in text.char_indices() {
        if u16_acc == start_utf16 {
            resolved_start = Some(byte_idx);
        }
        if u16_acc == end_utf16 {
            resolved_end = Some(byte_idx);
        }
        let step = ch.len_utf16();
        if u16_acc < start_utf16 && start_utf16 < u16_acc + step {
            return Err(TextError::SurrogateMidpointUtf16(start_utf16));
        }
        if u16_acc < end_utf16 && end_utf16 < u16_acc + step {
            return Err(TextError::SurrogateMidpointUtf16(end_utf16));
        }
        u16_acc += step;
    }
    if u16_acc == start_utf16 {
        resolved_start = Some(text.len());
    }
    if u16_acc == end_utf16 {
        resolved_end = Some(text.len());
    }

    match (resolved_start, resolved_end) {
        (Some(start), Some(end)) => Ok(TextRange::new(start, end)),
        _ => Err(TextError::InvalidUtf16Range {
            start_utf16,
            end_utf16,
            total_utf16: u16_acc,
        }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn utf16_clamp_and_strict_range_validator_handle_surrogates_and_bounds() {
        let s = "中🚀文";
        assert_eq!(clamp_utf16_to_char_boundary(s, 0), 0);
        assert_eq!(clamp_utf16_to_char_boundary(s, 1), 3);
        assert_eq!(clamp_utf16_to_char_boundary(s, 2), 3);
        assert_eq!(clamp_utf16_to_char_boundary(s, 3), 7);
        assert_eq!(clamp_utf16_to_char_boundary(s, 99), s.len());

        // Rocket emoji spans UTF-16 [1..3) and UTF-8 [3..7)
        assert_eq!(validate_utf16_range(s, 1, 3), Ok(TextRange::new(3, 7)));
        assert_eq!(
            validate_utf16_range(s, 2, 3),
            Err(TextError::SurrogateMidpointUtf16(2))
        );
        assert_eq!(
            validate_utf16_range(s, 0, 5),
            Err(TextError::InvalidUtf16Range {
                start_utf16: 0,
                end_utf16: 5,
                total_utf16: 4,
            })
        );
    }
}
