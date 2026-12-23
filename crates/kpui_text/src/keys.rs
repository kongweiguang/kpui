// @author kongweiguang

//! Canonical shaping and raster keys with exact equality after hash bucketing.

use crate::TextError;
use crate::paragraph::{ParagraphRequest, WrapMode};
use core::hash::{Hash, Hasher};
use kpui_types::{Px, ScaleFactor};
use std::hash::DefaultHasher;
use std::sync::OnceLock;

mod glyph;
pub use glyph::{
    GlyphKeyLease, GlyphKeyRegistry, GlyphRasterKey, NamespacedGlyphId, RasterMode,
    RasterTransformClass, RegistryId, resolve_grayscale_fallback,
};

#[inline]
fn canonical_f32_bits(value: f32) -> u32 {
    if value == 0.0 {
        0.0f32.to_bits()
    } else {
        value.to_bits()
    }
}

#[inline]
fn canonical_f64_bits(value: f64) -> u64 {
    if value == 0.0 {
        0.0f64.to_bits()
    } else {
        value.to_bits()
    }
}

/// Quantizes a logical font size and display scale to physical Q6 pixels.
pub fn quantize_px_q6(logical_px: Px, scale_factor: ScaleFactor) -> Result<u16, TextError> {
    if !logical_px.0.is_finite() || logical_px.0 <= 0.0 {
        return Err(TextError::InvalidFontSize);
    }
    let value = (f64::from(logical_px.0) * scale_factor.get() * 64.0 + 0.5).floor();
    if !value.is_finite() || value < 1.0 || value > f64::from(u16::MAX) {
        return Err(TextError::InvalidFontSize);
    }
    Ok(value as u16)
}

fn quantize_width_q6(width: Option<Px>, scale: ScaleFactor) -> Result<Option<u32>, TextError> {
    let Some(width) = width else { return Ok(None) };
    if !width.0.is_finite() || width.0 < 0.0 {
        return Err(TextError::InvalidMaxWidth);
    }
    let value = (f64::from(width.0) * scale.get() * 64.0 + 0.5).floor();
    if !value.is_finite() || value > f64::from(u32::MAX) {
        return Err(TextError::InvalidMaxWidth);
    }
    Ok(Some(value as u32))
}

/// Returns the process-wide registry used by compatibility shaping helpers.
pub(crate) fn global_glyph_key_registry() -> &'static GlyphKeyRegistry {
    static REGISTRY: OnceLock<GlyphKeyRegistry> = OnceLock::new();
    REGISTRY.get_or_init(GlyphKeyRegistry::default)
}

/// Hashes text context for compatibility shaper glyph identity.
pub(crate) fn hash_text_context(request: &ParagraphRequest) -> u64 {
    let mut hasher = DefaultHasher::new();
    request.font_family().hash(&mut hasher);
    request.locale().hash(&mut hasher);
    canonical_f64_bits(request.scale_factor().get()).hash(&mut hasher);
    request.opentype_features().hash(&mut hasher);
    hasher.finish()
}

/// Full shaping inputs for one text run; paint color is deliberately excluded.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct ShapeKey {
    text: std::sync::Arc<str>,
    font_family: std::sync::Arc<str>,
    locale: std::sync::Arc<str>,
    font_collection_revision: u32,
    size_q6: u16,
    scale_factor_bits: u64,
    weight: u16,
    italic: bool,
    variation_hash: u64,
    variation_instance: crate::VariationInstanceId,
    features: u64,
}

impl ShapeKey {
    /// Builds a validated run key with all shaping-relevant base style fields.
    pub fn from_request(request: &ParagraphRequest) -> Result<Self, TextError> {
        let style = request.base_style();
        Ok(Self {
            text: request.shared_text().clone(),
            font_family: std::sync::Arc::from(request.font_family()),
            locale: std::sync::Arc::from(request.locale()),
            font_collection_revision: request.font_collection_revision(),
            size_q6: quantize_px_q6(style.font_size(), request.scale_factor())?,
            scale_factor_bits: canonical_f64_bits(request.scale_factor().get()),
            weight: style.weight(),
            italic: style.is_italic(),
            variation_hash: style.variation_hash(),
            variation_instance: style.variation_instance(),
            features: request.opentype_features(),
        })
    }

    /// Returns the quantized physical font size.
    #[must_use]
    pub const fn size_q6(&self) -> u16 {
        self.size_q6
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
struct SpanShapeKey {
    start: usize,
    end: usize,
    size_q6: u16,
    line_height_bits: u32,
    weight: u16,
    italic: bool,
    variation_hash: u64,
    variation_instance: crate::VariationInstanceId,
}

impl SpanShapeKey {
    /// Converts one style span while excluding its paint-only color.
    fn from_span(span: &crate::paragraph::TextSpan, scale: ScaleFactor) -> Result<Self, TextError> {
        let style = span.style();
        if !style.line_height_factor().is_finite() || style.line_height_factor() <= 0.0 {
            return Err(TextError::InvalidFontSize);
        }
        Ok(Self {
            start: span.range().start,
            end: span.range().end,
            size_q6: quantize_px_q6(style.font_size(), scale)?,
            line_height_bits: canonical_f32_bits(style.line_height_factor()),
            weight: style.weight(),
            italic: style.is_italic(),
            variation_hash: style.variation_hash(),
            variation_instance: style.variation_instance(),
        })
    }
}

/// Full paragraph geometry key; source revision and colors are metadata, not shaping inputs.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct ParagraphShapeKey {
    text: std::sync::Arc<str>,
    font_family: std::sync::Arc<str>,
    locale: std::sync::Arc<str>,
    font_collection_revision: u32,
    base_size_q6: u16,
    base_line_height_bits: u32,
    base_weight: u16,
    base_italic: bool,
    base_variation_hash: u64,
    base_variation_instance: crate::VariationInstanceId,
    spans: Vec<SpanShapeKey>,
    wrap_mode: WrapMode,
    max_width_q6: Option<u32>,
    scale_factor_bits: u64,
    features: u64,
}

impl ParagraphShapeKey {
    /// Builds a canonical paragraph key and validates its span and metric inputs.
    pub fn from_request(request: &ParagraphRequest) -> Result<Self, TextError> {
        let style = request.base_style();
        if !style.line_height_factor().is_finite() || style.line_height_factor() <= 0.0 {
            return Err(TextError::InvalidFontSize);
        }
        let mut spans = Vec::with_capacity(request.spans().len());
        let mut previous_end = 0usize;
        for span in request.spans() {
            if span.range().start < previous_end
                || span.range().end < span.range().start
                || span.range().end > request.text().len()
                || !request.text().is_char_boundary(span.range().start)
                || !request.text().is_char_boundary(span.range().end)
            {
                return Err(TextError::InvalidTextRange {
                    start: span.range().start,
                    end: span.range().end,
                    len: request.text().len(),
                });
            }
            previous_end = span.range().end;
            spans.push(SpanShapeKey::from_span(span, request.scale_factor())?);
        }
        Ok(Self {
            text: request.shared_text().clone(),
            font_family: std::sync::Arc::from(request.font_family()),
            locale: std::sync::Arc::from(request.locale()),
            font_collection_revision: request.font_collection_revision(),
            base_size_q6: quantize_px_q6(style.font_size(), request.scale_factor())?,
            base_line_height_bits: canonical_f32_bits(style.line_height_factor()),
            base_weight: style.weight(),
            base_italic: style.is_italic(),
            base_variation_hash: style.variation_hash(),
            base_variation_instance: style.variation_instance(),
            spans,
            wrap_mode: request.wrap_mode(),
            max_width_q6: quantize_width_q6(request.max_width(), request.scale_factor())?,
            scale_factor_bits: canonical_f64_bits(request.scale_factor().get()),
            features: request.opentype_features(),
        })
    }

    /// Returns the base physical font size in Q6 pixels.
    #[must_use]
    pub const fn base_size_q6(&self) -> u16 {
        self.base_size_q6
    }
    /// Returns the base variation identity.
    #[must_use]
    pub const fn base_variation_hash(&self) -> u64 {
        self.base_variation_hash
    }
    /// Returns the base interned variable-font instance.
    #[must_use]
    pub const fn base_variation_instance(&self) -> crate::VariationInstanceId {
        self.base_variation_instance
    }
    /// Returns the font collection generation.
    #[must_use]
    pub const fn font_collection_revision(&self) -> u32 {
        self.font_collection_revision
    }
}

/// Compatibility name for callers of the previous paragraph cache key.
pub type ParagraphKey = ParagraphShapeKey;

#[cfg(test)]
#[path = "keys/tests.rs"]
mod tests;
