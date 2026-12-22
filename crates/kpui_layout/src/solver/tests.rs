// @author kongweiguang

//! Exact numerical fixtures for the water-filling solver's cancellation boundaries.

use super::{
    FlexItemSpec, FlexItemSpec64, FlexSolverScratch, solve_flex_water_filling,
    solve_flex_water_filling_f64, solve_flex_water_filling_f64_with_scratch,
};
use crate::LayoutError;

fn solve(target: f64, items: &[FlexItemSpec64]) -> Vec<f64> {
    let mut output = Vec::new();
    solve_flex_water_filling_f64(target, items, &mut output).unwrap();
    output
}

#[test]
fn cascading_caps_saturate_in_order_and_preserve_the_exact_remainder() {
    let items = [
        FlexItemSpec64::new(0.0, 1.0, 0.0, 10.0),
        FlexItemSpec64::new(0.0, 1.0, 0.0, 28.0),
        FlexItemSpec64::new(0.0, 1.0, 0.0, 30.0),
        FlexItemSpec64::new(0.0, 1.0, 0.0, f64::INFINITY),
    ];
    assert_eq!(solve(100.0, &items), vec![10.0, 28.0, 30.0, 32.0]);
}

#[test]
fn simultaneous_minimum_and_maximum_events_reach_the_symmetric_solution() {
    let items = [
        FlexItemSpec64::new(0.0, 1.0, 40.0, f64::INFINITY),
        FlexItemSpec64::new(0.0, 1.0, 0.0, 10.0),
        FlexItemSpec64::new(0.0, 1.0, 0.0, f64::INFINITY),
    ];
    assert_eq!(solve(100.0, &items), vec![45.0, 10.0, 45.0]);
}

#[test]
fn sub_picometer_breakpoint_is_not_merged_or_lost() {
    let items = [FlexItemSpec64::new(0.0, 1e6, 0.0, 1e-7)];
    assert_eq!(solve(5e-8, &items), vec![5e-8]);
}

#[test]
fn extreme_weight_ratio_does_not_erase_the_small_slope() {
    let items = [
        FlexItemSpec64::new(0.0, 1e6, 0.0, 1.0),
        FlexItemSpec64::new(0.0, 1e-4, 0.0, f64::INFINITY),
    ];
    assert_eq!(solve(2.0, &items), vec![1.0, 1.0]);
}

#[test]
fn domain_rejects_huge_base_and_accepts_the_exact_upper_bound() {
    let mut output = Vec::new();
    let out_of_domain = [FlexItemSpec64::new(2_f64.powi(54), 1.0, 0.0, f64::INFINITY)];
    assert_eq!(
        solve_flex_water_filling_f64(1.0, &out_of_domain, &mut output),
        Err(LayoutError::ConstraintViolation)
    );
    let at_domain_limit = [FlexItemSpec64::new(2_f64.powi(24), 1.0, 0.0, f64::INFINITY)];
    assert_eq!(solve(1.0, &at_domain_limit), vec![1.0]);
}

#[test]
fn zero_weight_item_is_fixed_at_its_clamped_base() {
    let items = [
        FlexItemSpec64::new(40.0, 0.0, 10.0, 100.0),
        FlexItemSpec64::new(0.0, 1.0, 0.0, 100.0),
    ];
    assert_eq!(solve(100.0, &items), vec![40.0, 60.0]);
}

#[test]
fn subpixel_primary_solution_survives_a_large_base_offset() {
    let tiny = 2_f64.powi(-31);
    let items = [
        FlexItemSpec64::new(2_f64.powi(24), 1.0, 0.0, f64::INFINITY),
        FlexItemSpec64::new(0.0, 1.0, 0.0, tiny / 16.0),
        FlexItemSpec64::new(0.0, 1.0, 0.0, 3.0 * tiny / 8.0),
    ];
    assert_eq!(solve(tiny, &items), vec![tiny, 0.0, 0.0]);
}

#[test]
fn zero_base_residual_helper_preserves_all_three_tiny_steps() {
    let tiny = 2_f64.powi(-31);
    let items = [
        FlexItemSpec64::new(0.0, 1.0, 0.0, f64::INFINITY),
        FlexItemSpec64::new(0.0, 1.0, 0.0, tiny / 16.0),
        FlexItemSpec64::new(0.0, 1.0, 0.0, 3.0 * tiny / 8.0),
    ];
    assert_eq!(
        solve(tiny, &items),
        vec![9.0 * tiny / 16.0, tiny / 16.0, 3.0 * tiny / 8.0]
    );
}

#[test]
fn collapsed_breakpoint_is_re_solved_from_zero_base() {
    let items = [FlexItemSpec64::new(
        2_f64.powi(24),
        1.0,
        0.0,
        2_f64.powi(-32),
    )];
    assert_eq!(solve(2_f64.powi(-33), &items), vec![2_f64.powi(-33)]);
}

#[test]
fn f32_adapter_and_reusable_large_scratch_keep_compatibility() {
    let legacy = [
        FlexItemSpec::new(0.0, 1.0, 40.0, f32::INFINITY),
        FlexItemSpec::new(0.0, 1.0, 0.0, 10.0),
        FlexItemSpec::new(0.0, 1.0, 0.0, f32::INFINITY),
    ];
    let mut legacy_out = Vec::new();
    solve_flex_water_filling(100.0, &legacy, &mut legacy_out).unwrap();
    assert_eq!(legacy_out, vec![45.0, 10.0, 45.0]);

    let many: Vec<_> = (0..32)
        .map(|_| FlexItemSpec64::new(0.0, 1.0, 0.0, f64::INFINITY))
        .collect();
    let mut scratch = FlexSolverScratch::default();
    let mut output = Vec::new();
    solve_flex_water_filling_f64_with_scratch(320.0, &many, &mut output, &mut scratch).unwrap();
    assert_eq!(output, vec![10.0; 32]);
}

#[test]
fn invalid_weight_and_non_positive_infinite_max_are_rejected() {
    let mut output = Vec::new();
    assert_eq!(
        solve_flex_water_filling_f64(
            1.0,
            &[FlexItemSpec64::new(0.0, 1e-5, 0.0, 1.0)],
            &mut output,
        ),
        Err(LayoutError::ConstraintViolation)
    );
    assert_eq!(
        solve_flex_water_filling_f64(
            1.0,
            &[FlexItemSpec64::new(0.0, 1.0, 0.0, f64::NEG_INFINITY)],
            &mut output,
        ),
        Err(LayoutError::ConstraintViolation)
    );
}
