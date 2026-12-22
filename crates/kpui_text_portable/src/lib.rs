// @author kongweiguang

//! 100% cross-machine deterministic text backend (used by `kpui_test::TestHost` headless regression tests and portable Linux builds).

use kpui_text::{
    DeterministicMetricsModel, GlyphBitmap, GlyphRasterRequest, ParagraphLayout, ParagraphRequest,
    TextBackend, TextError, TextProfile, layout_with_metrics_model, rasterize_synthetic_glyph,
};
use std::sync::Arc;

/// Fixed-metrics portable layout engine ensuring Windows dev machines and Linux CI containers produce bit-identical layout, hard breaks, and ink bounds.
#[derive(Debug, Default)]
pub struct PinnedPortableTextBackend;

/// Short type alias for `PinnedPortableTextBackend`.
pub type PinnedPortableBackend = PinnedPortableTextBackend;

impl PinnedPortableTextBackend {
    const MODEL: DeterministicMetricsModel = DeterministicMetricsModel {
        ascii_width_factor: 0.5,
        wide_width_factor: 1.0,
        line_height_min_factor: 1.5,
        aa_fringe_px: 1.0,
        italic_overhang_factor: 0.22,
        backend_salt: 0x504f_5254_4142_4c45,
    };

    /// Creates a stateless deterministic portable text backend instance.
    #[must_use]
    pub const fn new() -> Self {
        Self
    }
}

impl TextBackend for PinnedPortableTextBackend {
    fn profile(&self) -> TextProfile {
        TextProfile::PinnedPortable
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
    use kpui_text::{TextRange, TextSpanStyle};
    use kpui_types::{Point, Px};

    #[test]
    fn portable_backend_splits_hard_newlines_without_max_width_and_expands_italic_ink() {
        let backend = PinnedPortableTextBackend::new();
        let style = TextSpanStyle::new(Px(16.0)).with_italic(true);
        let req = ParagraphRequest::new("alpha\nbeta\ngamma", style);
        let layout = backend.layout_paragraph(&req).unwrap();

        assert_eq!(layout.metrics().line_count(), 3);
        assert_eq!(layout.lines().len(), 3);

        let adv = layout.metrics().advance_bounds();
        let ink = layout.metrics().ink_bounds();
        assert!(ink.origin.x.0 < 0.0);
        assert!(ink.max_x() > adv.width.0);
        assert!(ink.size.width.0 > adv.width.0);

        let mut rects = Vec::new();
        layout
            .selection_rects(TextRange::new(2, 9), &mut rects)
            .unwrap();
        assert_eq!(rects.len(), 2);

        let hit = layout.hit_test_point(Point::new(Px(4.0), Px(28.0)));
        assert_eq!(hit.line_index, 1);
    }
}
