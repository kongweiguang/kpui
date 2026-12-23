// @author kongweiguang

//! WARP readback checks for scissor stacks, analytic clips, transforms, and glyph mode guards.

use super::NativeHeadlessTarget;
use kpui_scene::{
    DrawSegment, DrawStream, ExecutableClipRecord, FramePlan, GlyphInstance, LayerId,
    PrimitiveKind, PrimitiveRange, QuadInstance, RenderOp, TransformRecord,
};
use kpui_types::{Affine2D, ClipId, Color, DevicePx, Revision, Size, TransformId};

const WIDTH: i32 = 32;
const HEIGHT: i32 = 32;

/// Creates one premultiplied opaque color for deterministic readback checks.
fn opaque(red: u8, green: u8, blue: u8) -> Color {
    Color::from_rgba8_premul(red, green, blue, 255)
}

/// Builds a typed quad plan whose instances use one frame-local transform segment.
fn transformed_quad_plan(matrix: [f32; 6], bounds: [f32; 4], color: Color) -> FramePlan {
    let transform = TransformRecord::new(Affine2D::from_coeffs(matrix))
        .expect("test transform must be finite and invertible");
    let mut quad = QuadInstance::solid_rect(bounds, color);
    quad.corner_radii_q2 = [8; 4];
    quad.border_widths_q2 = [4; 4];
    quad.border_color = opaque(20, 200, 60).0;
    quad.xform_and_clip = 1;
    let range = PrimitiveRange { start: 0, count: 1 };
    FramePlan::new(
        Size::new(DevicePx(WIDTH), DevicePx(HEIGHT)),
        Color::TRANSPARENT,
        Revision(10),
    )
    .with_quads(vec![quad])
    .with_transform_records(vec![TransformRecord::default(), transform])
    .with_ops(vec![RenderOp::Draw(range)])
    .with_draw_streams(
        vec![DrawStream {
            kind: PrimitiveKind::Quad,
            range,
            segment: 0,
            op_index: 0,
            sequence: 0,
        }],
        vec![DrawSegment {
            transform_ids: vec![TransformId::IDENTITY, TransformId(1)],
            clip_ids: vec![ClipId::NONE],
        }],
    )
}

/// Runs a readback through a forced software adapter and returns tightly packed pixels.
fn warp_readback(plan: &FramePlan) -> Vec<u8> {
    let mut target = NativeHeadlessTarget::new(WIDTH as u32, HEIGHT as u32, true)
        .expect("WARP target must be available on Windows");
    assert!(target.device.is_warp);
    target.render(plan).expect("valid test frame must render")
}

/// Reads one RGBA8 pixel from the D3D11 staging readback.
fn pixel(bytes: &[u8], x: usize, y: usize) -> [u8; 4] {
    let index = (y * WIDTH as usize + x) * 4;
    [
        bytes[index],
        bytes[index + 1],
        bytes[index + 2],
        bytes[index + 3],
    ]
}

/// Confirms exact translated and axis-aligned scaled coverage in the WARP target.
#[test]
fn warp_translate_and_axis_aligned_scale_transform_records() {
    let translated = transformed_quad_plan(
        [1.0, 0.0, 0.0, 1.0, 3.5, 2.25],
        [2.0, 3.0, 10.0, 11.0],
        opaque(200, 80, 40),
    );
    let translated_pixels = warp_readback(&translated);
    assert_eq!(pixel(&translated_pixels, 8, 8), [200, 80, 40, 255]);
    assert_eq!(pixel(&translated_pixels, 4, 4), [0, 0, 0, 0]);

    let scaled = transformed_quad_plan(
        [1.5, 0.0, 0.0, 1.25, 2.0, 1.0],
        [2.0, 2.0, 10.0, 10.0],
        opaque(200, 80, 40),
    );
    let scaled_pixels = warp_readback(&scaled);
    assert_eq!(pixel(&scaled_pixels, 8, 8), [200, 80, 40, 255]);
    assert_eq!(pixel(&scaled_pixels, 2, 2), [0, 0, 0, 0]);
}

/// Keeps rotation and shear gated until the GPU derivative path has a scalar-equivalent AA rule.
#[test]
fn warp_rejects_general_affine_transforms() {
    let plan = transformed_quad_plan(
        [0.9, 0.1, -0.1, 0.9, 4.0, 4.0],
        [2.0, 2.0, 14.0, 14.0],
        opaque(180, 80, 40),
    );
    let mut target = NativeHeadlessTarget::new(WIDTH as u32, HEIGHT as u32, true)
        .expect("WARP target must be available");
    assert!(target.device.is_warp);
    assert_eq!(target.render(&plan).err(), Some(0x8000_4001u32 as i32));
}

/// Executes nested integer and rounded clips through PushClip/PopClip and the SRV mask path.
#[test]
fn warp_nested_integer_scissor_and_rounded_clip_stack() {
    let quad = QuadInstance::solid_rect([0.0, 0.0, 32.0, 32.0], opaque(220, 100, 40));
    let range = PrimitiveRange { start: 0, count: 1 };
    let clips = vec![
        ExecutableClipRecord::new(
            [2.0, 3.0, 26.0, 24.0],
            [0.0; 4],
            TransformId::IDENTITY,
            None,
        )
        .expect("integer clip is valid"),
        ExecutableClipRecord::new(
            [4.25, 4.5, 23.5, 22.0],
            [5.0; 4],
            TransformId::IDENTITY,
            Some(ClipId(1)),
        )
        .expect("rounded child clip is valid"),
    ];
    let plan = FramePlan::new(
        Size::new(DevicePx(WIDTH), DevicePx(HEIGHT)),
        Color::TRANSPARENT,
        Revision(11),
    )
    .with_quads(vec![quad])
    .with_transform_records(vec![TransformRecord::default()])
    .with_executable_clips(clips)
    .with_ops(vec![
        RenderOp::PushClip(ClipId(1)),
        RenderOp::PushClip(ClipId(2)),
        RenderOp::Draw(range),
        RenderOp::PopClip,
        RenderOp::PopClip,
    ])
    .with_draw_streams(
        vec![DrawStream {
            kind: PrimitiveKind::Quad,
            range,
            segment: 0,
            op_index: 2,
            sequence: 0,
        }],
        vec![DrawSegment {
            transform_ids: vec![TransformId::IDENTITY],
            clip_ids: vec![ClipId::NONE],
        }],
    );
    let pixels = warp_readback(&plan);
    assert_eq!(pixel(&pixels, 16, 16), [220, 100, 40, 255]);
    assert_eq!(pixel(&pixels, 1, 16), [0, 0, 0, 0]);
    let edge = pixel(&pixels, 5, 5);
    assert!(
        edge[3] > 0 && edge[3] <= 5,
        "rounded edge coverage: {edge:?}"
    );
}

/// Confirms inherited rounded coverage is deferred to one layer composite with group opacity.
#[test]
fn warp_rounded_clip_layer_applies_half_and_quarter_coverage_once() {
    let layer = LayerId(9);
    let range = PrimitiveRange { start: 0, count: 2 };
    let clip = ExecutableClipRecord::new(
        [8.157, 8.157, 16.0, 16.0],
        [8.0; 4],
        TransformId::IDENTITY,
        None,
    )
    .expect("fractional rounded clip is valid");
    let plan = FramePlan::new(
        Size::new(DevicePx(WIDTH), DevicePx(HEIGHT)),
        opaque(0, 0, 0),
        Revision(12),
    )
    .with_quads(vec![
        QuadInstance::solid_rect([8.0, 8.0, 22.0, 22.0], opaque(255, 255, 255)),
        QuadInstance::solid_rect([10.0, 10.0, 26.0, 26.0], opaque(255, 255, 255)),
    ])
    .with_transform_records(vec![TransformRecord::default()])
    .with_executable_clips(vec![clip])
    .with_layer_opacity(layer, 0.5)
    .with_ops(vec![
        RenderOp::PushClip(ClipId(1)),
        RenderOp::BeginLayer(layer),
        RenderOp::Draw(range),
        RenderOp::EndLayer(layer),
        RenderOp::Composite(layer),
        RenderOp::PopClip,
    ])
    .with_draw_streams(
        vec![DrawStream {
            kind: PrimitiveKind::Quad,
            range,
            segment: 0,
            op_index: 2,
            sequence: 0,
        }],
        vec![DrawSegment {
            transform_ids: vec![TransformId::IDENTITY],
            clip_ids: vec![ClipId::NONE],
        }],
    );
    let pixels = warp_readback(&plan);
    assert_eq!(pixel(&pixels, 16, 16), [128, 128, 128, 255]);
    assert_eq!(pixel(&pixels, 10, 10), [64, 64, 64, 255]);
}

/// Rejects ClearType streams on translucent targets before the mono shader can sample their 3x atlas.
#[test]
fn warp_rejects_mono_fallback_for_cleartype_atlas_mode() {
    let mut target = NativeHeadlessTarget::new(8, 8, true).expect("WARP target must be available");
    assert!(target.device.is_warp);
    target
        .upload_glyph_page(3, 1, 3, 1, &[255, 128, 64])
        .expect("one-pixel ClearType triplet must fit the R8 page");
    let range = PrimitiveRange { start: 0, count: 1 };
    let glyph = GlyphInstance {
        pos: [1.0, 1.0],
        size: [1, 1],
        atlas_uv: [0, 0],
        color: opaque(255, 255, 255).0,
        atlas_page_and_flags: 3,
        xform_and_clip: 0,
        reserved: 0,
    };
    let plan = FramePlan::new(
        Size::new(DevicePx(8), DevicePx(8)),
        Color::from_rgba8_unpremultiplied(0, 0, 0, 128),
        Revision(13),
    )
    .with_glyph_instances(vec![glyph])
    .with_draw_streams(
        vec![DrawStream {
            kind: PrimitiveKind::ClearTypeGlyph,
            range,
            segment: 0,
            op_index: 0,
            sequence: 0,
        }],
        Vec::new(),
    );
    assert_eq!(
        target.render(&plan).err(),
        Some(super::tables::E_GLYPH_MODE_MISMATCH)
    );
}
