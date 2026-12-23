// @author kongweiguang

use super::{frame_plan, one_range_plan, opaque, pixel_difference_count};
use crate::{
    D3D11HeadlessTarget, MICROSOFT_WARP_PCI_ID, cull_frame_plan_for_warp, is_warp_adapter,
};
use kpui_scene::{
    DamageRect, DrawSegment, DrawStream, GlyphInstance, LayerId, PrimitiveKind, PrimitiveRange,
    QuadInstance, RenderOp,
};
use kpui_types::{ClipId, TransformId};

/// Verifies WARP detection from the software flag and the standard Microsoft PCI ID.
#[test]
fn warp_adapter_detection_accepts_software_flag_and_microsoft_pci_id() {
    assert!(is_warp_adapter(
        MICROSOFT_WARP_PCI_ID.0,
        MICROSOFT_WARP_PCI_ID.1,
        false
    ));
    assert!(is_warp_adapter(0, 0, true));
    assert!(!is_warp_adapter(0, 0, false));
}

/// Verifies a later opaque quad cannot cull across painter-order barriers.
#[test]
fn hard_barrier_prevents_occluder_culling_across_regions() {
    let covered = QuadInstance::solid_rect([40.0, 40.0, 60.0, 60.0], opaque(255, 0, 0));
    let occluder = QuadInstance::solid_rect([8.0, 8.0, 112.0, 112.0], opaque(0, 0, 255));
    let plan = frame_plan(
        128,
        128,
        vec![covered, occluder],
        vec![
            RenderOp::Draw(PrimitiveRange { start: 0, count: 1 }),
            RenderOp::Barrier,
            RenderOp::BeginLayer(LayerId(1)),
            RenderOp::Draw(PrimitiveRange { start: 1, count: 1 }),
        ],
    );
    let culled = cull_frame_plan_for_warp(&plan);
    assert_eq!(culled.stats().culled_quads(), 0);
    assert_eq!(culled.plan(), &plan);
}

/// Verifies a clipped occluder is restricted to its mapped physical clip rectangle.
#[test]
fn clipped_occluder_core_is_intersected_with_its_known_clip() {
    let outside = QuadInstance::solid_rect([90.0, 10.0, 110.0, 30.0], opaque(255, 0, 0));
    let inside = QuadInstance::solid_rect([10.0, 10.0, 30.0, 30.0], opaque(0, 255, 0));
    let mut panel = QuadInstance::solid_rect([0.0, 0.0, 120.0, 80.0], opaque(0, 0, 255));
    panel.xform_and_clip = 1 << 16;
    let plan = one_range_plan(128, 96, vec![outside, inside, panel])
        .with_clips(vec![DamageRect::new(0, 0, 80, 80)])
        .with_draw_streams(
            Vec::new(),
            vec![DrawSegment {
                transform_ids: vec![TransformId::IDENTITY],
                clip_ids: vec![ClipId::NONE, ClipId(1)],
            }],
        );
    let culled = cull_frame_plan_for_warp(&plan);
    assert_eq!(culled.stats().culled_quads(), 1);
    assert_eq!(culled.plan().quads().len(), 2);
}

/// Verifies non-identity transforms cannot be treated as conservative raw bounds.
#[test]
fn transformed_quads_are_not_culled_from_untransformed_bounds() {
    let mut covered = QuadInstance::solid_rect([40.0, 40.0, 60.0, 60.0], opaque(255, 0, 0));
    covered.xform_and_clip = 1;
    let panel = QuadInstance::solid_rect([8.0, 8.0, 112.0, 112.0], opaque(0, 0, 255));
    let culled = cull_frame_plan_for_warp(&one_range_plan(128, 128, vec![covered, panel]));
    assert_eq!(culled.stats().culled_quads(), 0);
}

/// Verifies glyph streams prevent culling within their operation region.
#[test]
fn interleaved_glyph_stream_disables_region_culling() {
    let under = QuadInstance::solid_rect([40.0, 40.0, 60.0, 60.0], opaque(255, 0, 0));
    let panel = QuadInstance::solid_rect([8.0, 8.0, 112.0, 112.0], opaque(0, 0, 255));
    let glyph = GlyphInstance {
        pos: [44.0, 44.0],
        size: [8, 8],
        atlas_uv: [0, 0],
        color: opaque(255, 255, 255).0,
        atlas_page_and_flags: 0,
        xform_and_clip: 0,
        reserved: 0,
    };
    let plan = one_range_plan(128, 128, vec![under, panel])
        .with_glyph_instances(vec![glyph])
        .with_draw_streams(
            vec![DrawStream {
                kind: PrimitiveKind::MonoGlyph,
                range: PrimitiveRange { start: 0, count: 1 },
                segment: 0,
                op_index: 0,
                sequence: 0,
            }],
            Vec::new(),
        );
    let culled = cull_frame_plan_for_warp(&plan);
    assert_eq!(culled.stats().culled_quads(), 0);
}

/// Verifies an implicit legacy draw keeps its typed quad-stream ordering unchanged.
#[test]
fn implicit_quad_stream_disables_culling() {
    let under = QuadInstance::solid_rect([40.0, 40.0, 60.0, 60.0], opaque(255, 0, 0));
    let panel = QuadInstance::solid_rect([8.0, 8.0, 112.0, 112.0], opaque(0, 0, 255));
    let plan = one_range_plan(128, 128, vec![under, panel])
        .with_ops(Vec::new())
        .with_draw_streams(
            vec![DrawStream {
                kind: PrimitiveKind::Quad,
                range: PrimitiveRange { start: 0, count: 2 },
                segment: 0,
                op_index: 0,
                sequence: 0,
            }],
            Vec::new(),
        );
    let culled = cull_frame_plan_for_warp(&plan);
    assert_eq!(culled.stats().culled_quads(), 0);
    assert_eq!(culled.plan(), &plan);
}

/// Verifies rounded-corner pixels stay visible and optimized WARP output is identical.
#[cfg(windows)]
#[test]
fn rounded_corner_nearby_quad_is_not_culled_and_warp_pixels_match() {
    let mut panel = QuadInstance::solid_rect([10.0, 10.0, 210.0, 210.0], opaque(20, 40, 80));
    panel.corner_radii_q2 = [240; 4];
    let tucked = QuadInstance::solid_rect([14.0, 14.0, 28.0, 28.0], opaque(255, 40, 20));
    let plan = one_range_plan(224, 224, vec![tucked, panel]);
    let culled = cull_frame_plan_for_warp(&plan);
    assert_eq!(culled.stats().culled_quads(), 0);

    let mut full_target =
        D3D11HeadlessTarget::new(224, 224).expect("forced WARP target initializes");
    let mut culled_target =
        D3D11HeadlessTarget::new(224, 224).expect("second WARP target initializes");
    assert!(full_target.is_warp() && culled_target.is_warp());
    let full = full_target
        .render(&plan)
        .expect("reference WARP render succeeds");
    let optimized = culled_target
        .render(culled.plan())
        .expect("culled WARP render succeeds");
    assert_eq!(pixel_difference_count(&full, &optimized), 0);
}

/// Verifies 500 buried quads are culled without changing any WARP output pixel.
#[cfg(windows)]
#[test]
fn square_opaque_panel_culls_500_quads_with_exact_warp_parity() {
    let mut quads = Vec::with_capacity(501);
    for index in 0..500_u32 {
        let channel = u8::try_from(index % 255).expect("test channel fits u8");
        quads.push(QuadInstance::solid_rect(
            [40.0, 40.0, 216.0, 152.0],
            opaque(channel, 90, 140),
        ));
    }
    quads.push(QuadInstance::solid_rect(
        [16.0, 16.0, 240.0, 176.0],
        opaque(35, 55, 75),
    ));
    let plan = one_range_plan(256, 192, quads);
    let culled = cull_frame_plan_for_warp(&plan);
    assert!(culled.stats().culled_quads() >= 400);

    let mut full_target =
        D3D11HeadlessTarget::new(256, 192).expect("forced WARP target initializes");
    let mut culled_target =
        D3D11HeadlessTarget::new(256, 192).expect("second WARP target initializes");
    assert!(full_target.is_warp() && culled_target.is_warp());
    let full = full_target
        .render(&plan)
        .expect("reference WARP render succeeds");
    let optimized = culled_target
        .render(culled.plan())
        .expect("culled WARP render succeeds");
    assert_eq!(pixel_difference_count(&full, &optimized), 0);
}
