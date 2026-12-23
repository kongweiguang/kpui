// @author kongweiguang

//! End-to-end coverage for definite allocation, intrinsic percentages, and memo decisions.

use super::*;
use kpui_style::{DisplayMode, Sizing};
use kpui_types::{Px, ScaleFactor, Size};

#[test]
fn five_pass_row_uses_flex_allocation_and_shared_physical_edges() {
    let root = LayoutNode::new(Size::new(Px(0.0), Px(0.0)))
        .with_style(
            LayoutStyle::new()
                .with_display(DisplayMode::FlexRow)
                .with_width(Sizing::Fixed(Px(100.0)))
                .with_height(Sizing::Fixed(Px(40.0))),
            1,
        )
        .with_children(vec![1, 2]);
    let child_style = LayoutStyle::new()
        .with_width(Sizing::Grow {
            weight: 1.0,
            min: Some(Px(0.0)),
            max: None,
        })
        .with_height(Sizing::Fixed(Px(10.0)));
    let first = LayoutNode::new(Size::new(Px(20.0), Px(10.0))).with_style(child_style, 2);
    let second = LayoutNode::new(Size::new(Px(20.0), Px(10.0))).with_style(child_style, 2);
    let tree = LayoutTree::new(vec![root, first, second], 0).unwrap();
    let constraints = Constraints::tight(Size::new(Px(100.0), Px(40.0))).unwrap();
    let mut engine = LayoutEngine::default();
    let result = engine
        .layout(&tree, constraints, ScaleFactor::STANDARD_1X, None)
        .unwrap();
    assert_eq!(result.boxes()[1].width, 50.0);
    assert_eq!(result.boxes()[2].width, 50.0);
    let first_right =
        result.physical_bounds()[1].origin.x.0 + result.physical_bounds()[1].size.width.0;
    assert_eq!(first_right, result.physical_bounds()[2].origin.x.0);
    assert_eq!(result.boxes()[0].height, 40.0);
}

#[test]
fn percent_under_indefinite_parent_contributes_fit_content_intrinsics() {
    let root = LayoutNode::new(Size::new(Px(0.0), Px(0.0))).with_children(vec![1]);
    let child = LayoutNode::new(Size::new(Px(20.0), Px(8.0))).with_style(
        LayoutStyle::new()
            .with_width(Sizing::Percent(0.5))
            .with_height(Sizing::Fixed(Px(8.0))),
        1,
    );
    let tree = LayoutTree::new(vec![root, child], 0).unwrap();
    let unbounded = Constraints::new(
        Size::new(Px(0.0), Px(0.0)),
        Size::new(Px(f32::INFINITY), Px(f32::INFINITY)),
    )
    .unwrap();
    let result = LayoutEngine::default()
        .layout(&tree, unbounded, ScaleFactor::STANDARD_1X, None)
        .unwrap();
    assert_eq!(result.min_intrinsic_widths()[0], Px(20.0));
    assert_eq!(result.boxes()[0].width, 20.0);
    assert_eq!(result.boxes()[1].width, 10.0);
}

#[test]
fn unchanged_observed_outputs_stop_parent_measure_propagation() {
    let root = LayoutNode::new(Size::new(Px(0.0), Px(0.0))).with_children(vec![1]);
    let child = LayoutNode::new(Size::new(Px(10.0), Px(10.0)));
    let tree = LayoutTree::new(vec![root, child], 0).unwrap();
    let constraints = Constraints::tight(Size::new(Px(50.0), Px(50.0))).unwrap();
    let mut engine = LayoutEngine::default();
    let _ = engine
        .layout(&tree, constraints, ScaleFactor::STANDARD_1X, None)
        .unwrap();
    let next = engine
        .layout(&tree, constraints, ScaleFactor::STANDARD_1X, None)
        .unwrap();
    assert!(next.memo_decisions()[1].stop_measure_propagation);
    assert_eq!(
        next.memo_decisions()[1].local_work,
        crate::LayoutWork::LOCAL_REFRESH
    );
}

#[test]
fn zero_and_nonzero_gap_flex_partitions_preserve_exact_edges_across_scales() {
    for horizontal in [true, false] {
        for gap in [0.0_f32, 8.0] {
            for count in [2_usize, 3, 10, 100] {
                for scale in [1.0, 1.25, 1.5, 1.75, 2.0] {
                    assert_flex_partition_case(horizontal, gap, count, scale);
                }
            }
        }
    }
}

/// Checks every sibling edge and the terminal parent edge for one flex partition fixture.
fn assert_flex_partition_case(horizontal: bool, gap: f32, count: usize, scale: f64) {
    let scale_factor = ScaleFactor::new(scale).unwrap();
    let child_extents: Vec<f32> = (0..count).map(|i| 10.0 + (i % 5) as f32 * 3.0).collect();
    let total = child_extents.iter().sum::<f32>() + gap * count.saturating_sub(1) as f32;
    let (root_w, root_h, display) = if horizontal {
        (total, 24.0, DisplayMode::FlexRow)
    } else {
        (24.0, total, DisplayMode::FlexCol)
    };
    let mut nodes = vec![
        LayoutNode::new(Size::new(Px(0.0), Px(0.0)))
            .with_style(
                LayoutStyle::new()
                    .with_display(display)
                    .with_gap(Px(gap))
                    .with_width(Sizing::Fixed(Px(root_w)))
                    .with_height(Sizing::Fixed(Px(root_h))),
                1,
            )
            .with_children((1..=count).collect()),
    ];
    for &extent in &child_extents {
        let (w, h) = if horizontal {
            (extent, 20.0)
        } else {
            (20.0, extent)
        };
        nodes.push(
            LayoutNode::new(Size::new(Px(w), Px(h))).with_style(
                LayoutStyle::new()
                    .with_width(Sizing::Fixed(Px(w)))
                    .with_height(Sizing::Fixed(Px(h))),
                2,
            ),
        );
    }
    let tree = LayoutTree::new(nodes, 0).unwrap();
    let constraints = Constraints::tight(Size::new(Px(root_w), Px(root_h))).unwrap();
    let result = LayoutEngine::default()
        .layout(&tree, constraints, scale_factor, None)
        .unwrap();
    let mut cursor = 0.0_f64;
    let mut prev_end = None;
    for (pos, extent) in child_extents.iter().copied().enumerate() {
        let r = result.physical_bounds()[pos + 1];
        let (start, size) = if horizontal {
            (r.origin.x.0, r.size.width.0)
        } else {
            (r.origin.y.0, r.size.height.0)
        };
        assert!(
            size > 0,
            "axis={horizontal} gap={gap} n={count} scale={scale} i={pos}"
        );
        assert_eq!(start, scale_factor.snap_edge(cursor).unwrap().0);
        assert_eq!(
            start + size,
            scale_factor
                .snap_edge(cursor + f64::from(extent))
                .unwrap()
                .0
        );
        if gap == 0.0
            && let Some(prev) = prev_end
        {
            assert_eq!(start, prev);
        }
        prev_end = Some(start + size);
        cursor += f64::from(extent) + if pos + 1 < count { f64::from(gap) } else { 0.0 };
    }
    let root = result.physical_bounds()[0];
    let root_end = if horizontal {
        root.origin.x.0 + root.size.width.0
    } else {
        root.origin.y.0 + root.size.height.0
    };
    assert_eq!(prev_end, Some(root_end));
}

/// Confirms negative margins produce overlap and a non-monotonic signed cursor flow.
#[test]
fn negative_margin_overlap_preserves_signed_cursor_edges() {
    let root = LayoutNode::new(Size::new(Px(0.0), Px(0.0)))
        .with_style(
            LayoutStyle::new()
                .with_display(DisplayMode::FlexRow)
                .with_width(Sizing::Fixed(Px(30.0)))
                .with_height(Sizing::Fixed(Px(20.0))),
            1,
        )
        .with_children(vec![1, 2, 3]);
    let fixed_child = |margin| {
        LayoutNode::new(Size::new(Px(10.0), Px(10.0))).with_style(
            LayoutStyle::new()
                .with_width(Sizing::Fixed(Px(10.0)))
                .with_height(Sizing::Fixed(Px(10.0)))
                .with_margin(margin),
            2,
        )
    };
    let tree = LayoutTree::new(
        vec![
            root,
            fixed_child(kpui_types::Edges::new(Px(0.0), Px(-15.0), Px(0.0), Px(0.0))),
            fixed_child(kpui_types::Edges::new(Px(0.0), Px(10.0), Px(0.0), Px(0.0))),
            fixed_child(kpui_types::Edges::new(Px(0.0), Px(0.0), Px(0.0), Px(5.0))),
        ],
        0,
    )
    .unwrap();
    let constraints = Constraints::tight(Size::new(Px(30.0), Px(20.0))).unwrap();
    let result = LayoutEngine::default()
        .layout(&tree, constraints, ScaleFactor::new(1.5).unwrap(), None)
        .unwrap();
    assert_eq!(result.logical_origins()[1][0], 0.0);
    assert_eq!(result.logical_origins()[2][0], -5.0);
    assert_eq!(result.logical_origins()[3][0], 20.0);
    assert!(result.logical_origins()[2][0] < result.logical_origins()[1][0] + 10.0);
}

/// Confirms RTL weighted flex space distribution retains a shared edge at fractional DPI.
#[test]
fn rtl_weighted_flex_distribution_shares_fractional_dpi_edge() {
    for dpi in [1.25, 1.5, 1.75] {
        let root = LayoutNode::new(Size::new(Px(0.0), Px(0.0)))
            .with_style(
                LayoutStyle::new()
                    .with_display(DisplayMode::FlexRow)
                    .with_width(Sizing::Fixed(Px(100.0)))
                    .with_height(Sizing::Fixed(Px(20.0)))
                    .with_padding(kpui_types::Edges::new(Px(0.0), Px(1.0), Px(0.0), Px(1.0))),
                1,
            )
            .with_direction(WritingDirection::RightToLeft)
            .with_children(vec![1, 2]);
        let child = |weight| {
            LayoutNode::new(Size::new(Px(0.0), Px(10.0))).with_style(
                LayoutStyle::new()
                    .with_width(Sizing::Grow {
                        weight,
                        min: Some(Px(0.0)),
                        max: None,
                    })
                    .with_height(Sizing::Fixed(Px(10.0))),
                2,
            )
        };
        let tree = LayoutTree::new(vec![root, child(1.0), child(2.0)], 0).unwrap();
        let constraints = Constraints::tight(Size::new(Px(100.0), Px(20.0))).unwrap();
        let result = LayoutEngine::default()
            .layout(&tree, constraints, ScaleFactor::new(dpi).unwrap(), None)
            .unwrap();
        let left = result.physical_bounds()[2];
        let right = result.physical_bounds()[1];
        assert!(right.origin.x.0 > left.origin.x.0);
        assert_eq!(left.origin.x.0 + left.size.width.0, right.origin.x.0);
        assert!(result.boxes()[1].width < result.boxes()[2].width);
    }
}

/// Confirms layout validation continues to reject negative gap and padding values.
#[test]
fn negative_gap_and_padding_remain_invalid_layout_inputs() {
    for style in [
        LayoutStyle::new().with_gap(Px(-1.0)),
        LayoutStyle::new().with_padding(kpui_types::Edges::all(Px(-1.0))),
    ] {
        let tree = LayoutTree::new(
            vec![LayoutNode::new(Size::new(Px(0.0), Px(0.0))).with_style(style, 1)],
            0,
        )
        .unwrap();
        let constraints = Constraints::tight(Size::new(Px(10.0), Px(10.0))).unwrap();
        assert_eq!(
            LayoutEngine::default()
                .layout(&tree, constraints, ScaleFactor::STANDARD_1X, None)
                .unwrap_err(),
            LayoutError::ConstraintViolation
        );
    }
}
