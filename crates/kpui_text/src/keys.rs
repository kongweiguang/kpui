// @author kongweiguang

//! Three-tier canonical layout cache keys quantized to `1/64 px` (`Q6`) physical font size: `ShapeKey`, `ParagraphKey`, and `GlyphRasterKey`.

use crate::paragraph::{ParagraphRequest, WrapMode};
use crate::{GlyphRasterRequest, TextError};
use core::num::NonZeroU64;
use kpui_types::{Color, GlyphCacheId, NodeKey, Px, ScaleFactor, mix64};
use std::sync::Arc;

#[inline]
fn canonical_f32_bits(v: f32) -> u32 {
    if v == 0.0 {
        0.0f32.to_bits()
    } else {
        v.to_bits()
    }
}

#[inline]
fn canonical_f64_bits(v: f64) -> u64 {
    if v == 0.0 {
        0.0f64.to_bits()
    } else {
        v.to_bits()
    }
}

/// Jointly quantizes a logical font size and display `ScaleFactor` to a `1/64` physical pixel integer (`Q6` fixed-point, `size_q6: u16`, covering up to `~1,023.98 px`).
pub fn quantize_px_q6(logical_px: Px, scale_factor: ScaleFactor) -> Result<u16, TextError> {
    if !logical_px.0.is_finite() || logical_px.0 <= 0.0 {
        return Err(TextError::InvalidFontSize);
    }
    let scaled_q6 = (f64::from(logical_px.0) * scale_factor.get() * 64.0 + 0.5).floor();
    if !scaled_q6.is_finite() || scaled_q6 < 1.0 || scaled_q6 > f64::from(u16::MAX) {
        return Err(TextError::InvalidFontSize);
    }
    Ok(scaled_q6 as u16)
}

fn quantize_opt_width_q6(
    max_width: Option<Px>,
    scale_factor: ScaleFactor,
) -> Result<Option<u32>, TextError> {
    let Some(w) = max_width else {
        return Ok(None);
    };
    if !w.0.is_finite() || w.0 < 0.0 {
        return Err(TextError::InvalidMaxWidth);
    }
    let q6 = (f64::from(w.0) * scale_factor.get() * 64.0 + 0.5).floor();
    if !q6.is_finite() || q6 < 0.0 || q6 > f64::from(u32::MAX) {
        return Err(TextError::InvalidMaxWidth);
    }
    Ok(Some(q6 as u32))
}

/// Authoritative composite key for per-glyph physical bitmap caching and logical `GlyphCacheId` derivation (unified at `Q6` `1/64` physical pixel precision to eliminate drift between docs `03`/`04`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct GlyphRasterKey {
    font_id: u64,
    glyph_id: u32,
    size_q6: u16,
    weight: u16,
    italic: bool,
    subpixel_phase_q2: u8,
    features: u64,
}

impl GlyphRasterKey {
    /// Constructs a canonical glyph raster cache key (horizontal subpixel phase is clamped to `0..4`).
    #[must_use]
    pub const fn new(
        font_id: u64,
        glyph_id: u32,
        size_q6: u16,
        weight: u16,
        italic: bool,
        subpixel_phase_q2: u8,
        features: u64,
    ) -> Self {
        Self {
            font_id,
            glyph_id,
            size_q6,
            weight,
            italic,
            subpixel_phase_q2: subpixel_phase_q2 & 0b11,
            features,
        }
    }

    /// Constructs a checked `GlyphRasterKey` from a `GlyphRasterRequest` and font style context.
    pub fn from_request(
        font_id: u64,
        weight: u16,
        features: u64,
        request: &GlyphRasterRequest,
    ) -> Result<Self, TextError> {
        let size_q6 = quantize_px_q6(request.font_size(), request.scale_factor())
            .map_err(|_| TextError::InvalidRasterRequest)?;
        Ok(Self::new(
            font_id,
            request.glyph_id(),
            size_q6,
            weight,
            request.is_italic(),
            request.subpixel_phase_q2(),
            features,
        ))
    }

    /// Returns the font identifier hash.
    #[must_use]
    pub const fn font_id(&self) -> u64 {
        self.font_id
    }

    /// Returns the glyph index.
    #[must_use]
    pub const fn glyph_id(&self) -> u32 {
        self.glyph_id
    }

    /// Returns the font size in `1/64` physical pixels (`Q6`).
    #[must_use]
    pub const fn size_q6(&self) -> u16 {
        self.size_q6
    }

    /// Returns the font weight (`100..=900`).
    #[must_use]
    pub const fn weight(&self) -> u16 {
        self.weight
    }

    /// Returns whether italic style is enabled.
    #[must_use]
    pub const fn is_italic(&self) -> bool {
        self.italic
    }

    /// Returns the four-step horizontal subpixel phase (`0..4`).
    #[must_use]
    pub const fn subpixel_phase_q2(&self) -> u8 {
        self.subpixel_phase_q2
    }

    /// Returns the `OpenType` feature mask digest.
    #[must_use]
    pub const fn features(&self) -> u64 {
        self.features
    }

    /// Derives a nonzero deterministic `GlyphCacheId` incorporating font size, `ScaleFactor`, weight, italic, phase, font, and features (fixes `P1-06` italic collision bug).
    #[must_use]
    pub const fn to_cache_id(&self, backend_salt: u64) -> GlyphCacheId {
        let packed_style = (self.size_q6 as u64)
            | ((self.weight as u64) << 16)
            | ((self.subpixel_phase_q2 as u64) << 32)
            | ((self.italic as u64) << 40);
        let h1 = mix64(backend_salt ^ self.font_id);
        let h2 = mix64(h1 ^ ((self.glyph_id as u64) << 17) ^ packed_style);
        let final_hash = mix64(h2 ^ self.features);
        let nz = match NonZeroU64::new(final_hash) {
            Some(v) => v,
            None => NonZeroU64::MIN,
        };
        GlyphCacheId::from_nonzero(nz)
    }
}

/// Full composite key for the L3 single-run shaping cache (covers shared text, font family, locale, `Q6` font size, physical scale factor, weight, italic, and `OpenType` features).
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct ShapeKey {
    text: Arc<str>,
    font_family: Arc<str>,
    locale: Arc<str>,
    size_q6: u16,
    scale_factor_bits: u64,
    weight: u16,
    italic: bool,
    features: u64,
}

impl ShapeKey {
    /// Extracts a finiteness-validated L3 shaping cache key from `ParagraphRequest`.
    pub fn from_request(request: &ParagraphRequest) -> Result<Self, TextError> {
        let style = request.base_style();
        let size_q6 = quantize_px_q6(style.font_size(), request.scale_factor())?;
        Ok(Self {
            text: Arc::clone(request.shared_text()),
            font_family: Arc::from(request.font_family()),
            locale: Arc::from(request.locale()),
            size_q6,
            scale_factor_bits: canonical_f64_bits(request.scale_factor().get()),
            weight: style.weight(),
            italic: style.is_italic(),
            features: request.opentype_features(),
        })
    }

    /// Returns the quantized font size in `1/64` physical pixels.
    #[must_use]
    pub const fn size_q6(&self) -> u16 {
        self.size_q6
    }
}

/// Full L4 paragraph layout cache key (includes default font family, `Q6` default font size, locale, wrap mode, and `OpenType` features; fixes `P1-06`).
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct ParagraphKey {
    text: Arc<str>,
    font_family: Arc<str>,
    locale: Arc<str>,
    size_q6: u16,
    line_height_bits: u32,
    weight: u16,
    italic: bool,
    color: Color,
    wrap_mode: WrapMode,
    max_width_q6: Option<u32>,
    scale_factor_bits: u64,
    features: u64,
}

impl ParagraphKey {
    /// Constructs a full L4 paragraph cache key from `ParagraphRequest` (rejects non-finite font size, line height, or wrap width).
    pub fn from_request(request: &ParagraphRequest) -> Result<Self, TextError> {
        let style = request.base_style();
        if !style.line_height_factor().is_finite() || style.line_height_factor() <= 0.0 {
            return Err(TextError::InvalidFontSize);
        }
        let size_q6 = quantize_px_q6(style.font_size(), request.scale_factor())?;
        let max_width_q6 = quantize_opt_width_q6(request.max_width(), request.scale_factor())?;
        Ok(Self {
            text: Arc::clone(request.shared_text()),
            font_family: Arc::from(request.font_family()),
            locale: Arc::from(request.locale()),
            size_q6,
            line_height_bits: canonical_f32_bits(style.line_height_factor()),
            weight: style.weight(),
            italic: style.is_italic(),
            color: style.color(),
            wrap_mode: request.wrap_mode(),
            max_width_q6,
            scale_factor_bits: canonical_f64_bits(request.scale_factor().get()),
            features: request.opentype_features(),
        })
    }

    /// Returns the font size in `1/64` physical pixels.
    #[must_use]
    pub const fn size_q6(&self) -> u16 {
        self.size_q6
    }

    /// Returns the maximum wrap width in `1/64` physical pixels.
    #[must_use]
    pub const fn max_width_q6(&self) -> Option<u32> {
        self.max_width_q6
    }
}

pub(crate) fn hash_text_context(request: &ParagraphRequest) -> u64 {
    let fam_hash = NodeKey::from_str(request.font_family()).0;
    let loc_hash = NodeKey::from_str(request.locale()).0;
    let scale_bits = canonical_f64_bits(request.scale_factor().get());
    mix64(fam_hash ^ mix64(loc_hash) ^ scale_bits)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::paragraph::TextSpanStyle;

    #[test]
    fn canonical_q6_keys_distinguish_italic_weight_locale_family_features_and_scale() {
        let base_style = TextSpanStyle::new(Px(14.0));
        let base_req = ParagraphRequest::new("fn main() {}", base_style);
        let base_pkey = ParagraphKey::from_request(&base_req).unwrap();
        let base_skey = ShapeKey::from_request(&base_req).unwrap();
        assert_eq!(base_pkey.size_q6(), 14 * 64);

        let italic_req = ParagraphRequest::new("fn main() {}", base_style.with_italic(true));
        assert_ne!(base_pkey, ParagraphKey::from_request(&italic_req).unwrap());
        assert_ne!(base_skey, ShapeKey::from_request(&italic_req).unwrap());

        let zh_req = base_req.clone().with_locale("zh-CN");
        assert_ne!(base_pkey, ParagraphKey::from_request(&zh_req).unwrap());

        let mono_req = base_req.clone().with_font_family("JetBrains Mono");
        assert_ne!(base_pkey, ParagraphKey::from_request(&mono_req).unwrap());

        let feat_req = base_req.clone().with_opentype_features(0x01);
        assert_ne!(base_pkey, ParagraphKey::from_request(&feat_req).unwrap());

        let hi_dpi = ScaleFactor::new(1.25).unwrap();
        let dpi_req = base_req.with_scale_factor(hi_dpi);
        assert_ne!(base_pkey, ParagraphKey::from_request(&dpi_req).unwrap());

        let g_reg = GlyphRasterKey::new(1, 65, 14 * 64, 400, false, 0, 0);
        let g_ita = GlyphRasterKey::new(1, 65, 14 * 64, 400, true, 0, 0);
        let g_sub = GlyphRasterKey::new(1, 65, 14 * 64, 400, false, 2, 0);
        assert_ne!(g_reg.to_cache_id(9), g_ita.to_cache_id(9));
        assert_ne!(g_reg.to_cache_id(9), g_sub.to_cache_id(9));
    }
}
