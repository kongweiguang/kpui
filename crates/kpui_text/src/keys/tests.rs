// @author kongweiguang

//! Collision and shape-key regressions.

use super::*;
use crate::paragraph::TextSpanStyle;

/// Confirms the historical packed-field collision is removed by full key interning.
#[test]
fn glyph_registry_distinguishes_all_raster_dimensions() {
    let registry = GlyphKeyRegistry::default();
    let a = GlyphRasterKey::new(7, 65, 896).with_weight(400);
    let b = GlyphRasterKey::new(7, 64, 896).with_weight(402);
    assert_ne!(registry.intern(&a), registry.intern(&b));
    assert_eq!(registry.intern(&a), registry.intern(&a));
    assert_ne!(
        registry.intern(&a),
        registry.intern(&a.with_variation_hash(1))
    );
    assert_ne!(
        registry.intern(&a),
        registry.intern(&a.with_font_resource_revision(1))
    );
}

/// Confirms high resource generations remain distinct above the former 32-bit range.
#[test]
fn raster_key_keeps_full_u64_font_resource_generation() {
    let first = GlyphRasterKey::new(7, 65, 896).with_font_resource_revision(0x1_0000_0001);
    let second = GlyphRasterKey::new(7, 65, 896).with_font_resource_revision(0x2_0000_0001);
    let registry = GlyphKeyRegistry::default();
    assert_ne!(registry.intern(&first), registry.intern(&second));
    assert_eq!(first.font_resource_revision(), 0x1_0000_0001);
}

/// Confirms colors and source revision do not split geometry keys.
#[test]
fn paragraph_shape_key_omits_color_and_source_revision() {
    let left = ParagraphRequest::new("same", TextSpanStyle::new(Px(14.0)))
        .with_revision(kpui_types::Revision(1));
    let right = ParagraphRequest::new(
        "same",
        TextSpanStyle::new(Px(14.0)).with_color(kpui_types::Color::WHITE),
    )
    .with_revision(kpui_types::Revision(2));
    assert_eq!(
        ParagraphShapeKey::from_request(&left).ok(),
        ParagraphShapeKey::from_request(&right).ok()
    );
}
