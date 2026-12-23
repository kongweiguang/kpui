// @author kongweiguang

#![cfg(all(windows, feature = "cpu", feature = "gpu"))]
#![allow(
    clippy::expect_used,
    reason = "Acceptance fixture construction uses named expectations for actionable test failures"
)]

//! Differential pixel acceptance between D3D11 WARP and the scalar renderer.

use std::collections::HashMap;

use kpui::hal_d3d11::D3D11HeadlessTarget;
use kpui::renderer_cpu::{ScalarReferenceResources, render_scalar_reference_detailed};
use kpui::scene::{
    ClipRecord, DamageRect, DrawSegment, DrawStream, ExecutableClipRecord, FramePlan,
    GlyphInstance, LayerId, PrimitiveKind, PrimitiveRange, QuadInstance, RenderOp, RetainedGlyph,
    TransformRecord,
};
use kpui::text::GlyphBitmap;
use kpui::types::{Affine2D, ClipId, Color, DevicePx, GlyphCacheId, Revision, Size, TransformId};

const WIDTH: i32 = 64;
const HEIGHT: i32 = 48;
const PIXEL_TOLERANCE: u8 = 1;
const MAX_MISMATCH_PERCENT: f64 = 0.01;

#[derive(Clone, Copy, Debug)]
struct CaseMetrics {
    pixel_count: usize,
    mismatch_pixels: usize,
    max_lsb_diff: u8,
}

#[derive(Debug, Default)]
struct AggregateMetrics {
    case_count: usize,
    pixel_count: usize,
    mismatch_pixels: usize,
    max_lsb_diff: u8,
}

impl AggregateMetrics {
    /// Adds one case while keeping mismatch percentages based on physical pixels.
    fn include(&mut self, case: CaseMetrics) {
        self.case_count += 1;
        self.pixel_count += case.pixel_count;
        self.mismatch_pixels += case.mismatch_pixels;
        self.max_lsb_diff = self.max_lsb_diff.max(case.max_lsb_diff);
    }
}

/// Compares the WARP readback with the independent `kernel_scalar` image for one frame.
fn compare_case(
    target: &mut D3D11HeadlessTarget,
    name: &'static str,
    frame: &FramePlan,
    resources: &ScalarReferenceResources<'_>,
) -> CaseMetrics {
    let expected = render_scalar_reference_detailed(frame, resources)
        .expect("scalar reference must render each acceptance frame");
    let actual = target
        .render(frame)
        .expect("WARP must render each acceptance frame");
    assert_eq!(actual.len(), expected.bytes().len(), "{name}: byte length");
    assert_eq!(actual.len() % 4, 0, "{name}: RGBA8 byte alignment");

    let mut metrics = CaseMetrics {
        pixel_count: 0,
        mismatch_pixels: 0,
        max_lsb_diff: 0,
    };
    let mut first_mismatch = None;
    for (reference, rendered) in expected.bytes().chunks_exact(4).zip(actual.chunks_exact(4)) {
        let pixel_index = metrics.pixel_count;
        let reference_pixel = [reference[0], reference[1], reference[2], reference[3]];
        let rendered_pixel = [rendered[0], rendered[1], rendered[2], rendered[3]];
        let pixel_diff = reference
            .iter()
            .zip(rendered)
            .map(|(left, right)| left.abs_diff(*right))
            .max()
            .unwrap_or(0);
        metrics.pixel_count += 1;
        metrics.max_lsb_diff = metrics.max_lsb_diff.max(pixel_diff);
        if pixel_diff > PIXEL_TOLERANCE {
            metrics.mismatch_pixels += 1;
            first_mismatch.get_or_insert((pixel_index, reference_pixel, rendered_pixel));
        }
    }

    let mismatch_percent = percent(metrics.mismatch_pixels, metrics.pixel_count);
    assert!(
        mismatch_percent <= MAX_MISMATCH_PERCENT,
        "{name}: max diff={} LSB, {} / {} pixels ({mismatch_percent:.8}%) exceed {PIXEL_TOLERANCE} LSB; first mismatch={first_mismatch:?}",
        metrics.max_lsb_diff,
        metrics.mismatch_pixels,
        metrics.pixel_count,
    );
    metrics
}

/// Converts a mismatch fraction to percentage points without integer truncation.
fn percent(mismatches: usize, pixels: usize) -> f64 {
    if pixels == 0 {
        0.0
    } else {
        mismatches as f64 * 100.0 / pixels as f64
    }
}

/// Builds one rounded rectangle with asymmetric borders and a vertical two-color gradient.
fn rounded_gradient_frame() -> FramePlan {
    let mut rounded = QuadInstance::solid_rect(
        [2.25, 1.5, 35.0, 32.0],
        Color::from_rgba8_unpremultiplied(40, 120, 210, 220),
    );
    rounded.corner_radii_q2 = [20, 12, 16, 8];
    rounded.border_widths_q2 = [4, 8, 4, 12];
    rounded.bg_color_a = Color::from_rgba8_unpremultiplied(40, 120, 210, 220).0;
    rounded.bg_color_b = Color::from_rgba8_unpremultiplied(210, 30, 60, 180).0;
    rounded.border_color = Color::from_rgba8_unpremultiplied(250, 240, 20, 230).0;
    FramePlan::new(
        Size::new(DevicePx(WIDTH), DevicePx(HEIGHT)),
        Color::from_rgba8_unpremultiplied(10, 20, 30, 180),
        Revision(1),
    )
    .with_quads(vec![rounded])
    .with_ops(vec![RenderOp::Draw(PrimitiveRange { start: 0, count: 1 })])
}

/// Builds matching scalar and GPU clip tables for two nested rounded clip records.
fn nested_clip_frame() -> (FramePlan, [ClipRecord; 2]) {
    let records = [
        ClipRecord {
            bounds: [2.0, 2.0, 58.0, 42.0],
            corner_radii: [9.0; 4],
        },
        ClipRecord {
            bounds: [7.0, 5.0, 46.0, 34.0],
            corner_radii: [5.0, 8.0, 4.0, 7.0],
        },
    ];
    let frame = FramePlan::new(
        Size::new(DevicePx(WIDTH), DevicePx(HEIGHT)),
        Color::TRANSPARENT,
        Revision(2),
    )
    .with_quads(vec![QuadInstance::solid_rect(
        [0.0, 0.0, WIDTH as f32, HEIGHT as f32],
        Color::from_rgba8_unpremultiplied(80, 220, 120, 200),
    )])
    .with_clips(vec![
        DamageRect::new(2, 2, 58, 42),
        DamageRect::new(7, 5, 46, 34),
    ])
    .with_executable_clips(vec![
        ExecutableClipRecord::new(
            records[0].bounds,
            records[0].corner_radii,
            TransformId::IDENTITY,
            None,
        )
        .expect("outer rounded clip must be valid"),
        ExecutableClipRecord::new(
            records[1].bounds,
            records[1].corner_radii,
            TransformId::IDENTITY,
            Some(ClipId(1)),
        )
        .expect("inner rounded clip must be valid"),
    ])
    .with_ops(vec![
        RenderOp::PushClip(ClipId(1)),
        RenderOp::PushClip(ClipId(2)),
        RenderOp::Draw(PrimitiveRange { start: 0, count: 1 }),
        RenderOp::PopClip,
        RenderOp::PopClip,
    ]);
    (frame, records)
}

/// Builds two overlapping opaque children inside one isolated group-opacity layer.
fn opacity_frame(opacity: f32, revision: u64) -> FramePlan {
    let layer = LayerId(31);
    FramePlan::new(
        Size::new(DevicePx(WIDTH), DevicePx(HEIGHT)),
        Color::BLACK,
        Revision(revision),
    )
    .with_quads(vec![
        QuadInstance::solid_rect([4.0, 4.0, 34.0, 30.0], Color::WHITE),
        QuadInstance::solid_rect([18.0, 12.0, 36.0, 30.0], Color::WHITE),
    ])
    .with_layer_opacity(layer, opacity)
    .with_ops(vec![
        RenderOp::BeginLayer(layer),
        RenderOp::Draw(PrimitiveRange { start: 0, count: 2 }),
        RenderOp::EndLayer(layer),
        RenderOp::Composite(layer),
    ])
}

/// Confirms overlapping children receive group opacity once in both renderers.
fn assert_group_opacity_pixels(bytes: &[u8], opacity: f32) {
    let expected = if opacity == 0.5 { 128 } else { 191 };
    let single = pixel(bytes, 8, 8);
    let overlap = pixel(bytes, 24, 18);
    assert_eq!(
        single, overlap,
        "opacity {opacity}: overlap changed coverage"
    );
    for channel in &overlap[..3] {
        assert!(
            channel.abs_diff(expected) <= PIXEL_TOLERANCE,
            "opacity {opacity}: expected RGB near {expected}, got {overlap:?}"
        );
    }
    assert_eq!(overlap[3], 255, "opaque parent must retain opaque alpha");
}

/// Builds one typed stream whose quad resolves a frame-local axis-aligned transform record.
fn transformed_frame() -> FramePlan {
    let transform = TransformRecord::new(Affine2D::from_coeffs([1.25, 0.0, 0.0, 1.25, 2.0, 1.5]))
        .expect("axis-aligned transform must be invertible");
    let range = PrimitiveRange { start: 0, count: 1 };
    let mut quad = QuadInstance::solid_rect(
        [3.0, 4.0, 22.0, 19.0],
        Color::from_rgba8_unpremultiplied(180, 80, 40, 230),
    );
    quad.corner_radii_q2 = [8; 4];
    quad.xform_and_clip = 1;
    FramePlan::new(
        Size::new(DevicePx(WIDTH), DevicePx(HEIGHT)),
        Color::TRANSPARENT,
        Revision(5),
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

/// Builds matched frame-prepared and retained data for one grayscale text glyph quad.
fn glyph_frame() -> (FramePlan, HashMap<GlyphCacheId, GlyphBitmap>) {
    let coverage = vec![
        0, 24, 96, 180, 40, 128, 220, 255, 72, 180, 240, 160, 16, 80, 120, 32,
    ];
    let glyph_id = GlyphCacheId::new(401).expect("glyph cache ID must be nonzero");
    let color = Color::from_rgba8_unpremultiplied(210, 150, 90, 220);
    let frame = FramePlan::new(
        Size::new(DevicePx(WIDTH), DevicePx(HEIGHT)),
        Color::TRANSPARENT,
        Revision(6),
    )
    .with_glyph_instances(vec![GlyphInstance {
        pos: [10.0, 12.0],
        size: [4, 4],
        atlas_uv: [0, 0],
        color: color.0,
        atlas_page_and_flags: 7,
        xform_and_clip: 0,
        reserved: 0,
    }])
    .with_retained_glyphs(vec![RetainedGlyph {
        glyph: glyph_id,
        x: 10.0,
        y: 16.0,
        color,
        transform: TransformId::IDENTITY,
        clip: ClipId::NONE,
        flags: 0,
    }])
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
    let bitmap = GlyphBitmap::new(4, 4, 0, 4, coverage)
        .expect("scalar glyph bitmap must match its coverage bytes");
    (frame, HashMap::from([(glyph_id, bitmap)]))
}

/// Reads one tightly packed RGBA8 pixel at the given physical coordinate.
fn pixel(bytes: &[u8], x: usize, y: usize) -> [u8; 4] {
    let index = (y * WIDTH as usize + x) * 4;
    [
        bytes[index],
        bytes[index + 1],
        bytes[index + 2],
        bytes[index + 3],
    ]
}

/// Compares the desktop primitive set and reports exact aggregate WARP parity measurements.
#[test]
fn warp_matches_kernel_scalar_across_desktop_primitives() {
    let mut target = D3D11HeadlessTarget::new(WIDTH as u32, HEIGHT as u32)
        .expect("Windows acceptance requires a WARP headless target");
    let mut aggregate = AggregateMetrics::default();

    aggregate.include(compare_case(
        &mut target,
        "rounded-border-gradient",
        &rounded_gradient_frame(),
        &ScalarReferenceResources::new(),
    ));
    let (frame, clips) = nested_clip_frame();
    aggregate.include(compare_case(
        &mut target,
        "nested-rounded-clip-stack",
        &frame,
        &ScalarReferenceResources::new().with_clip_records(&clips),
    ));

    for (opacity, revision) in [(0.5, 3), (0.75, 4)] {
        let frame = opacity_frame(opacity, revision);
        let scalar = render_scalar_reference_detailed(&frame, &ScalarReferenceResources::new())
            .expect("scalar group opacity frame must render");
        let warp = target
            .render(&frame)
            .expect("WARP group opacity frame must render");
        assert_group_opacity_pixels(scalar.bytes(), opacity);
        assert_group_opacity_pixels(&warp, opacity);
        aggregate.include(compare_case(
            &mut target,
            if opacity == 0.5 {
                "isolated-overlap-opacity-0.5"
            } else {
                "isolated-overlap-opacity-0.75"
            },
            &frame,
            &ScalarReferenceResources::new(),
        ));
    }

    aggregate.include(compare_case(
        &mut target,
        "axis-aligned-transform-record",
        &transformed_frame(),
        &ScalarReferenceResources::new(),
    ));
    let (frame, glyphs) = glyph_frame();
    target
        .upload_glyph_page(
            7,
            1,
            4,
            4,
            glyphs[&GlyphCacheId::new(401).expect("nonzero ID")].coverage(),
        )
        .expect("grayscale glyph page must upload to WARP");
    aggregate.include(compare_case(
        &mut target,
        "grayscale-text-glyph-quad",
        &frame,
        &ScalarReferenceResources::new().with_glyphs(&glyphs),
    ));

    let mismatch_percent = percent(aggregate.mismatch_pixels, aggregate.pixel_count);
    assert!(
        mismatch_percent <= MAX_MISMATCH_PERCENT,
        "aggregate: max diff={} LSB, {} / {} pixels ({mismatch_percent:.8}%) exceed {PIXEL_TOLERANCE} LSB",
        aggregate.max_lsb_diff,
        aggregate.mismatch_pixels,
        aggregate.pixel_count,
    );
    report_metrics(&aggregate, mismatch_percent);
}

/// Prints the exact scalar parity and embedded AOT shader measurements for acceptance records.
#[allow(
    clippy::print_stdout,
    reason = "PD-12 requires exact WARP parity measurements in the test output"
)]
fn report_metrics(metrics: &AggregateMetrics, mismatch_percent: f64) {
    println!(
        "WARP vs kernel_scalar: cases={}, pixels={}, max_lsb_diff={}, mismatch_pixels={} ({mismatch_percent:.8}%), AOT_SHADER_BYTES={}",
        metrics.case_count,
        metrics.pixel_count,
        metrics.max_lsb_diff,
        metrics.mismatch_pixels,
        kpui::hal_d3d11::AOT_SHADER_BYTES,
    );
}
