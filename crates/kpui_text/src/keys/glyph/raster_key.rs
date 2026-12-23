// @author kongweiguang

//! Complete canonical raster identity and its checked constructors.

use crate::{FontResourceId, GlyphRasterRequest, TextError, VariationInstanceId};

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

/// Complete canonical raster identity; placement offsets and advances are intentionally absent.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct GlyphRasterKey {
    font_id: u64,
    font_resource_revision: u64,
    variation_hash: u64,
    variation_instance: VariationInstanceId,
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
            variation_instance: VariationInstanceId::NONE,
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
        let size_q6 = crate::quantize_px_q6(request.font_size(), request.scale_factor())
            .map_err(|_| TextError::InvalidRasterRequest)?;
        let glyph_id =
            u16::try_from(request.glyph_id()).map_err(|_| TextError::InvalidRasterRequest)?;
        Ok(Self::new(font_id, glyph_id, size_q6)
            .with_italic(request.is_italic())
            .with_subpixel_phase_q2(request.subpixel_phase_q2()))
    }

    /// Sets the stable typed font resource identity.
    #[must_use]
    pub const fn with_font_resource(mut self, resource: FontResourceId) -> Self {
        self.font_id = resource.get();
        self
    }

    /// Sets the full font resource generation so replaced bytes cannot reuse old pixels.
    #[must_use]
    pub const fn with_font_resource_revision(mut self, revision: u64) -> Self {
        self.font_resource_revision = revision;
        self
    }

    /// Sets the legacy opaque variation digest retained for source compatibility.
    #[must_use]
    pub const fn with_variation_hash(mut self, variation_hash: u64) -> Self {
        self.variation_hash = variation_hash;
        self
    }

    /// Sets the exact interned variable-font axis instance.
    #[must_use]
    pub const fn with_variation_instance(mut self, variation: VariationInstanceId) -> Self {
        self.variation_instance = variation;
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
    /// Returns the stable typed font resource identity.
    #[must_use]
    pub const fn font_resource(&self) -> FontResourceId {
        FontResourceId::from_raw(self.font_id)
    }

    /// Returns the font resource generation.
    #[must_use]
    pub const fn font_resource_revision(&self) -> u64 {
        self.font_resource_revision
    }
    /// Returns the legacy variation digest.
    #[must_use]
    pub const fn variation_hash(&self) -> u64 {
        self.variation_hash
    }
    /// Returns the exact variation instance.
    #[must_use]
    pub const fn variation_instance(&self) -> VariationInstanceId {
        self.variation_instance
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
