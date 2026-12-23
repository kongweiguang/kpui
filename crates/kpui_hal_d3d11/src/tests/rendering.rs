// @author kongweiguang

//! WARP-backed shader, group-composite, damage, and atlas readback regressions.

use crate::D3D11HeadlessTarget;
use kpui_scene::{
    BufferAgeRing, DamageRect, DrawStream, FramePlan, GlyphInstance, LayerId, PrimitiveKind,
    PrimitiveRange, QuadInstance, RenderOp,
};
use kpui_types::{Color, DevicePx, Revision, Size};

/// Constructs one premultiplied opaque sRGB test color.
fn opaque(red: u8, green: u8, blue: u8) -> Color {
    Color::from_rgba8_premul(red, green, blue, 255)
}

/// Builds a frame plan with a concrete quad list and legacy painter-order draw ops.
fn quad_plan(width: i32, height: i32, clear: Color, quads: Vec<QuadInstance>) -> FramePlan {
    let count = u32::try_from(quads.len()).unwrap_or(u32::MAX);
    let ops = (0..count)
        .map(|index| {
            RenderOp::Draw(PrimitiveRange {
                start: index,
                count: 1,
            })
        })
        .collect();
    FramePlan::new(
        Size::new(DevicePx(width), DevicePx(height)),
        clear,
        Revision(1),
    )
    .with_quads(quads)
    .with_ops(ops)
}

/// Reads one RGBA8 pixel from a tightly packed offscreen target.
fn pixel(bytes: &[u8], width: usize, x: usize, y: usize) -> [u8; 4] {
    let start = (y * width + x) * 4;
    [
        bytes[start],
        bytes[start + 1],
        bytes[start + 2],
        bytes[start + 3],
    ]
}

/// Confirms real WARP output for a solid rect, rounded SDF, four borders, vertical gradient, and clear pixels.
#[test]
fn warp_offscreen_reads_solid_rounded_border_gradient_and_corner_coverage() {
    let mut target = D3D11HeadlessTarget::new(32, 32).unwrap();
    assert!(target.is_warp());
    let solid = QuadInstance::solid_rect([2.0, 2.0, 8.0, 8.0], opaque(40, 80, 120));
    let mut rounded = QuadInstance::solid_rect([10.0, 4.0, 30.0, 28.0], opaque(255, 0, 0));
    rounded.corner_radii_q2 = [16; 4];
    rounded.border_widths_q2 = [8; 4];
    rounded.bg_color_a = opaque(255, 0, 0).0;
    rounded.bg_color_b = opaque(0, 0, 255).0;
    rounded.border_color = opaque(0, 255, 0).0;
    let plan = quad_plan(32, 32, Color::TRANSPARENT, vec![solid, rounded]);
    let pixels = target.render(&plan).unwrap();

    assert_eq!(pixel(&pixels, 32, 4, 4), [40, 80, 120, 255]);
    let top = pixel(&pixels, 32, 20, 10);
    let bottom = pixel(&pixels, 32, 20, 22);
    assert!(top[0] > top[2], "top gradient should favor red: {top:?}");
    assert!(
        bottom[2] > bottom[0],
        "bottom gradient should favor blue: {bottom:?}"
    );
    let border = pixel(&pixels, 32, 10, 16);
    assert!(
        border[1] > border[0] && border[1] > border[2],
        "left border should be green: {border:?}"
    );
    let corner = pixel(&pixels, 32, 11, 4);
    assert!(
        corner[3] > 0 && corner[3] < 255,
        "rounded edge should have one-pixel AA: {corner:?}"
    );
    assert_eq!(pixel(&pixels, 32, 9, 3), [0, 0, 0, 0]);
}

/// Confirms isolated group opacity is applied once over an opaque black parent target.
#[test]
fn warp_group_opacity_half_keeps_overlapping_opaque_quads_at_half_coverage() {
    let mut target = D3D11HeadlessTarget::new(32, 32).unwrap();
    assert!(target.is_warp());
    let white = opaque(255, 255, 255);
    let quads = vec![
        QuadInstance::solid_rect([4.0, 4.0, 20.0, 20.0], white),
        QuadInstance::solid_rect([12.0, 12.0, 28.0, 28.0], white),
    ];
    let layer = LayerId(1);
    let plan = FramePlan::new(
        Size::new(DevicePx(32), DevicePx(32)),
        opaque(0, 0, 0),
        Revision(2),
    )
    .with_quads(quads)
    .with_layer_opacity(layer, 0.5)
    .with_ops(vec![
        RenderOp::BeginLayer(layer),
        RenderOp::Draw(PrimitiveRange { start: 0, count: 1 }),
        RenderOp::Draw(PrimitiveRange { start: 1, count: 1 }),
        RenderOp::EndLayer(layer),
        RenderOp::Composite(layer),
    ]);
    let pixels = target.render(&plan).unwrap();
    let single = pixel(&pixels, 32, 7, 7);
    let overlap = pixel(&pixels, 32, 15, 15);
    assert_eq!(single, overlap);
    assert_eq!(overlap[0], 128);
    assert_eq!(overlap[1], 128);
    assert_eq!(overlap[2], 128);
    assert_eq!(overlap[3], 255);
}

/// Confirms `BufferAgeRing` partial rectangle copies match a clean full-frame GPU render byte for byte.
#[test]
fn warp_partial_damage_copy_matches_full_frame_readback() {
    let mut partial_target = D3D11HeadlessTarget::new(24, 24).unwrap();
    let mut full_target = D3D11HeadlessTarget::new(24, 24).unwrap();
    assert!(partial_target.is_warp() && full_target.is_warp());
    let clear = opaque(0, 0, 0);
    let first_damage = [DamageRect::new(4, 4, 10, 10)];
    let first = quad_plan(
        24,
        24,
        clear,
        vec![QuadInstance::solid_rect(
            [4.0, 4.0, 10.0, 10.0],
            opaque(255, 0, 0),
        )],
    );
    let _ = partial_target.render(&first).unwrap();
    let _ = full_target.render(&first).unwrap();
    let mut history = BufferAgeRing::new();
    history.record_presented(&first_damage);

    let damage = [DamageRect::new(4, 4, 18, 10)];
    let second = quad_plan(
        24,
        24,
        clear,
        vec![QuadInstance::solid_rect(
            [12.0, 4.0, 18.0, 10.0],
            opaque(255, 0, 0),
        )],
    );
    let redraw = history.damage_for_age(2, &damage, 24, 24);
    assert!(matches!(redraw, kpui_scene::DamageSet::Partial(_)));
    let partial_pixels = partial_target.render_with_damage(&second, redraw).unwrap();
    let full_pixels = full_target.render(&second).unwrap();
    assert_eq!(partial_pixels, full_pixels);
    history.record_presented(&damage);
}

/// Confirms a newer atlas generation reuploads glyph pixels and ClearType leaves destination alpha untouched.
#[test]
fn warp_atlas_generation_refresh_and_cleartype_preserve_opaque_alpha() {
    let mut target = D3D11HeadlessTarget::new(8, 8).unwrap();
    assert!(target.is_warp());
    let glyph = GlyphInstance {
        pos: [2.0, 2.0],
        size: [2, 2],
        atlas_uv: [0, 0],
        color: opaque(255, 255, 255).0,
        atlas_page_and_flags: 0,
        xform_and_clip: 0,
        reserved: 0,
    };
    let mono_stream = DrawStream {
        kind: PrimitiveKind::MonoGlyph,
        range: PrimitiveRange { start: 0, count: 1 },
        segment: 0,
        op_index: 0,
        sequence: 0,
    };
    let mono_plan = FramePlan::new(
        Size::new(DevicePx(8), DevicePx(8)),
        Color::TRANSPARENT,
        Revision(3),
    )
    .with_glyph_instances(vec![glyph])
    .with_draw_streams(vec![mono_stream], Vec::new());
    target.upload_glyph_page(0, 1, 2, 2, &[0, 0, 0, 0]).unwrap();
    let blank = target.render(&mono_plan).unwrap();
    assert_eq!(pixel(&blank, 8, 2, 2)[3], 0);
    target
        .upload_glyph_page(0, 2, 2, 2, &[255, 255, 255, 255])
        .unwrap();
    let refreshed = target.render(&mono_plan).unwrap();
    assert_eq!(pixel(&refreshed, 8, 2, 2), [255, 255, 255, 255]);

    target.upload_glyph_page(1, 1, 3, 1, &[255, 0, 0]).unwrap();
    let cleartype = GlyphInstance {
        pos: [0.0, 0.0],
        size: [1, 1],
        atlas_uv: [0, 0],
        color: opaque(255, 255, 255).0,
        atlas_page_and_flags: 1,
        xform_and_clip: 0,
        reserved: 0,
    };
    let clear_stream = DrawStream {
        kind: PrimitiveKind::ClearTypeGlyph,
        range: PrimitiveRange { start: 0, count: 1 },
        segment: 0,
        op_index: 0,
        sequence: 0,
    };
    let opaque_plan = FramePlan::new(
        Size::new(DevicePx(8), DevicePx(8)),
        opaque(30, 40, 50),
        Revision(4),
    )
    .with_glyph_instances(vec![cleartype])
    .with_draw_streams(vec![clear_stream], Vec::new());
    let clear_pixels = target.render(&opaque_plan).unwrap();
    assert_eq!(pixel(&clear_pixels, 8, 0, 0)[3], 255);
}
