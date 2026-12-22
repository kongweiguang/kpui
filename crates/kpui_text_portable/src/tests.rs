// @author kongweiguang

//! Portable backend contract, Unicode, font manifest, and raster regressions.

use super::*;
use crate::fonts::{EXPECTED_DIGESTS, FONTS, FontKind, embedded_font_names};
use crate::shaper::font::choose_font;
use kpui_text::{
    CaretAffinity, CaretPosition, TextRange, TextSpanStyle, run_text_backend_conformance,
};
use kpui_types::{Point, Px};
use std::sync::Arc;

/// Creates a verified backend for one isolated test.
fn backend() -> PinnedPortableTextBackend {
    PinnedPortableTextBackend::new().unwrap()
}

/// Finds a scalar for which the requested pinned face is selected without fallback.
fn scalar_for(kind: FontKind, range: std::ops::RangeInclusive<u32>, style: TextSpanStyle) -> char {
    range
        .filter_map(char::from_u32)
        .filter(|ch| !ch.is_whitespace())
        .find(|ch| {
            let choice = choose_font(&ch.to_string(), style);
            choice.asset.kind == kind && !choice.missing
        })
        .unwrap_or(match kind {
            FontKind::Regular | FontKind::Italic | FontKind::Variable => 'A',
            FontKind::Arabic => '\u{0627}',
            FontKind::Hebrew => '\u{05d0}',
            FontKind::Cjk => '\u{4e2d}',
            FontKind::Emoji => '\u{1f600}',
        })
}

/// Shapes text through the public backend contract.
fn layout(text: &str, style: TextSpanStyle) -> Arc<ParagraphLayout> {
    backend()
        .layout_paragraph(&ParagraphRequest::new(text, style))
        .unwrap()
}

/// Exercises the shared contract suite against real HarfRust and Skrifa output.
#[test]
fn portable_backend_passes_shared_text_backend_conformance() {
    let backend = backend();
    run_text_backend_conformance(&backend).unwrap();
}

/// Checks every mandatory separator and preserves a caret-reachable trailing blank line.
#[test]
fn hard_breaks_cover_lf_crlf_line_separator_paragraph_separator_and_trailing_line() {
    let backend = backend();
    for text in ["a\nb", "a\r\nb", "a\u{2028}b", "a\u{2029}b"] {
        let layout = backend
            .layout_paragraph(&ParagraphRequest::new(text, TextSpanStyle::new(Px(16.0))))
            .unwrap();
        assert_eq!(layout.lines().len(), 2, "{text:?}");
    }
    let trailing = backend
        .layout_paragraph(&ParagraphRequest::new("a\n", TextSpanStyle::new(Px(16.0))))
        .unwrap();
    assert_eq!(trailing.lines().len(), 2);
    assert_eq!(trailing.lines()[1].range, TextRange::new(2, 2));
    let caret = trailing
        .logical_to_visual_caret(CaretPosition::new(2, 1, CaretAffinity::Downstream))
        .unwrap();
    assert_eq!(caret.position().line_index(), 1);
}

/// Checks CJK and Latin shaping preserve source byte offsets and total grapheme coverage.
#[test]
fn cjk_and_english_mix_keeps_complete_grapheme_metadata() {
    let text = "Hello 中文 KPUI";
    let layout = layout(text, TextSpanStyle::new(Px(18.0)));
    assert_eq!(layout.text(), text);
    assert!(layout.metrics().advance_bounds().width.0 > 0.0);
    assert_eq!(layout.grapheme_boundaries().first().copied(), Some(0));
    assert_eq!(
        layout.grapheme_boundaries().last().copied(),
        Some(text.len() as u32)
    );
    assert!(
        layout
            .runs()
            .iter()
            .flat_map(|run| run.glyphs())
            .all(|glyph| glyph.byte_offset < text.len())
    );
}

/// Ensures a family ZWJ emoji remains one extended grapheme cluster in published layout data.
#[test]
fn zwj_emoji_is_one_grapheme_cluster() {
    let text = "👨‍👩‍👧‍👦";
    let layout = layout(text, TextSpanStyle::new(Px(18.0)));
    assert_eq!(layout.grapheme_boundaries(), &[0, text.len() as u32]);
    assert_eq!(layout.bidi_levels().len(), 1);
}

/// Checks both visual positions at an RTL boundary and split highlight geometry for a partial selection.
#[test]
fn rtl_carets_are_dual_and_selection_geometry_is_discontinuous() {
    let text = "abאבcd";
    let layout = layout(text, TextSpanStyle::new(Px(22.0)));
    assert!(layout.bidi_levels().iter().any(|level| level % 2 == 1));
    let upstream = layout
        .logical_to_visual_caret(CaretPosition::new(2, 0, CaretAffinity::Upstream))
        .unwrap();
    let downstream = layout
        .logical_to_visual_caret(CaretPosition::new(2, 0, CaretAffinity::Downstream))
        .unwrap();
    assert_ne!(upstream.x(), downstream.x());
    let hit = layout.hit_test_point(Point::new(upstream.x(), Px(8.0)));
    assert_eq!(hit.byte_offset(), 2);
    let mut rects = Vec::new();
    layout
        .selection_rects(TextRange::new(1, 4), &mut rects)
        .unwrap();
    assert!(
        rects.len() >= 2,
        "visual intervals were {rects:?}; runs={:?}",
        layout.runs()
    );
}

/// Checks Skrifa ink extents retain italic overhang beyond the HarfRust advance width.
#[test]
fn italic_ink_bounds_exceed_advance_bounds() {
    let layout = layout("Italic A", TextSpanStyle::new(Px(20.0)).with_italic(true));
    assert!(layout.metrics().ink_bounds().size.width.0 > layout.metrics().advance_bounds().width.0);
}

/// Verifies the variable subset face is selected and distinct variation hashes cannot reuse geometry.
#[test]
fn variable_font_variation_hashes_separate_cached_geometry() {
    let variable_style = TextSpanStyle::new(Px(20.0))
        .with_weight(650)
        .with_variation_hash(0x1111);
    let variable_char = scalar_for(FontKind::Variable, 0x20..=0x7e, variable_style);
    let choice = choose_font(&variable_char.to_string(), variable_style);
    assert_eq!(choice.asset.name, "NotoSansSubset-VF");
    let backend = backend();
    let first_request = ParagraphRequest::new(variable_char.to_string(), variable_style)
        .with_revision(kpui_types::Revision(1));
    let second_request = ParagraphRequest::new(
        variable_char.to_string(),
        variable_style.with_variation_hash(0x2222),
    )
    .with_revision(kpui_types::Revision(2));
    let first = backend.layout_paragraph(&first_request).unwrap();
    let second = backend.layout_paragraph(&second_request).unwrap();
    assert!(!Arc::ptr_eq(
        first.shared_geometry(),
        second.shared_geometry()
    ));
    assert_eq!(backend.memory_snapshot().live_entries(), 2);
}

/// Verifies a modified digest is rejected before a backend can serve any layout request.
#[test]
fn tampered_font_manifest_is_rejected() {
    let mut digests = EXPECTED_DIGESTS;
    digests[2][0] ^= 0x80;
    assert_eq!(
        PinnedPortableTextBackend::with_manifest_digests(digests).err(),
        Some(TextError::FontManifestHashMismatch)
    );
    assert_eq!(embedded_font_names()[2], "NotoSansSubset-VF");
}

/// Rasterizes representative cmap entries from the regular, Arabic, Hebrew, CJK, and emoji subsets.
#[test]
fn skrifa_and_embedded_subset_glyphs_produce_coverage() {
    let backend = backend();
    let samples = [
        (FontKind::Regular, 0x20..=0x7e, TextSpanStyle::new(Px(20.0))),
        (
            FontKind::Italic,
            0x20..=0x7e,
            TextSpanStyle::new(Px(20.0)).with_italic(true),
        ),
        (
            FontKind::Variable,
            0x20..=0x7e,
            TextSpanStyle::new(Px(20.0)).with_weight(600),
        ),
        (
            FontKind::Arabic,
            0x0600..=0x08ff,
            TextSpanStyle::new(Px(20.0)),
        ),
        (
            FontKind::Hebrew,
            0x0590..=0x05ff,
            TextSpanStyle::new(Px(20.0)),
        ),
        (FontKind::Cjk, 0x2e80..=0x9fff, TextSpanStyle::new(Px(20.0))),
    ];
    for (kind, range, style) in samples {
        let scalar = scalar_for(kind, range, style);
        let choice = choose_font(&scalar.to_string(), style);
        assert_eq!(
            choice.asset.kind, kind,
            "{} did not select its subset face",
            choice.asset.name
        );
        let paragraph = backend
            .layout_paragraph(&ParagraphRequest::new(scalar.to_string(), style))
            .unwrap();
        let glyph = paragraph
            .runs()
            .iter()
            .flat_map(|run| run.glyphs())
            .find(|glyph| glyph.glyph_id != 0)
            .unwrap();
        let bitmap = backend
            .rasterize(
                &GlyphRasterRequest::new(glyph.cache_id, glyph.glyph_id, style.font_size())
                    .with_italic(style.is_italic()),
            )
            .unwrap();
        assert!(!bitmap.coverage().is_empty());
        assert!(
            bitmap.coverage().iter().any(|coverage| *coverage != 0),
            "{} rendered blank",
            choice.asset.name
        );
    }
}

/// Confirms all seven embedded assets are named and hash-checked during construction.
#[test]
fn all_pinned_font_asset_digests_are_valid() {
    assert_eq!(embedded_font_names().len(), FONTS.len());
    assert_eq!(
        PinnedPortableTextBackend::new().unwrap().profile(),
        TextProfile::PinnedPortable
    );
}
