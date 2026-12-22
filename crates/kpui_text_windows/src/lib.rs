// @author kongweiguang

#![deny(unsafe_code)]

//! Zero-dictionary native Windows DirectWrite backend for `kpui_text`.

pub use kpui_text::{
    GlyphBitmap, GlyphPixelFormat, GlyphRasterRequest, ParagraphLayout, ParagraphRequest,
    TextBackend, TextError, TextProfile,
};
#[cfg(not(windows))]
use std::sync::Arc;

#[cfg(windows)]
mod cache_bridge;
#[cfg(windows)]
mod com;
#[cfg(windows)]
mod raster;
#[cfg(windows)]
mod shaper;
#[cfg(windows)]
mod utf16;

#[cfg(windows)]
pub use cache_bridge::DirectWriteBackend;
#[cfg(windows)]
pub use com::live_com_objects;

#[cfg(windows)]
#[cfg(test)]
#[path = "tests.rs"]
mod tests;

#[cfg(not(windows))]
#[derive(Debug, Default)]
pub struct DirectWriteBackend;

#[cfg(not(windows))]
impl DirectWriteBackend {
    /// Creates a platform placeholder that reports native text as unavailable.
    #[must_use]
    pub const fn new() -> Self {
        Self
    }

    /// Returns the platform availability error for this Windows-only backend.
    pub fn try_new() -> Result<Self, TextError> {
        Err(TextError::BackendUnavailable)
    }

    /// Reports that Windows font collections cannot be refreshed on this target.
    pub fn notify_font_collection_changed(&self) -> Result<kpui_types::Revision, TextError> {
        Err(TextError::BackendUnavailable)
    }
}

#[cfg(not(windows))]
impl TextBackend for DirectWriteBackend {
    fn profile(&self) -> TextProfile {
        TextProfile::Native
    }

    fn layout_paragraph(
        &self,
        _request: &ParagraphRequest,
    ) -> Result<Arc<ParagraphLayout>, TextError> {
        Err(TextError::BackendUnavailable)
    }

    fn rasterize(&self, _request: &GlyphRasterRequest) -> Result<GlyphBitmap, TextError> {
        Err(TextError::BackendUnavailable)
    }
}
