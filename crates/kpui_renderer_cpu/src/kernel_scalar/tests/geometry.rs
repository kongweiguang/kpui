// @author kongweiguang

//! Rounded geometry and nested clipping regression tests.

use super::*;
use crate::RgbaBuffer;
use kpui_scene::{DrawSegment, ExecutableClipRecord, TransformRecord};
use kpui_types::{Affine2D, TransformId};

/// Confirms the inherited rounded prefix clips an isolated overlapping pair exactly once.
#[test]
fn isolated_layer_rounded_prefix_has_exact_half_coverage() {
    let image = layered_overlapping_quads(1.0);
    let alpha = image.pixel(1, 0).unwrap().alpha();
    assert!(
        alpha.abs_diff(128) <= 1,
        "expected 0.50 coverage, got {alpha}"
    );
    assert!(
        alpha.abs_diff(191) > 20,
        "the 0.75 failure value must stay absent"
    );
}

/// Confirms the inherited rounded prefix and group opacity each apply once at the edge.
#[test]
fn isolated_layer_rounded_prefix_and_opacity_have_exact_quarter_coverage() {
    let image = layered_overlapping_quads(0.5);
    let alpha = image.pixel(1, 0).unwrap().alpha();
    assert!(
        alpha.abs_diff(64) <= 1,
        "expected 0.25 coverage, got {alpha}"
    );
    assert!(
        alpha.abs_diff(96) > 20,
        "the 0.375 failure value must stay absent"
    );
}

/// Confirms nested isolated layers apply each ancestor rounded prefix and opacity once.
#[test]
fn nested_layers_apply_rounded_prefixes_once() {
    let bounds = [0.0, 0.0, 8.0, 8.0];
    let radius = 2.0 + 1.5_f32.sqrt();
    let clip = |parent| {
        ExecutableClipRecord::new(bounds, [radius; 4], TransformId::IDENTITY, parent).unwrap()
    };
    let plan = frame(vec![
        RenderOp::PushClip(ClipId(1)),
        RenderOp::BeginLayer(LayerId(10)),
        RenderOp::PushClip(ClipId(2)),
        RenderOp::BeginLayer(LayerId(11)),
        RenderOp::Draw(PrimitiveRange { start: 0, count: 2 }),
        RenderOp::EndLayer(LayerId(11)),
        RenderOp::Composite(LayerId(11)),
        RenderOp::PopClip,
        RenderOp::EndLayer(LayerId(10)),
        RenderOp::Composite(LayerId(10)),
        RenderOp::PopClip,
    ])
    .with_quads(vec![
        QuadInstance::solid_rect(bounds, Color::WHITE),
        QuadInstance::solid_rect(bounds, Color::WHITE),
    ])
    .with_executable_clips(vec![clip(None), clip(None)])
    .with_layer_opacity(LayerId(10), 0.5)
    .with_layer_opacity(LayerId(11), 0.5);
    let image = render_scalar_reference(&plan).unwrap();
    let alpha = image.pixel(1, 0).unwrap().alpha();
    assert!(
        alpha.abs_diff(16) <= 1,
        "expected four single 0.50 factors, got {alpha}"
    );
}

/// Confirms a clip push left open inside a layer is rejected as a structured layer mismatch.
#[test]
fn layer_rejects_unpaired_clip_push() {
    let plan = frame(vec![
        RenderOp::BeginLayer(LayerId(12)),
        RenderOp::PushClip(ClipId::NONE),
        RenderOp::EndLayer(LayerId(12)),
    ]);
    assert_eq!(
        render_scalar_reference_detailed(&plan, &ScalarReferenceResources::new()),
        Err(ScalarRenderError::LayerStackMismatch),
    );
}

/// Confirms translation moves the quad's local geometry without changing its raster shape.
#[test]
fn translate_transform_matches_scalar_reference_pixels() {
    let record = TransformRecord::new(Affine2D::translation(2.0, 1.0)).unwrap();
    let image = transformed_quad(record);
    assert_eq!(image.pixel(3, 2), Some(Color::WHITE));
    assert_eq!(image.pixel(1, 1), Some(Color::TRANSPARENT));
}

/// Confirms axis-aligned scaling maps both bounds and pixel coverage into world coordinates.
#[test]
fn axis_aligned_scale_transform_matches_scalar_reference_pixels() {
    let record = TransformRecord::new(Affine2D::scale(2.0, 2.0)).unwrap();
    let image = transformed_quad(record);
    assert_eq!(image.pixel(3, 3), Some(Color::WHITE));
    assert_eq!(image.pixel(1, 1), Some(Color::TRANSPARENT));
}

fn layered_overlapping_quads(opacity: f32) -> RgbaBuffer {
    let bounds = [0.0, 0.0, 8.0, 8.0];
    let radius = 2.0 + 1.5_f32.sqrt();
    let clip = ClipRecord {
        bounds,
        corner_radii: [radius; 4],
    };
    let plan = frame(vec![
        RenderOp::PushClip(ClipId(1)),
        RenderOp::BeginLayer(LayerId(9)),
        RenderOp::Draw(PrimitiveRange { start: 0, count: 2 }),
        RenderOp::EndLayer(LayerId(9)),
        RenderOp::Composite(LayerId(9)),
        RenderOp::PopClip,
    ])
    .with_quads(vec![
        QuadInstance::solid_rect(bounds, Color::WHITE),
        QuadInstance::solid_rect(bounds, Color::WHITE),
    ])
    .with_clips(vec![DamageRect::new(0, 0, 8, 8)])
    .with_layer_opacity(LayerId(9), opacity);
    let records = [clip];
    let resources = ScalarReferenceResources::new().with_clip_records(&records);
    render_scalar_reference_detailed(&plan, &resources).unwrap()
}

fn transformed_quad(record: TransformRecord) -> RgbaBuffer {
    let quad = QuadInstance::solid_rect([1.0, 1.0, 2.0, 2.0], Color::WHITE);
    let plan = FramePlan::new(
        Size::new(DevicePx(10), DevicePx(10)),
        Color::TRANSPARENT,
        Revision(2),
    )
    .with_quads(vec![quad])
    .with_ops(vec![RenderOp::Draw(PrimitiveRange { start: 0, count: 1 })])
    .with_draw_streams(
        vec![stream(PrimitiveKind::Quad, 0)],
        vec![DrawSegment {
            transform_ids: vec![TransformId(1)],
            clip_ids: vec![ClipId::NONE],
        }],
    )
    .with_transform_records(vec![TransformRecord::default(), record]);
    render_scalar_reference(&plan).unwrap()
}

/// Rejects a general affine transform until its scalar edge derivatives are implemented.
#[test]
fn general_affine_transform_is_reported_as_unsupported() {
    let record =
        TransformRecord::new(Affine2D::from_coeffs([1.0, 0.25, 0.0, 1.0, 0.0, 0.0])).unwrap();
    let quad = QuadInstance::solid_rect([1.0, 1.0, 2.0, 2.0], Color::WHITE);
    let plan = FramePlan::new(
        Size::new(DevicePx(10), DevicePx(10)),
        Color::TRANSPARENT,
        Revision(3),
    )
    .with_quads(vec![quad])
    .with_ops(vec![RenderOp::Draw(PrimitiveRange { start: 0, count: 1 })])
    .with_draw_streams(
        vec![stream(PrimitiveKind::Quad, 0)],
        vec![DrawSegment {
            transform_ids: vec![TransformId(1)],
            clip_ids: vec![ClipId::NONE],
        }],
    )
    .with_transform_records(vec![TransformRecord::default(), record]);
    assert_eq!(
        render_scalar_reference(&plan),
        Err(RenderError::ExtensionFailed(
            "scalar reference does not support this render operation"
        ))
    );
}

/// Confirms rounded quad geometry remains available for normal non-layer rendering.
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
