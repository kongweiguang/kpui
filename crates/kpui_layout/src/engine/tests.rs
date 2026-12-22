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
