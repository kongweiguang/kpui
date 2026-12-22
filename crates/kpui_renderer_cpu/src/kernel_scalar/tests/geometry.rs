// @author kongweiguang

//! Rounded geometry and nested clipping regression tests.

use super::*;

/// Checks per-corner SDF antialiasing, all four border widths, and vertical gradient direction.
#[test]
fn rounded_quad_border_and_vertical_gradient_match_reference_pixels() {
    let mut rounded = QuadInstance::solid_rect(
        [0.0, 0.0, 8.0, 8.0],
        Color::from_rgba8_unpremultiplied(0, 200, 0, 255),
    );
    rounded.corner_radii_q2 = [8; 4];
    rounded.border_widths_q2 = [4; 4];
    rounded.border_color = Color::from_rgba8_unpremultiplied(240, 0, 0, 255).0;

    let mut gradient = QuadInstance::solid_rect(
        [9.0, 0.0, 4.0, 4.0],
        Color::from_rgba8_unpremultiplied(255, 0, 0, 255),
    );
    gradient.bg_color_b = Color::from_rgba8_unpremultiplied(0, 0, 255, 255).0;

    let mut sided = QuadInstance::solid_rect(
        [16.0, 0.0, 8.0, 8.0],
        Color::from_rgba8_unpremultiplied(255, 255, 255, 255),
    );
    sided.border_widths_q2 = [4, 8, 4, 0];
    sided.border_color = Color::from_rgba8_unpremultiplied(255, 0, 0, 255).0;

    let plan = frame(vec![RenderOp::Draw(PrimitiveRange { start: 0, count: 3 })])
        .with_quads(vec![rounded, gradient, sided]);
    let image = render_scalar_reference(&plan).unwrap();
    let corner = image.pixel(0, 0).unwrap().to_rgba8_premul();
    assert!(corner[3] > 0 && corner[3] < 255);
    assert_eq!(
        image.pixel(3, 3).unwrap(),
        Color::from_rgba8_unpremultiplied(0, 200, 0, 255)
    );
    assert_eq!(
        image.pixel(4, 0).unwrap(),
        Color::from_rgba8_unpremultiplied(240, 0, 0, 255)
    );
    assert_eq!(
        image.pixel(23, 3).unwrap(),
        Color::from_rgba8_unpremultiplied(255, 0, 0, 255)
    );
    assert_eq!(
        image.pixel(20, 7).unwrap(),
        Color::from_rgba8_unpremultiplied(255, 0, 0, 255)
    );
    assert_eq!(image.pixel(16, 3).unwrap(), Color::WHITE);
    assert!(
        image.pixel(10, 0).unwrap().to_rgba8_premul()[0]
            > image.pixel(10, 0).unwrap().to_rgba8_premul()[2]
    );
    assert!(
        image.pixel(10, 3).unwrap().to_rgba8_premul()[2]
            > image.pixel(10, 3).unwrap().to_rgba8_premul()[0]
    );
}

/// Confirms nested integer and rounded clips intersect without leaking the rounded corner.
#[test]
fn nested_axis_and_rounded_clip_masks_intersect() {
    let white = QuadInstance::solid_rect([0.0, 0.0, 8.0, 8.0], Color::WHITE);
    let plan = frame(vec![
        RenderOp::PushClip(ClipId(1)),
        RenderOp::PushClip(ClipId(2)),
        RenderOp::Draw(PrimitiveRange { start: 0, count: 1 }),
        RenderOp::PopClip,
        RenderOp::PopClip,
    ])
    .with_quads(vec![white])
    .with_clips(vec![
        DamageRect::new(0, 0, 6, 6),
        DamageRect::new(0, 0, 4, 6),
    ]);
    let rounded = [ClipRecord {
        bounds: [0.0, 0.0, 6.0, 6.0],
        corner_radii: [3.0; 4],
    }];
    let resources = ScalarReferenceResources::new().with_clip_records(&rounded);
    let image = render_scalar_reference_detailed(&plan, &resources).unwrap();
    assert!(image.pixel(0, 0).unwrap().alpha() < 255);
    assert_eq!(image.pixel(3, 2), Some(Color::WHITE));
    assert_eq!(image.pixel(4, 2), Some(Color::TRANSPARENT));
}

/// Confirms a rounded clip spanning an isolated layer is applied only once at an antialiased edge.
#[test]
fn rounded_clip_is_not_applied_twice_around_an_isolated_layer() {
    let quad = QuadInstance::solid_rect([0.0, 0.0, 6.0, 6.0], Color::WHITE);
    let clips = vec![DamageRect::new(0, 0, 6, 6)];
    let records = [ClipRecord {
        bounds: [0.0, 0.0, 6.0, 6.0],
        corner_radii: [3.0; 4],
    }];
    let resources = ScalarReferenceResources::new().with_clip_records(&records);
    let direct = frame(vec![
        RenderOp::PushClip(ClipId(1)),
        RenderOp::Draw(PrimitiveRange { start: 0, count: 1 }),
        RenderOp::PopClip,
    ])
    .with_quads(vec![quad])
    .with_clips(clips.clone());
    let layered = frame(vec![
        RenderOp::PushClip(ClipId(1)),
        RenderOp::BeginLayer(LayerId(8)),
        RenderOp::Draw(PrimitiveRange { start: 0, count: 1 }),
        RenderOp::EndLayer(LayerId(8)),
        RenderOp::Composite(LayerId(8)),
        RenderOp::PopClip,
    ])
    .with_quads(vec![quad])
    .with_clips(clips)
    .with_layer_opacity(LayerId(8), 1.0);
    let direct_image = render_scalar_reference_detailed(&direct, &resources).unwrap();
    let layered_image = render_scalar_reference_detailed(&layered, &resources).unwrap();
    assert_eq!(layered_image.pixel(1, 0), direct_image.pixel(1, 0));
}
