// @author kongweiguang

//! Windows native `DirectWrite` text backend with zero bundled dictionaries (implements the open `kpui_text::TextBackend` strategy contract).

use kpui_text::{
    DeterministicMetricsModel, GlyphBitmap, GlyphRasterRequest, ParagraphLayout, ParagraphRequest,
    TextBackend, TextError, TextProfile, layout_with_metrics_model, rasterize_synthetic_glyph,
};
use std::sync::Arc;

/// `DirectWrite` text layout strategy adapter (strictly preserves the same hard-break and ink-overhang invariants prior to `WP-14` native COM shaping).
#[derive(Debug, Default)]
pub struct DirectWriteBackend;

impl DirectWriteBackend {
    const MODEL: DeterministicMetricsModel = DeterministicMetricsModel {
        ascii_width_factor: 0.6,
        wide_width_factor: 1.0,
        line_height_min_factor: 1.4,
        aa_fringe_px: 1.0,
        italic_overhang_factor: 0.25,
        backend_salt: 0x4457_5249_5445_5733,
    };

    /// Creates a `DirectWrite` text backend instance.
    #[must_use]
    pub const fn new() -> Self {
        Self
    }
}

impl TextBackend for DirectWriteBackend {
    fn profile(&self) -> TextProfile {
        TextProfile::Native
    }

    fn layout_paragraph(
        &self,
        request: &ParagraphRequest,
    ) -> Result<Arc<ParagraphLayout>, TextError> {
        layout_with_metrics_model(request, Self::MODEL)
    }

    fn rasterize(&self, request: &GlyphRasterRequest) -> Result<GlyphBitmap, TextError> {
        rasterize_synthetic_glyph(request)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kpui_text::TextSpanStyle;
    use kpui_types::Px;

    #[test]
    fn directwrite_backend_respects_hard_line_breaks_and_overhang_ink_bounds() {
        let backend = DirectWriteBackend::new();
        let req = ParagraphRequest::new(
            "first line\nsecond line\n",
            TextSpanStyle::new(Px(14.0)).with_italic(true),
        );
        let layout = backend.layout_paragraph(&req).unwrap();
        assert_eq!(layout.metrics().line_count(), 3);
        assert!(
            layout.metrics().ink_bounds().size.width.0 > layout.metrics().advance_bounds().width.0
        );
    }
}
