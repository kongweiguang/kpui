// @author kongweiguang

//! Glyph raster request and bitmap contracts shared by native and portable backends.

use crate::{FontResourceLease, GlyphKeyLease, RunFontBinding, TextError};
use kpui_types::{GlyphCacheId, Px, ScaleFactor};

/// Physical channel layout used by a glyph raster request and its bitmap.
#[non_exhaustive]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum GlyphPixelFormat {
    /// One alpha coverage byte per physical pixel.
    #[default]
    Grayscale8,
    /// Red, green, and blue coverage bytes per physical pixel.
    ClearTypeRgb8,
}

/// On-demand single-glyph rasterization request descriptor.
#[derive(Clone, Debug, PartialEq)]
pub struct GlyphRasterRequest {
    cache_id: GlyphCacheId,
    glyph_id: u32,
    font_size: Px,
    scale_factor: ScaleFactor,
    subpixel_phase_q2: u8,
    italic: bool,
    pixel_format: GlyphPixelFormat,
    font_binding: Option<RunFontBinding>,
    font_resource: Option<FontResourceLease>,
    key_lease: Option<GlyphKeyLease>,
}

impl GlyphRasterRequest {
    /// Constructs a grayscale request with the given cache key, glyph ID, and logical font size.
    #[must_use]
    pub const fn new(cache_id: GlyphCacheId, glyph_id: u32, font_size: Px) -> Self {
        Self {
            cache_id,
            glyph_id,
            font_size,
            scale_factor: ScaleFactor::STANDARD_1X,
            subpixel_phase_q2: 0,
            italic: false,
            pixel_format: GlyphPixelFormat::Grayscale8,
            font_binding: None,
            font_resource: None,
            key_lease: None,
        }
    }

    /// Sets the target display's physical scale factor.
    #[must_use]
    pub const fn with_scale_factor(mut self, scale_factor: ScaleFactor) -> Self {
        self.scale_factor = scale_factor;
        self
    }

    /// Sets the `1/4`-pixel horizontal subpixel quantization phase (`0..=3`).
    #[must_use]
    pub const fn with_subpixel_phase_q2(mut self, phase: u8) -> Self {
        self.subpixel_phase_q2 = phase & 0b11;
        self
    }

    /// Sets whether synthetic italic overhang is enabled.
    #[must_use]
    pub const fn with_italic(mut self, italic: bool) -> Self {
        self.italic = italic;
        self
    }

    /// Selects the physical coverage format returned by the rasterizer.
    #[must_use]
    pub const fn with_pixel_format(mut self, format: GlyphPixelFormat) -> Self {
        self.pixel_format = format;
        self
    }

    /// Attaches the exact run font binding and owning leases for detached rasterization.
    #[must_use]
    pub fn with_font_binding(
        mut self,
        binding: RunFontBinding,
        resource: FontResourceLease,
        key_lease: GlyphKeyLease,
    ) -> Self {
        self.cache_id = key_lease.glyph_id();
        self.font_binding = Some(binding);
        self.font_resource = Some(resource);
        self.key_lease = Some(key_lease);
        self
    }

    /// Returns the exact font binding, when this request owns one.
    #[must_use]
    pub const fn font_binding(&self) -> Option<RunFontBinding> {
        self.font_binding
    }

    /// Returns the live immutable font resource lease, when supplied by a retained run.
    #[must_use]
    pub const fn font_resource_lease(&self) -> Option<&FontResourceLease> {
        self.font_resource.as_ref()
    }

    /// Returns the key lease and its registry namespace, when supplied by a retained run.
    #[must_use]
    pub const fn glyph_key_lease(&self) -> Option<&GlyphKeyLease> {
        self.key_lease.as_ref()
    }

    /// Resolves a subpixel key to a separate grayscale identity for mono-shader fallback.
    pub fn resolve_grayscale_fallback(
        &self,
        registry: &crate::GlyphKeyRegistry,
        source_key: &crate::GlyphRasterKey,
    ) -> Result<Self, TextError> {
        let key_lease = registry.resolve_grayscale(source_key)?;
        let mut resolved = self.clone();
        resolved.cache_id = key_lease.glyph_id();
        resolved.pixel_format = GlyphPixelFormat::Grayscale8;
        resolved.key_lease = Some(key_lease);
        Ok(resolved)
    }

    /// Returns the logical glyph cache key.
    #[must_use]
    pub const fn cache_id(&self) -> GlyphCacheId {
        self.cache_id
    }

    /// Returns the font-local glyph ID.
    #[must_use]
    pub const fn glyph_id(&self) -> u32 {
        self.glyph_id
    }

    /// Returns the logical font size.
    #[must_use]
    pub const fn font_size(&self) -> Px {
        self.font_size
    }

    /// Returns the physical scale factor.
    #[must_use]
    pub const fn scale_factor(&self) -> ScaleFactor {
        self.scale_factor
    }

    /// Returns the quarter-pixel subpixel phase (`0..=3`).
    #[must_use]
    pub const fn subpixel_phase_q2(&self) -> u8 {
        self.subpixel_phase_q2
    }

    /// Returns whether this glyph is italic.
    #[must_use]
    pub const fn is_italic(&self) -> bool {
        self.italic
    }

    /// Returns the requested pixel coverage format.
    #[must_use]
    pub const fn pixel_format(&self) -> GlyphPixelFormat {
        self.pixel_format
    }
}

/// Immutable glyph bitmap with private dimensions, bearings, and packed pixel coverage.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GlyphBitmap {
    width_px: u16,
    height_px: u16,
    bearing_x_px: i16,
    bearing_y_px: i16,
    pixel_format: GlyphPixelFormat,
    coverage: Vec<u8>,
}

impl GlyphBitmap {
    /// Constructs a grayscale bitmap after validating one coverage byte per pixel.
    pub fn new(
        width_px: u16,
        height_px: u16,
        bearing_x_px: i16,
        bearing_y_px: i16,
        coverage: Vec<u8>,
    ) -> Result<Self, TextError> {
        let expected = usize::from(width_px) * usize::from(height_px);
        if coverage.len() != expected {
            return Err(TextError::InvalidRasterRequest);
        }
        Ok(Self {
            width_px,
            height_px,
            bearing_x_px,
            bearing_y_px,
            pixel_format: GlyphPixelFormat::Grayscale8,
            coverage,
        })
    }

    /// Constructs an RGB ClearType bitmap after validating three coverage bytes per pixel.
    pub fn new_cleartype(
        width: u16,
        height: u16,
        left: i16,
        top: i16,
        rgb_coverage: Vec<u8>,
    ) -> Result<Self, TextError> {
        let expected = usize::from(width)
            .checked_mul(usize::from(height))
            .and_then(|pixels| pixels.checked_mul(3))
            .ok_or(TextError::InvalidRasterBuffer)?;
        if rgb_coverage.len() != expected {
            return Err(TextError::InvalidRasterBuffer);
        }
        Ok(Self {
            width_px: width,
            height_px: height,
            bearing_x_px: left,
            bearing_y_px: top,
            pixel_format: GlyphPixelFormat::ClearTypeRgb8,
            coverage: rgb_coverage,
        })
    }

    /// Returns the bitmap's physical pixel width.
    #[must_use]
    pub const fn width_px(&self) -> u16 {
        self.width_px
    }

    /// Returns the bitmap's physical pixel height.
    #[must_use]
    pub const fn height_px(&self) -> u16 {
        self.height_px
    }

    /// Returns the horizontal pixel bearing relative to the glyph origin.
    #[must_use]
    pub const fn bearing_x_px(&self) -> i16 {
        self.bearing_x_px
    }

    /// Returns the vertical pixel bearing relative to the baseline.
    #[must_use]
    pub const fn bearing_y_px(&self) -> i16 {
        self.bearing_y_px
    }

    /// Returns the pixel coverage format stored in this bitmap.
    #[must_use]
    pub const fn pixel_format(&self) -> GlyphPixelFormat {
        self.pixel_format
    }

    /// Returns packed coverage bytes: one byte per grayscale pixel or three RGB bytes per ClearType pixel.
    #[must_use]
    pub fn coverage(&self) -> &[u8] {
        &self.coverage
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kpui_types::GlyphCacheId;

    #[test]
    fn grayscale_constructor_and_request_keep_grayscale_defaults() {
        let bitmap = GlyphBitmap::new(2, 1, -1, 3, vec![10, 20]);
        assert_eq!(
            bitmap.map(|bitmap| bitmap.pixel_format()),
            Ok(GlyphPixelFormat::Grayscale8)
        );
        assert_eq!(
            GlyphBitmap::new(2, 1, 0, 0, vec![10]),
            Err(TextError::InvalidRasterRequest)
        );
        let request = GlyphRasterRequest::new(GlyphCacheId::new(1).unwrap(), 42, Px(16.0));
        assert_eq!(request.pixel_format(), GlyphPixelFormat::Grayscale8);
        assert_eq!(
            request
                .with_pixel_format(GlyphPixelFormat::ClearTypeRgb8)
                .pixel_format(),
            GlyphPixelFormat::ClearTypeRgb8
        );
    }

    #[test]
    fn cleartype_constructor_checks_three_bytes_per_pixel() {
        let bitmap = GlyphBitmap::new_cleartype(2, 3, -2, 4, vec![128; 18]);
        assert_eq!(
            bitmap.map(|bitmap| (bitmap.pixel_format(), bitmap.coverage().len())),
            Ok((GlyphPixelFormat::ClearTypeRgb8, 18))
        );
        assert_eq!(
            GlyphBitmap::new_cleartype(2, 3, 0, 0, vec![128; 17]),
            Err(TextError::InvalidRasterBuffer)
        );
    }
}
