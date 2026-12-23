// @author kongweiguang

//! Differential parity and end-to-end regression coverage for the tiled renderer.

use std::collections::HashMap;

use kpui_scene::{
    ClipRecord, DamageRect, DrawStream, FramePlan, LayerId, PrimitiveKind, PrimitiveRange,
    QuadInstance, RenderOp, RetainedGlyph, RetainedSprite,
};
use kpui_text::GlyphBitmap;
use kpui_types::{AssetId, ClipId, Color, DevicePx, GlyphCacheId, Revision, Size, TransformId};

use crate::{
    CpuTileRenderer, ScalarReferenceResources, ScalarRenderError, ScalarSpriteRgba8, SimdIsa,
    detect_simd_isa, render_scalar_reference_detailed,
};

/// Creates a physical-pixel plan with a transparent or caller-supplied clear color.
fn plan(width: i32, height: i32, clear: Color) -> FramePlan {
    FramePlan::new(
        Size::new(DevicePx(width), DevicePx(height)),
        clear,
        Revision(1),
    )
}

/// Compares scalar-forced and runtime-selected tile output against the independent scalar oracle.
fn assert_parity(frame: &FramePlan, resources: &ScalarReferenceResources<'_>) {
    let expected = render_scalar_reference_detailed(frame, resources).unwrap();
    for isa in [SimdIsa::Scalar, detect_simd_isa()] {
        let mut renderer = CpuTileRenderer::with_test_isa(
            expected.width(),
            expected.height(),
            frame.clear_color(),
            isa,
        );
        let actual = renderer.render_frame(frame, resources).unwrap();
        assert_eq!(actual.width(), expected.width());
        assert_eq!(actual.height(), expected.height());
        for (index, (reference, rendered)) in
            expected.bytes().iter().zip(actual.bytes()).enumerate()
        {
            assert!(
                reference.abs_diff(*rendered) <= 1,
                "{isa:?} byte {index}: {reference} != {rendered}"
            );
        }
    }
}

/// Creates one legacy range that covers the full quad table.
fn draw_range(count: u32) -> RenderOp {
    RenderOp::Draw(PrimitiveRange { start: 0, count })
}

/// Checks a vector solid fill and translucent Porter-Duff span against the scalar renderer.
#[test]
fn integer_solid_and_src_over_tiles_match_scalar_reference() {
    let quads = vec![
        QuadInstance::solid_rect(
            [0.0, 0.0, 80.0, 64.0],
            Color::from_rgba8_unpremultiplied(20, 40, 80, 255),
        ),
        QuadInstance::solid_rect(
            [7.0, 8.0, 58.0, 42.0],
            Color::from_rgba8_unpremultiplied(240, 90, 10, 127),
        ),
    ];
    let frame = plan(80, 64, Color::BLACK)
        .with_quads(quads)
        .with_ops(vec![draw_range(2)]);
    assert_parity(&frame, &ScalarReferenceResources::new());
}

/// Checks rounded SDF coverage, border composition, and vertical color interpolation.
#[test]
fn rounded_border_gradient_matches_scalar_reference() {
    let mut quad = QuadInstance::solid_rect(
        [2.25, 1.5, 21.0, 17.0],
        Color::from_rgba8_unpremultiplied(40, 120, 210, 220),
    );
    quad.corner_radii_q2 = [20, 12, 18, 8];
    quad.border_widths_q2 = [4, 8, 4, 8];
    quad.bg_color_b = Color::from_rgba8_unpremultiplied(210, 30, 60, 180).0;
    quad.border_color = Color::from_rgba8_unpremultiplied(250, 240, 20, 230).0;
    let frame = plan(28, 22, Color::from_rgba8_unpremultiplied(10, 20, 30, 180))
        .with_quads(vec![quad])
        .with_ops(vec![draw_range(1)]);
    assert_parity(&frame, &ScalarReferenceResources::new());
}

/// Checks isolated group opacity where overlapping opaque children keep group alpha at one half.
#[test]
fn group_opacity_is_composited_once_for_overlapping_children() {
    let layer = LayerId(9);
    let frame = plan(24, 16, Color::TRANSPARENT)
        .with_quads(vec![
            QuadInstance::solid_rect([1.0, 1.0, 15.0, 12.0], Color::WHITE),
            QuadInstance::solid_rect([8.0, 4.0, 14.0, 10.0], Color::WHITE),
        ])
        .with_layer_opacity(layer, 0.5)
        .with_ops(vec![
            RenderOp::BeginLayer(layer),
            draw_range(2),
            RenderOp::EndLayer(layer),
            RenderOp::Composite(layer),
        ]);
    assert_parity(&frame, &ScalarReferenceResources::new());
    let expected =
        render_scalar_reference_detailed(&frame, &ScalarReferenceResources::new()).unwrap();
    let overlap = expected.pixel(10, 7).unwrap().to_rgba8_premul();
    assert!((127..=128).contains(&overlap[3]));
    assert!((127..=128).contains(&overlap[0]));
}

/// Checks nested rounded masks when one clip remains active across isolated-layer composition.
#[test]
fn nested_rounded_clips_spanning_layer_match_scalar_reference() {
    let layer = LayerId(3);
    let clips = [
        ClipRecord {
            bounds: [0.0, 0.0, 22.0, 18.0],
            corner_radii: [5.0; 4],
        },
        ClipRecord {
            bounds: [3.0, 2.0, 15.0, 12.0],
            corner_radii: [3.0, 4.0, 2.0, 5.0],
        },
    ];
    let frame = plan(24, 20, Color::BLACK)
        .with_clips(vec![
            DamageRect::new(0, 0, 22, 18),
            DamageRect::new(3, 2, 18, 14),
        ])
        .with_quads(vec![QuadInstance::solid_rect(
            [0.0, 0.0, 24.0, 20.0],
            Color::from_rgba8_unpremultiplied(80, 220, 120, 200),
        )])
        .with_layer_opacity(layer, 0.65)
        .with_ops(vec![
            RenderOp::PushClip(ClipId(1)),
            RenderOp::PushClip(ClipId(2)),
            RenderOp::BeginLayer(layer),
            draw_range(1),
            RenderOp::EndLayer(layer),
            RenderOp::Composite(layer),
            RenderOp::PopClip,
            RenderOp::PopClip,
        ]);
    let resources = ScalarReferenceResources::new().with_clip_records(&clips);
    assert_parity(&frame, &resources);
}

/// Checks grayscale glyph, opaque ClearType coverage, and color sprite resource streams.
#[test]
fn mono_cleartype_and_color_sprite_streams_match_scalar_reference() {
    let mono_id = GlyphCacheId::new(101).unwrap();
    let clear_id = GlyphCacheId::new(102).unwrap();
    let mono = RetainedGlyph {
        glyph: mono_id,
        x: 1.0,
        y: 5.0,
        color: Color::WHITE,
        transform: TransformId::IDENTITY,
        clip: ClipId::NONE,
        flags: 0,
    };
    let clear = RetainedGlyph {
        glyph: clear_id,
        x: 4.0,
        ..mono
    };
    let asset = AssetId(5);
    let sprite = RetainedSprite {
        asset,
        bounds: [7.0, 3.0, 2.0, 2.0],
        tint: Color::WHITE,
        transform: TransformId::IDENTITY,
        clip: ClipId::NONE,
        flags: 0,
        blend_mode: kpui_scene::BlendMode::SrcOver,
    };
    let streams = [
        DrawStream {
            kind: PrimitiveKind::MonoGlyph,
            range: PrimitiveRange { start: 0, count: 1 },
            segment: 0,
            op_index: 0,
            sequence: 0,
        },
        DrawStream {
            kind: PrimitiveKind::ClearTypeGlyph,
            range: PrimitiveRange { start: 1, count: 1 },
            segment: 0,
            op_index: 0,
            sequence: 1,
        },
        DrawStream {
            kind: PrimitiveKind::ColorSprite,
            range: PrimitiveRange { start: 0, count: 1 },
            segment: 0,
            op_index: 0,
            sequence: 2,
        },
    ];
    let frame = plan(12, 8, Color::BLACK)
        .with_retained_glyphs(vec![mono, clear])
        .with_retained_sprites(vec![sprite])
        .with_draw_streams(streams.to_vec(), Vec::new());
    let mut glyphs = HashMap::new();
    glyphs.insert(mono_id, GlyphBitmap::new(1, 1, 0, 1, vec![90]).unwrap());
    glyphs.insert(
        clear_id,
        GlyphBitmap::new_cleartype(1, 1, 0, 1, vec![255, 32, 128]).unwrap(),
    );
    let sprite_bytes = [40, 20, 10, 128, 20, 40, 60, 255, 5, 10, 15, 64, 0, 0, 0, 0];
    let mut sprites = HashMap::new();
    sprites.insert(asset, ScalarSpriteRgba8::new(2, 2, &sprite_bytes).unwrap());
    let resources = ScalarReferenceResources::new()
        .with_glyphs(&glyphs)
        .with_sprites(&sprites);
    assert_parity(&frame, &resources);
}

/// Checks a rounded opaque core removes covered work without changing the reference pixels.
#[test]
fn opaque_core_culling_is_observable_and_pixel_exact() {
    let frame = plan(64, 64, Color::BLACK)
        .with_quads(vec![
            QuadInstance::solid_rect([2.0, 2.0, 20.0, 20.0], Color::WHITE),
            {
                let mut cover = QuadInstance::solid_rect([-4.0, -4.0, 72.0, 72.0], Color::WHITE);
                cover.corner_radii_q2 = [8; 4];
                cover
            },
        ])
        .with_ops(vec![draw_range(2)]);
    let mut renderer = CpuTileRenderer::with_test_isa(64, 64, Color::BLACK, detect_simd_isa());
    let actual = renderer
        .render_frame(&frame, &ScalarReferenceResources::new())
        .unwrap()
        .bytes()
        .to_vec();
    let expected =
        render_scalar_reference_detailed(&frame, &ScalarReferenceResources::new()).unwrap();
    assert!(renderer.last_culled_primitives() > 0);
    assert_eq!(actual, expected.bytes());
}

/// Checks all signed scroll quadrants against a fresh full scalar redraw for a uniform scene.
#[test]
fn scroll_copy_quadrants_match_full_redraw() {
    let frame = plan(70, 66, Color::BLACK)
        .with_quads(vec![QuadInstance::solid_rect(
            [0.0, 0.0, 70.0, 66.0],
            Color::WHITE,
        )])
        .with_ops(vec![draw_range(1)]);
    let resources = ScalarReferenceResources::new();
    let expected = render_scalar_reference_detailed(&frame, &resources).unwrap();
    for (dx, dy) in [(3, 2), (-3, 2), (3, -2), (-3, -2)] {
        let mut renderer = CpuTileRenderer::new(70, 66, Color::BLACK).unwrap();
        renderer.render_frame(&frame, &resources).unwrap();
        let actual = renderer
            .render_with_scroll_delta(&frame, &resources, dx, dy)
            .unwrap();
        assert_eq!(actual.bytes(), expected.bytes());
    }
}

/// Proves a narrow scroll strip visits few tiles and matches a complete scalar image exactly.
#[test]
fn scroll_copy_redraws_only_exposed_tiles_with_pixel_exact_output() {
    let frame = plan(512, 512, Color::BLACK)
        .with_quads(vec![QuadInstance::solid_rect(
            [0.0, 0.0, 512.0, 512.0],
            Color::from_rgba8_unpremultiplied(37, 119, 203, 255),
        )])
        .with_ops(vec![draw_range(1)]);
    let resources = ScalarReferenceResources::new();
    let expected = render_scalar_reference_detailed(&frame, &resources).unwrap();
    let mut renderer = CpuTileRenderer::new(512, 512, Color::BLACK).unwrap();
    renderer.render_frame(&frame, &resources).unwrap();
    renderer
        .render_with_scroll_delta(&frame, &resources, 2, 0)
        .unwrap();
    let full_viewport_tiles = (512 / crate::L1_TILE_DIM) * (512 / crate::L1_TILE_DIM);
    assert!(renderer.last_dirty_tile_count() * 4 < full_viewport_tiles);
    assert_eq!(renderer.last_dirty_tile_count(), 8);
    assert_eq!(renderer.framebuffer().bytes(), expected.bytes());
}

/// Proves five warmup frames stabilize framebuffer, bins, scalar scratch, and layer storage.
#[test]
fn steady_state_cpu_render_reuses_all_frame_and_layer_pools() {
    let clip_records = [ClipRecord {
        bounds: [2.0, 2.0, 120.0, 120.0],
        corner_radii: [8.0; 4],
    }];
    let layer = LayerId(27);
    let frame = plan(128, 128, Color::BLACK)
        .with_clips(vec![DamageRect::new(2, 2, 122, 122)])
        .with_quads(vec![
            QuadInstance::solid_rect([0.0, 0.0, 128.0, 128.0], Color::WHITE),
            QuadInstance::solid_rect(
                [16.0, 16.0, 96.0, 96.0],
                Color::from_rgba8_unpremultiplied(30, 100, 180, 200),
            ),
        ])
        .with_layer_opacity(layer, 0.75)
        .with_ops(vec![
            draw_range(1),
            RenderOp::PushClip(ClipId(1)),
            RenderOp::BeginLayer(layer),
            RenderOp::Draw(PrimitiveRange { start: 1, count: 1 }),
            RenderOp::EndLayer(layer),
            RenderOp::Composite(layer),
            RenderOp::PopClip,
        ]);
    let resources = ScalarReferenceResources::new().with_clip_records(&clip_records);
    let mut renderer = CpuTileRenderer::new(128, 128, Color::BLACK).unwrap();
    for _ in 0..5 {
        renderer.render_frame(&frame, &resources).unwrap();
    }
    let warmed = renderer.storage_snapshot();
    for _ in 0..100 {
        renderer.render_frame(&frame, &resources).unwrap();
        assert_eq!(renderer.storage_snapshot(), warmed);
    }
}

/// Checks unsupported and malformed operation errors match the scalar oracle exactly.
#[test]
fn malformed_and_unsupported_operations_keep_scalar_error_variants() {
    let unsupported =
        plan(8, 8, Color::BLACK).with_ops(vec![RenderOp::CustomPass(kpui_scene::PassId(1))]);
    let invalid_range = plan(8, 8, Color::BLACK).with_ops(vec![draw_range(1)]);
    for frame in [unsupported, invalid_range] {
        let expected =
            render_scalar_reference_detailed(&frame, &ScalarReferenceResources::new()).unwrap_err();
        let mut renderer = CpuTileRenderer::new(8, 8, Color::BLACK).unwrap();
        assert_eq!(
            renderer
                .render_frame(&frame, &ScalarReferenceResources::new())
                .unwrap_err(),
            expected
        );
    }
    assert_eq!(
        render_scalar_reference_detailed(
            &plan(8, 8, Color::BLACK).with_ops(vec![RenderOp::PopClip]),
            &ScalarReferenceResources::new(),
        )
        .unwrap_err(),
        ScalarRenderError::ClipStackUnderflow
    );
}

/// Checks the runtime detector returns a valid supported ISA and the public renderer reports it.
#[test]
fn renderer_reports_runtime_simd_isa() {
    let renderer = CpuTileRenderer::new(1, 1, Color::TRANSPARENT).unwrap();
    assert_eq!(renderer.isa(), detect_simd_isa());
}
