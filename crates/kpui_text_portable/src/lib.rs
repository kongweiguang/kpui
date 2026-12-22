// @author kongweiguang

#![deny(unsafe_code)]

//! Pinned deterministic text backend backed by embedded OFL fonts and small Unicode algorithms.

mod fonts;
mod raster;
mod sha256;
mod shaper;

pub use fonts::embedded_font_names;

use crate::fonts::{EXPECTED_DIGESTS, verify_manifest};
use crate::shaper::font::{GlyphRasterDescriptor, lock_descriptors};
use kpui_text::{
    GlyphBitmap, GlyphKeyRegistry, GlyphRasterRequest, ParagraphLayout, ParagraphRequest,
    TextBackend, TextError, TextLayoutCache, TextMemorySnapshot, TextProfile,
};
use std::collections::HashMap;
use std::sync::{Arc, Mutex};

/// Portable deterministic text backend with its own geometry and logical glyph registries.
#[derive(Debug)]
pub struct PinnedPortableTextBackend {
    cache: TextLayoutCache,
    glyph_registry: GlyphKeyRegistry,
    descriptors: Mutex<HashMap<kpui_types::GlyphCacheId, GlyphRasterDescriptor>>,
}

/// Compatibility alias for the portable backend.
pub type PinnedPortableBackend = PinnedPortableTextBackend;

impl PinnedPortableTextBackend {
    /// Verifies the pinned manifest and creates an empty shaping backend.
    pub fn new() -> Result<Self, TextError> {
        Self::with_manifest_digests(EXPECTED_DIGESTS)
    }

    /// Verifies embedded font bytes against supplied manifest digests for reproducible negative tests.
    pub fn with_manifest_digests(digests: [[u8; 32]; 7]) -> Result<Self, TextError> {
        verify_manifest(&digests)?;
        Ok(Self {
            cache: TextLayoutCache::default(),
            glyph_registry: GlyphKeyRegistry::default(),
            descriptors: Mutex::new(HashMap::new()),
        })
    }

    /// Returns an atomic snapshot of geometry cache, pin, and transient accounting.
    #[must_use]
    pub fn memory_snapshot(&self) -> TextMemorySnapshot {
        self.cache.controller().snapshot()
    }
}

impl TextBackend for PinnedPortableTextBackend {
    /// Reports the pinned portable profile.
    fn profile(&self) -> TextProfile {
        TextProfile::PinnedPortable
    }

    /// Shapes with HarfRust, stores revision-independent geometry, and returns a current revision wrapper.
    fn layout_paragraph(
        &self,
        request: &ParagraphRequest,
    ) -> Result<Arc<ParagraphLayout>, TextError> {
        self.cache
            .controller()
            .set_font_collection_revision(request.font_collection_revision());
        let controller = self.cache.controller().clone();
        self.cache.get_or_shape(request, || {
            shaper::shape_paragraph(
                request,
                &self.glyph_registry,
                &self.descriptors,
                &controller,
            )
        })
    }

    /// Rasterizes Skrifa outlines or embedded masks into deterministic grayscale coverage.
    fn rasterize(&self, request: &GlyphRasterRequest) -> Result<GlyphBitmap, TextError> {
        let descriptor = lock_descriptors(&self.descriptors)
            .get(&request.cache_id())
            .copied()
            .unwrap_or(GlyphRasterDescriptor {
                font_id: 1,
                weight: 400,
                italic: request.is_italic(),
                missing: false,
            });
        raster::rasterize(request, descriptor)
    }
}

#[cfg(test)]
mod tests;
