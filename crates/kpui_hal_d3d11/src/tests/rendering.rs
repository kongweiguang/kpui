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

/// Confirms borderless and bordered rounded AA corners match disjoint scalar coverage algebra.
#[test]
fn warp_rounded_edge_coverage_matches_scalar_disjoint_formula() {
    let mut target = D3D11HeadlessTarget::new(16, 16).unwrap();
    assert!(target.is_warp());

    let mut borderless = QuadInstance::solid_rect(
        [0.0, 0.0, 16.0, 16.0],
        Color::from_rgba8_unpremultiplied(200, 100, 50, 128),
    );
    borderless.corner_radii_q2 = [16; 4]; // 4.0 px radius
    borderless.border_widths_q2 = [0; 4];
    borderless.border_color = Color::TRANSPARENT.0;

    let plan = quad_plan(16, 16, Color::TRANSPARENT, vec![borderless]);
    let gpu = target.render(&plan).unwrap();
    let expected_fill = Color::from_rgba8_unpremultiplied(200, 100, 50, 128).to_rgba8_premul();
    let center = pixel(&gpu, 16, 8, 8);
    assert_eq!(center, expected_fill);

    // Along the rounded corner diagonal, the old lerp*outer formula squared coverage (0.25x instead of 0.5x).
    let mut checked_aa = 0_usize;
    for y in 0..4 {
        for x in 0..4 {
            let px = x as f32 + 0.5 - 8.0;
            let py = y as f32 + 0.5 - 8.0;
            let qx = px.abs() - 4.0;
            let qy = py.abs() - 4.0;
            let dist =
                qx.max(qy).min(0.0) + (qx.max(0.0).powi(2) + qy.max(0.0).powi(2)).sqrt() - 4.0;
            let outer = (0.5 - dist).clamp(0.0, 1.0);
            if outer > 0.05 && outer < 0.95 {
                let actual = pixel(&gpu, 16, x, y);
                let expected = [
                    (f32::from(expected_fill[0]) * outer).round() as u8,
                    (f32::from(expected_fill[1]) * outer).round() as u8,
                    (f32::from(expected_fill[2]) * outer).round() as u8,
                    (f32::from(expected_fill[3]) * outer).round() as u8,
                ];
                for ch in 0..4 {
                    assert!(
                        actual[ch].abs_diff(expected[ch]) <= 2,
                        "borderless AA mismatch at ({x},{y}) ch={ch}: actual={actual:?} expected={expected:?} outer={outer}"
                    );
                }
                checked_aa += 1;
            }
        }
    }
    assert!(
        checked_aa > 0,
        "expected at least one rounded corner AA pixel"
    );

    let mut bordered = QuadInstance::solid_rect([0.0, 0.0, 16.0, 16.0], opaque(255, 0, 0));
    bordered.corner_radii_q2 = [16; 4];
    bordered.border_widths_q2 = [8; 4]; // 2.0 px border
    bordered.border_color = opaque(0, 255, 0).0;
    let bordered_plan = quad_plan(16, 16, Color::TRANSPARENT, vec![bordered]);
    let bordered_gpu = target.render(&bordered_plan).unwrap();
    assert_eq!(pixel(&bordered_gpu, 16, 8, 8), [255, 0, 0, 255]);
    assert_eq!(pixel(&bordered_gpu, 16, 0, 8), [0, 255, 0, 255]);
}
