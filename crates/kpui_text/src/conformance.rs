// @author kongweiguang

//! Shared behavior checks for native, portable, and downstream text backends.

use crate::{GlyphRasterRequest, ParagraphRequest, TextBackend, TextError, TextSpanStyle};
use kpui_types::{Px, Rect};

/// Checks hard breaks, grapheme metadata, caret reachability, and raster ink enclosure.
pub fn run_text_backend_conformance(backend: &dyn TextBackend) -> Result<(), TextError> {
    let cases = [
        ("", 1usize),
        ("a\n", 2),
        ("a\r\nb", 2),
        ("a\u{2028}b", 2),
        ("a\u{2029}b", 2),
    ];
    for (text, expected_lines) in cases {
        let request = ParagraphRequest::new(text, TextSpanStyle::new(Px(14.0)));
        let layout = backend.layout_paragraph(&request)?;
        if layout.lines().len() != expected_lines
            || layout.metrics().line_count() as usize != expected_lines
        {
            return Err(TextError::InvalidLayoutMetrics);
        }
        if layout.grapheme_boundaries().first().copied() != Some(0)
            || layout.grapheme_boundaries().last().copied() != Some(text.len() as u32)
            || layout.bidi_levels().len() + 1 != layout.grapheme_boundaries().len()
        {
            return Err(TextError::InvalidLayoutMetrics);
        }
        verify_caret_reachability(&layout)?;
        verify_raster_ink(backend, &layout)?;
    }
    Ok(())
}

/// Confirms first and last line boundaries can be addressed by public caret APIs.
fn verify_caret_reachability(layout: &crate::ParagraphLayout) -> Result<(), TextError> {
    let first = layout
        .lines()
        .first()
        .ok_or(TextError::InvalidLayoutMetrics)?;
    let last = layout
        .lines()
        .last()
        .ok_or(TextError::InvalidLayoutMetrics)?;
    let start = crate::CaretPosition::new(
        first.range.start,
        first.line_index,
        crate::CaretAffinity::Downstream,
    );
    let end = crate::CaretPosition::new(
        last.range.end,
        last.line_index,
        crate::CaretAffinity::Upstream,
    );
    layout.logical_to_visual_caret(start)?;
    layout.logical_to_visual_caret(end)?;
    Ok(())
}

/// Checks nonzero bitmap coverage against the paragraph's overhang-inclusive ink box.
fn verify_raster_ink(
    backend: &dyn TextBackend,
    layout: &crate::ParagraphLayout,
) -> Result<(), TextError> {
    let ink = layout.metrics().ink_bounds();
    let scale = layout.scale_factor().get() as f32;
    for run in layout.runs() {
        for glyph in run.glyphs() {
            let request =
                GlyphRasterRequest::new(glyph.cache_id, glyph.glyph_id, run.style().font_size())
                    .with_scale_factor(layout.scale_factor())
                    .with_italic(run.style().is_italic());
            let bitmap = backend.rasterize(&request)?;
            if !bitmap.coverage().iter().any(|coverage| *coverage != 0) {
                continue;
            }
            let left = glyph.x.0 + f32::from(bitmap.bearing_x_px()) / scale;
            let top = glyph.baseline_y.0 - f32::from(bitmap.bearing_y_px()) / scale;
            let pixel_rect = Rect::from_xywh(
                left,
                top,
                f32::from(bitmap.width_px()) / scale,
                f32::from(bitmap.height_px()) / scale,
            );
            if !contains(ink, pixel_rect) {
                return Err(TextError::InvalidLayoutMetrics);
            }
        }
    }
    Ok(())
}

/// Tests rectangle containment with a small float tolerance for scaled pixel edges.
fn contains(outer: Rect<Px>, inner: Rect<Px>) -> bool {
    let epsilon = 0.02;
    inner.origin.x.0 + epsilon >= outer.origin.x.0
        && inner.origin.y.0 + epsilon >= outer.origin.y.0
        && inner.max_x() <= outer.max_x() + epsilon
        && inner.max_y() <= outer.max_y() + epsilon
}
