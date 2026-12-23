// @author kongweiguang

//! Grayscale and ClearType glyph coverage regression tests.

use super::*;

/// Checks grayscale stem adjustment and opaque ClearType's channel-specific alpha lock.
#[test]
fn mono_and_cleartype_glyphs_use_the_shared_coverage_pipeline() {
    let mono_id = GlyphCacheId::new(11).unwrap();
    let mono_bitmap = GlyphBitmap::new(1, 1, 0, 1, vec![64]).unwrap();
    let mono = RetainedGlyph {
        glyph: mono_id,
        x: 0.0,
        y: 1.0,
        color: Color::WHITE,
        transform: kpui_types::TransformId::IDENTITY,
        clip: ClipId::NONE,
        flags: 0,
    };
    let mono_plan = frame(Vec::new())
        .with_retained_glyphs(vec![mono])
        .with_draw_streams(vec![stream(PrimitiveKind::MonoGlyph, 0)], Vec::new());
    let mut glyphs = HashMap::new();
    glyphs.insert(mono_id, mono_bitmap);
    let mono_resources = ScalarReferenceResources::new().with_glyphs(&glyphs);
    let mono_image = render_scalar_reference_detailed(&mono_plan, &mono_resources).unwrap();
    assert_eq!(
        mono_image.pixel(0, 0).unwrap().to_rgba8_premul(),
        [58, 58, 58, 58]
    );

    let clear_id = GlyphCacheId::new(12).unwrap();
    let clear_bitmap = GlyphBitmap::new_cleartype(1, 1, 0, 1, vec![255, 0, 128]).unwrap();
    let clear_glyph = RetainedGlyph {
        glyph: clear_id,
        ..mono
    };
    let clear_plan = FramePlan::new(
        Size::new(DevicePx(24), DevicePx(12)),
        Color::BLACK,
        Revision(2),
    )
    .with_retained_glyphs(vec![clear_glyph])
    .with_draw_streams(vec![stream(PrimitiveKind::ClearTypeGlyph, 0)], Vec::new());
    let mut clear_glyphs = HashMap::new();
    clear_glyphs.insert(clear_id, clear_bitmap);
    let clear_resources = ScalarReferenceResources::new().with_glyphs(&clear_glyphs);
    let clear_image = render_scalar_reference_detailed(&clear_plan, &clear_resources).unwrap();
    assert_eq!(
        clear_image.pixel(0, 0).unwrap().to_rgba8_premul(),
        [255, 0, 128, 255]
    );
}

/// Checks automatic grayscale fallback when ClearType is rendered into a translucent layer.
#[test]
fn cleartype_falls_back_to_mono_inside_a_transparent_layer() {
    let id = GlyphCacheId::new(13).unwrap();
    let glyph = RetainedGlyph {
        glyph: id,
        x: 0.0,
        y: 1.0,
        color: Color::WHITE,
        transform: kpui_types::TransformId::IDENTITY,
        clip: ClipId::NONE,
        flags: 1,
    };
    let plan = FramePlan::new(
        Size::new(DevicePx(24), DevicePx(12)),
        Color::BLACK,
        Revision(3),
    )
    .with_retained_glyphs(vec![glyph])
    .with_layer_opacity(LayerId(4), 1.0)
    .with_ops(vec![
        RenderOp::BeginLayer(LayerId(4)),
        RenderOp::EndLayer(LayerId(4)),
        RenderOp::Composite(LayerId(4)),
    ])
    .with_draw_streams(vec![stream(PrimitiveKind::ClearTypeGlyph, 1)], Vec::new());
    let mut glyphs = HashMap::new();
    glyphs.insert(
        id,
        GlyphBitmap::new_cleartype(1, 1, 0, 1, vec![255, 0, 0]).unwrap(),
    );
    let resources = ScalarReferenceResources::new().with_glyphs(&glyphs);
    let image = render_scalar_reference_detailed(&plan, &resources).unwrap();
    let output = image.pixel(0, 0).unwrap().to_rgba8_premul();
    assert_eq!(output[0], output[1]);
    assert_eq!(output[1], output[2]);
    assert_eq!(output[3], 255);
}
