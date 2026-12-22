// @author kongweiguang

//! Canonical shaping and raster keys with exact equality after hash bucketing.

use crate::paragraph::{ParagraphRequest, WrapMode};
use crate::{GlyphRasterRequest, TextError};
use core::hash::{Hash, Hasher};
use core::num::NonZeroU64;
use kpui_types::{GlyphCacheId, Px, ScaleFactor};
use std::collections::HashMap;
use std::hash::DefaultHasher;
use std::sync::{Mutex, MutexGuard, OnceLock};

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

/// Raster output style; each mode produces different cached pixels.
#[non_exhaustive]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum RasterMode {
    /// Single channel grayscale coverage.
    #[default]
    Grayscale,
    /// Monochrome threshold coverage.
    Monochrome,
    /// Three channel subpixel coverage.
    Subpixel,
    /// Color glyph output.
    Color,
}

/// Transform bucket used to keep raster caches safe across geometry changes.
#[non_exhaustive]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum RasterTransformClass {
    /// No non-identity transform is applied.
    #[default]
    Identity,
    /// A scale or axis-aligned reflection is applied.
    AxisAligned,
    /// A general affine transform is applied.
    GeneralAffine,
}

/// Complete raster identity; no packed field aliases another field.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct GlyphRasterKey {
    font_id: u64,
    font_resource_revision: u32,
    variation_hash: u64,
    glyph_id: u16,
    size_q6: u16,
    subpixel_phase_q2: u8,
    raster_mode: RasterMode,
    weight: u16,
    italic: bool,
    palette_index: u16,
    transform_class: RasterTransformClass,
}

impl GlyphRasterKey {
    /// Creates a raster key with stable defaults for optional raster dimensions.
    #[must_use]
    pub const fn new(font_id: u64, glyph_id: u16, size_q6: u16) -> Self {
        Self {
            font_id,
            font_resource_revision: 0,
            variation_hash: 0,
            glyph_id,
            size_q6,
            subpixel_phase_q2: 0,
            raster_mode: RasterMode::Grayscale,
            weight: 400,
            italic: false,
            palette_index: 0,
            transform_class: RasterTransformClass::Identity,
        }
    }

    /// Builds a checked raster key from a glyph request and style metadata.
    pub fn from_request(font_id: u64, request: &GlyphRasterRequest) -> Result<Self, TextError> {
        let size_q6 = quantize_px_q6(request.font_size(), request.scale_factor())
            .map_err(|_| TextError::InvalidRasterRequest)?;
        let glyph_id =
            u16::try_from(request.glyph_id()).map_err(|_| TextError::InvalidRasterRequest)?;
        Ok(Self::new(font_id, glyph_id, size_q6)
            .with_italic(request.is_italic())
            .with_subpixel_phase_q2(request.subpixel_phase_q2()))
    }

    /// Sets the font resource generation so replaced font bytes cannot reuse old pixels.
    #[must_use]
    pub const fn with_font_resource_revision(mut self, revision: u32) -> Self {
        self.font_resource_revision = revision;
        self
    }

    /// Sets the variation identity used by variable font instances.
    #[must_use]
    pub const fn with_variation_hash(mut self, variation_hash: u64) -> Self {
        self.variation_hash = variation_hash;
        self
    }

    /// Sets the quarter-pixel horizontal phase, canonicalized to `0..=3`.
    #[must_use]
    pub const fn with_subpixel_phase_q2(mut self, phase: u8) -> Self {
        self.subpixel_phase_q2 = phase & 0b11;
        self
    }

    /// Selects the bitmap coverage mode.
    #[must_use]
    pub const fn with_raster_mode(mut self, mode: RasterMode) -> Self {
        self.raster_mode = mode;
        self
    }

    /// Sets the requested OpenType weight.
    #[must_use]
    pub const fn with_weight(mut self, weight: u16) -> Self {
        self.weight = weight;
        self
    }

    /// Enables synthetic italic rasterization.
    #[must_use]
    pub const fn with_italic(mut self, italic: bool) -> Self {
        self.italic = italic;
        self
    }

    /// Selects a color font palette.
    #[must_use]
    pub const fn with_palette_index(mut self, palette_index: u16) -> Self {
        self.palette_index = palette_index;
        self
    }

    /// Selects the affine transform raster bucket.
    #[must_use]
    pub const fn with_transform_class(mut self, class: RasterTransformClass) -> Self {
        self.transform_class = class;
        self
    }

    /// Returns the font identity.
    #[must_use]
    pub const fn font_id(&self) -> u64 {
        self.font_id
    }
    /// Returns the font resource revision.
    #[must_use]
    pub const fn font_resource_revision(&self) -> u32 {
        self.font_resource_revision
    }
    /// Returns the variation identity.
    #[must_use]
    pub const fn variation_hash(&self) -> u64 {
        self.variation_hash
    }
    /// Returns the font-local glyph identifier.
    #[must_use]
    pub const fn glyph_id(&self) -> u16 {
        self.glyph_id
    }
    /// Returns the physical size in Q6 pixels.
    #[must_use]
    pub const fn size_q6(&self) -> u16 {
        self.size_q6
    }
    /// Returns the quarter-pixel phase.
    #[must_use]
    pub const fn subpixel_phase_q2(&self) -> u8 {
        self.subpixel_phase_q2
    }
    /// Returns the coverage mode.
    #[must_use]
    pub const fn raster_mode(&self) -> RasterMode {
        self.raster_mode
    }
    /// Returns the OpenType weight.
    #[must_use]
    pub const fn weight(&self) -> u16 {
        self.weight
    }
    /// Returns whether italic styling is active.
    #[must_use]
    pub const fn is_italic(&self) -> bool {
        self.italic
    }
    /// Returns the color palette index.
    #[must_use]
    pub const fn palette_index(&self) -> u16 {
        self.palette_index
    }
    /// Returns the transform class.
    #[must_use]
    pub const fn transform_class(&self) -> RasterTransformClass {
        self.transform_class
    }
}

#[derive(Debug)]
struct RegistryState {
    buckets: HashMap<u64, Vec<(GlyphRasterKey, GlyphCacheId)>>,
    next_id: Option<NonZeroU64>,
}

/// Thread-safe exact interning table that never reuses a valid identifier.
#[derive(Debug)]
pub struct GlyphKeyRegistry {
    state: Mutex<RegistryState>,
}

impl Default for GlyphKeyRegistry {
    /// Creates an empty registry with the first nonzero identifier available.
    fn default() -> Self {
        Self {
            state: Mutex::new(RegistryState {
                buckets: HashMap::new(),
                next_id: NonZeroU64::new(1),
            }),
        }
    }
}

impl GlyphKeyRegistry {
    /// Interns all eleven dimensions under one lock; hash collisions use full key equality.
    pub fn intern(&self, key: &GlyphRasterKey) -> GlyphCacheId {
        let mut state = self.lock_state();
        let mut hasher = DefaultHasher::new();
        key.hash(&mut hasher);
        let bucket_hash = hasher.finish();
        if let Some((_, id)) = state
            .buckets
            .get(&bucket_hash)
            .and_then(|bucket| bucket.iter().find(|(candidate, _)| candidate == key))
        {
            return *id;
        }
        let Some(raw) = state.next_id else {
            return GlyphCacheId::INVALID;
        };
        let id = GlyphCacheId::from_nonzero(raw);
        state.next_id = raw.get().checked_add(1).and_then(NonZeroU64::new);
        state
            .buckets
            .entry(bucket_hash)
            .or_default()
            .push((*key, id));
        id
    }

    /// Returns a guard even after mutex poisoning because the interning map remains structurally valid.
    fn lock_state(&self) -> MutexGuard<'_, RegistryState> {
        self.state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }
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
