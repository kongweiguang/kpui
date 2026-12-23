// @author kongweiguang

//! Canonical glyph raster keys and reference-aware namespaced registries.

mod raster_key;
mod registry;

pub use raster_key::{GlyphRasterKey, RasterMode, RasterTransformClass};
pub use registry::{GlyphKeyLease, GlyphKeyRegistry, NamespacedGlyphId, RegistryId};

use crate::TextError;

/// Re-resolves a glyph into grayscale mode before a mono shader samples its atlas entry.
pub fn resolve_grayscale_fallback(
    registry: &GlyphKeyRegistry,
    clear_type_key: &GlyphRasterKey,
) -> Result<GlyphKeyLease, TextError> {
    registry.resolve_grayscale(clear_type_key)
}

#[cfg(test)]
#[path = "glyph_tests.rs"]
mod tests;
