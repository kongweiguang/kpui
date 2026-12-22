// @author kongweiguang

//! Full fingerprint and nine-channel propagation firewall tests.

use super::*;
use crate::Constraints;
use core::mem::{align_of, size_of};

fn input(child_order: &[u64]) -> LayoutInput {
    LayoutInput::new(
        Constraints::tight(Size::new(Px(80.0), Px(40.0))).unwrap(),
        7,
        9,
        ScaleFactor::new(1.25).unwrap(),
        WritingDirection::LeftToRight,
        child_order,
        11,
    )
}

fn snapshot(
    size: (f32, f32),
    intrinsic: (f32, f32),
    baselines: (f32, f32),
    direction: WritingDirection,
    scrollbar: bool,
    custom: u64,
) -> LayoutOutputs {
    LayoutOutputs::new(
        Size::new(Px(size.0), Px(size.1)),
        (Px(intrinsic.0), Px(intrinsic.1)),
        (Px(baselines.0), Px(baselines.1)),
        direction,
        scrollbar,
        custom,
    )
    .unwrap()
}

fn output(width: f32, custom: u64) -> LayoutOutputs {
    snapshot(
        (width, 40.0),
        (10.0, 80.0),
        (12.0, 32.0),
        WritingDirection::LeftToRight,
        false,
        custom,
    )
}

fn assert_observed_change(previous: LayoutOutputs, current: LayoutOutputs, channel: LayoutDeps) {
    let entry = LayoutMemoEntry::new(input(&[1]), previous, channel);
    let decision = entry.decision(current);
    assert!(!decision.stop_measure_propagation);
    assert_eq!(decision.local_work, LayoutWork::LOCAL_REFRESH);
}

#[test]
fn layout_memo_abi_and_full_input_equality_are_stable() {
    assert_eq!(size_of::<LayoutMemo>(), 16);
    assert_eq!(align_of::<LayoutMemo>(), 8);
    let entry = LayoutMemoEntry::new(input(&[1, 2, 3]), output(80.0, 4), LayoutDeps::ALL_OUTPUTS);
    assert!(entry.input_matches(&input(&[1, 2, 3])));
    assert!(!entry.input_matches(&input(&[1, 3, 2])));
}

#[test]
fn observed_geometry_and_intrinsic_channels_block_measure_propagation() {
    let baseline = output(80.0, 4);
    assert_observed_change(output(80.0, 4), output(81.0, 4), LayoutDeps::RESOLVED_WIDTH);
    assert_observed_change(
        baseline,
        snapshot(
            (80.0, 41.0),
            (10.0, 80.0),
            (12.0, 32.0),
            WritingDirection::LeftToRight,
            false,
            4,
        ),
        LayoutDeps::RESOLVED_HEIGHT,
    );
    assert_observed_change(
        baseline,
        snapshot(
            (80.0, 40.0),
            (11.0, 80.0),
            (12.0, 32.0),
            WritingDirection::LeftToRight,
            false,
            4,
        ),
        LayoutDeps::MIN_INTRINSIC_WIDTH,
    );
    assert_observed_change(
        baseline,
        snapshot(
            (80.0, 40.0),
            (10.0, 81.0),
            (12.0, 32.0),
            WritingDirection::LeftToRight,
            false,
            4,
        ),
        LayoutDeps::MAX_INTRINSIC_WIDTH,
    );
}

#[test]
fn observed_baseline_direction_scrollbar_and_custom_channels_block_propagation() {
    let baseline = output(80.0, 4);
    assert_observed_change(
        baseline,
        snapshot(
            (80.0, 40.0),
            (10.0, 80.0),
            (13.0, 32.0),
            WritingDirection::LeftToRight,
            false,
            4,
        ),
        LayoutDeps::FIRST_BASELINE,
    );
    assert_observed_change(
        baseline,
        snapshot(
            (80.0, 40.0),
            (10.0, 80.0),
            (12.0, 33.0),
            WritingDirection::LeftToRight,
            false,
            4,
        ),
        LayoutDeps::LAST_BASELINE,
    );
    assert_observed_change(
        baseline,
        snapshot(
            (80.0, 40.0),
            (10.0, 80.0),
            (12.0, 32.0),
            WritingDirection::RightToLeft,
            false,
            4,
        ),
        LayoutDeps::WRITING_DIRECTION,
    );
    assert_observed_change(
        baseline,
        snapshot(
            (80.0, 40.0),
            (10.0, 80.0),
            (12.0, 32.0),
            WritingDirection::LeftToRight,
            true,
            4,
        ),
        LayoutDeps::SCROLLBAR_VISIBILITY,
    );
    assert_observed_change(baseline, output(80.0, 5), LayoutDeps::CUSTOM_ALGO_OUTPUT);
}

#[test]
fn unobserved_channel_changes_stop_upward_measure_but_keep_local_refresh() {
    let entry = LayoutMemoEntry::new(input(&[1]), output(80.0, 4), LayoutDeps::FIRST_BASELINE);
    let decision = entry.decision(output(81.0, 4));
    assert!(decision.stop_measure_propagation);
    assert_eq!(decision.local_work, LayoutWork::LOCAL_REFRESH);
}
