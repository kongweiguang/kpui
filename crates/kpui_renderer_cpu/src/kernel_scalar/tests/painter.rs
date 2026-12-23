// @author kongweiguang

//! Painter-order and typed-stream sequence regression tests.

use super::*;

/// Confirms legacy painter order, source-over alpha, and isolated group opacity.
#[test]
fn painter_order_alpha_and_group_opacity_are_preserved() {
    let red = Color::from_rgba8_unpremultiplied(255, 0, 0, 255);
    let half_blue = Color::from_rgba8_unpremultiplied(0, 0, 200, 128);
    let quads = vec![
        QuadInstance::solid_rect([0.0, 0.0, 10.0, 10.0], red),
        QuadInstance::solid_rect([4.0, 4.0, 8.0, 8.0], half_blue),
        QuadInstance::solid_rect([10.0, 0.0, 6.0, 6.0], Color::WHITE),
        QuadInstance::solid_rect([12.0, 2.0, 4.0, 4.0], Color::WHITE),
    ];
    let plan = FramePlan::new(
        Size::new(DevicePx(24), DevicePx(12)),
        Color::BLACK,
        Revision(1),
    )
    .with_quads(quads)
    .with_layer_opacity(LayerId(1), 0.5)
    .with_ops(vec![
        RenderOp::Draw(PrimitiveRange { start: 0, count: 2 }),
        RenderOp::Barrier,
        RenderOp::BeginLayer(LayerId(1)),
        RenderOp::Draw(PrimitiveRange { start: 2, count: 2 }),
        RenderOp::EndLayer(LayerId(1)),
        RenderOp::Composite(LayerId(1)),
    ]);

    let image = render_scalar_reference(&plan).unwrap();
    assert_eq!(image.pixel(1, 1), Some(red));
    assert_eq!(
        image.pixel(5, 5).unwrap().to_rgba8_premul(),
        [127, 0, 100, 255]
    );
    assert_eq!(image.pixel(13, 3), image.pixel(10, 1));
    let group = image.pixel(13, 3).unwrap().to_rgba8_premul();
    assert!((127..=128).contains(&group[0]));
    assert_eq!(group[3], 255);
}

/// Confirms multiple typed streams at one operation index obey their explicit sequence values.
#[test]
fn typed_streams_keep_painter_order_at_shared_operation_index() {
    let id = GlyphCacheId::new(21).unwrap();
    let glyph = RetainedGlyph {
        glyph: id,
        x: 0.0,
        y: 1.0,
        color: Color::from_rgba8_unpremultiplied(0, 0, 255, 255),
        transform: kpui_types::TransformId::IDENTITY,
        clip: ClipId::NONE,
        flags: 0,
    };
    let quad = QuadInstance::solid_rect(
        [0.0, 0.0, 1.0, 1.0],
        Color::from_rgba8_unpremultiplied(255, 0, 0, 128),
    );
    let mut quad_stream = stream(PrimitiveKind::Quad, 0);
    quad_stream.sequence = 1;
    let mut glyph_stream = stream(PrimitiveKind::MonoGlyph, 0);
    glyph_stream.sequence = 0;
    let plan = FramePlan::new(
        Size::new(DevicePx(24), DevicePx(12)),
        Color::BLACK,
        Revision(4),
    )
    .with_quads(vec![quad])
    .with_retained_glyphs(vec![glyph])
    .with_ops(vec![RenderOp::Draw(PrimitiveRange { start: 0, count: 1 })])
    .with_draw_streams(vec![quad_stream, glyph_stream], Vec::new());
    let mut glyphs = HashMap::new();
    glyphs.insert(id, GlyphBitmap::new(1, 1, 0, 1, vec![255]).unwrap());
    let resources = ScalarReferenceResources::new().with_glyphs(&glyphs);
    let image = render_scalar_reference_detailed(&plan, &resources).unwrap();
    assert_eq!(
        image.pixel(0, 0).unwrap().to_rgba8_premul(),
        [128, 0, 127, 255]
    );
}
