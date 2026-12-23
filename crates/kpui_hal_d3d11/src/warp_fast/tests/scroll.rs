// @author kongweiguang

use super::{one_range_plan, pixel_difference_count};
use crate::{D3D11HeadlessTarget, apply_scroll_copy_rgba8, plan_scroll_copy};
use kpui_scene::{DamageRect, DamageSet, FramePlan, QuadInstance};
use kpui_types::Color;
use std::time::{Duration, Instant};

/// Replaces only exposed strips in the copied frame with newly rendered pixels.
fn apply_strips(destination: &mut [u8], rendered: &[u8], width: usize, strips: &[DamageRect]) {
    for strip in strips {
        for y in strip.y0..strip.y1 {
            let start = (usize::try_from(y).expect("nonnegative test row") * width
                + usize::try_from(strip.x0).expect("nonnegative test column"))
                * 4;
            let end =
                start + usize::try_from(strip.x1 - strip.x0).expect("valid test strip width") * 4;
            destination[start..end].copy_from_slice(&rendered[start..end]);
        }
    }
}

/// Moves every fixture quad by one physical vertical scroll offset.
fn translated_plan(plan: &FramePlan, dy: f32) -> FramePlan {
    let mut translated = plan.clone();
    for quad in translated.quads_mut() {
        quad.bounds[1] += dy;
        quad.bounds[3] += dy;
    }
    translated
}

/// Builds a high-overdraw panel scene for the WARP scroll benchmark.
fn heavy_scroll_plan() -> FramePlan {
    let mut quads = Vec::with_capacity(2_001);
    for index in 0..2_000_u32 {
        let red = u8::try_from(index % 200).expect("test channel is in range");
        quads.push(QuadInstance::solid_rect(
            [40.0, 40.0, 216.0, 152.0],
            Color::from_rgba8_premul(red, 90, 160, 255),
        ));
    }
    quads.push(QuadInstance::solid_rect(
        [16.0, 16.0, 240.0, 176.0],
        Color::from_rgba8_premul(24, 48, 72, 255),
    ));
    one_range_plan(256, 192, quads)
}

/// Prints measured reference and optimized WARP timings and returns their ratio.
#[allow(
    clippy::print_stdout,
    reason = "The WARP benchmark must report measured timing and speedup."
)]
fn report_speedup(full: Duration, fast: Duration, checksum: u8) -> f64 {
    let ratio = full.as_secs_f64() / fast.as_secs_f64().max(f64::EPSILON);
    println!(
        "WARP scroll copy: full={:.3} ms, culled+partial={:.3} ms, speedup={ratio:.2}x, checksum={checksum}",
        full.as_secs_f64() * 1_000.0,
        fast.as_secs_f64() * 1_000.0,
    );
    ratio
}

/// Verifies exact exposed strips and overlap-safe in-place movement in both directions.
#[test]
fn scroll_copy_rectangles_are_exact_disjoint_and_overlap_safe() {
    let plan = plan_scroll_copy(8, 6, 2, 1);
    assert_eq!(plan.copy_src(), Some(DamageRect::new(0, 0, 6, 5)));
    assert_eq!(plan.copy_dst(), Some(DamageRect::new(2, 1, 8, 6)));
    assert_eq!(
        plan.exposed_strips(),
        &[DamageRect::new(0, 0, 2, 6), DamageRect::new(2, 0, 8, 1)]
    );
    assert!(!plan.exposed_strips()[0].intersects(&plan.exposed_strips()[1]));
    assert_eq!(plan_scroll_copy(8, 6, 0, 0).exposed_strips(), &[]);

    let reverse = plan_scroll_copy(8, 6, -2, -1);
    assert_eq!(reverse.copy_src(), Some(DamageRect::new(2, 1, 8, 6)));
    assert_eq!(reverse.copy_dst(), Some(DamageRect::new(0, 0, 6, 5)));
    assert_eq!(
        reverse.exposed_strips(),
        &[DamageRect::new(6, 0, 8, 6), DamageRect::new(0, 5, 6, 6)]
    );
    assert!(plan_scroll_copy(8, 6, 8, 0).full_redraw());

    let mut surface: Vec<_> = (0..4 * 3 * 4).map(|byte| byte as u8).collect();
    let moved = apply_scroll_copy_rgba8(&mut surface, 4, 3, 1, 1);
    assert_eq!(moved.copy_src(), Some(DamageRect::new(0, 0, 3, 2)));
    assert_eq!(moved.copy_dst(), Some(DamageRect::new(1, 1, 4, 3)));
    assert_eq!(&surface[44..48], &[24, 25, 26, 27]);

    let mut reverse_surface: Vec<_> = (0..4 * 3 * 4).map(|byte| byte as u8).collect();
    apply_scroll_copy_rgba8(&mut reverse_surface, 4, 3, -1, -1);
    assert_eq!(&reverse_surface[0..4], &[20, 21, 22, 23]);
    assert_eq!(&reverse_surface[24..28], &[44, 45, 46, 47]);
}

/// Verifies malformed storage is left intact and requests a full redraw.
#[test]
fn malformed_scroll_surface_requests_full_redraw_without_mutation() {
    let mut surface = vec![9_u8; 15];
    let before = surface.clone();
    let plan = apply_scroll_copy_rgba8(&mut surface, 2, 2, 1, 0);
    assert!(plan.full_redraw());
    assert_eq!(plan.exposed_strips(), &[DamageRect::new(0, 0, 2, 2)]);
    assert_eq!(surface, before);
}

/// Verifies a scroll copy plus exposed-strip rendering matches a full WARP render.
#[cfg(windows)]
#[test]
fn scroll_copy_partial_warp_render_matches_and_is_at_least_four_times_faster() {
    let base_plan = heavy_scroll_plan();
    let shifted_plan = translated_plan(&base_plan, -12.0);
    let culled = crate::cull_frame_plan_for_warp(&shifted_plan);
    assert!(culled.stats().culled_quads() >= 1_900);
    let copy_plan = plan_scroll_copy(256, 192, 0, -12);
    assert!(!copy_plan.full_redraw());
    assert_eq!(copy_plan.exposed_strips().len(), 1);

    let mut reference_target =
        D3D11HeadlessTarget::new(256, 192).expect("reference WARP target initializes");
    let mut incremental_target =
        D3D11HeadlessTarget::new(256, 192).expect("incremental WARP target initializes");
    assert!(reference_target.is_warp() && incremental_target.is_warp());
    let base_pixels = incremental_target
        .render(&base_plan)
        .expect("initial WARP render succeeds");
    let mut copied = base_pixels.clone();
    let copy = apply_scroll_copy_rgba8(&mut copied, 256, 192, 0, -12);
    let strip_pixels = incremental_target
        .render_with_damage(
            culled.plan(),
            DamageSet::Partial(copy.exposed_strips().to_vec()),
        )
        .expect("partial WARP strip render succeeds");
    apply_strips(&mut copied, &strip_pixels, 256, copy.exposed_strips());
    let reference_pixels = reference_target
        .render(&shifted_plan)
        .expect("full scrolled WARP render succeeds");
    assert_eq!(pixel_difference_count(&reference_pixels, &copied), 0);

    let _ = reference_target
        .render(&shifted_plan)
        .expect("reference warmup succeeds");
    let _ = incremental_target
        .render_with_damage(
            culled.plan(),
            DamageSet::Partial(copy.exposed_strips().to_vec()),
        )
        .expect("partial warmup succeeds");
    let iterations = 5;
    let mut checksum = 0_u8;
    let full_start = Instant::now();
    for _ in 0..iterations {
        let rendered = reference_target
            .render(&shifted_plan)
            .expect("timed full WARP render succeeds");
        checksum ^= rendered[0];
    }
    let full_elapsed = full_start.elapsed();
    let fast_start = Instant::now();
    for _ in 0..iterations {
        let current = crate::cull_frame_plan_for_warp(&shifted_plan);
        let mut shifted_pixels = base_pixels.clone();
        let scroll = apply_scroll_copy_rgba8(&mut shifted_pixels, 256, 192, 0, -12);
        let rendered = incremental_target
            .render_with_damage(
                current.plan(),
                DamageSet::Partial(scroll.exposed_strips().to_vec()),
            )
            .expect("timed partial WARP render succeeds");
        apply_strips(&mut shifted_pixels, &rendered, 256, scroll.exposed_strips());
        checksum ^= shifted_pixels[0];
    }
    let fast_elapsed = fast_start.elapsed();
    let speedup = report_speedup(full_elapsed, fast_elapsed, checksum);
    assert!(speedup >= 4.0, "measured WARP speedup was {speedup:.2}x");
}
