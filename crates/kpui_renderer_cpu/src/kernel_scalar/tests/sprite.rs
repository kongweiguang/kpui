// @author kongweiguang

//! Premultiplied sprite source-over regression test.

use super::*;

/// Checks exact premultiplied sprite bytes and source-over behavior over a transparent target.
#[test]
fn premultiplied_color_sprite_matches_golden_pixel() {
    let asset = AssetId(7);
    let sprite = ScalarSpriteRgba8::new(1, 1, &[40, 20, 10, 128]).unwrap();
    let retained = RetainedSprite {
        asset,
        bounds: [0.0, 0.0, 1.0, 1.0],
        tint: Color::WHITE,
        transform: kpui_types::TransformId::IDENTITY,
        clip: ClipId::NONE,
        flags: 0,
        blend_mode: kpui_scene::BlendMode::SrcOver,
    };
    let plan = frame(Vec::new())
        .with_retained_sprites(vec![retained])
        .with_draw_streams(vec![stream(PrimitiveKind::ColorSprite, 0)], Vec::new());
    let mut sprites = HashMap::new();
    sprites.insert(asset, sprite);
    let resources = ScalarReferenceResources::new().with_sprites(&sprites);
    let image = render_scalar_reference_detailed(&plan, &resources).unwrap();
    assert_eq!(
        image.pixel(0, 0).unwrap().to_rgba8_premul(),
        [40, 20, 10, 128]
    );
}
