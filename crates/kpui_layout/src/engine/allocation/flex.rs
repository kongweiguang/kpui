// @author kongweiguang

//! Flex axis solving, free-space distribution, and cross-axis placement.

use super::sizing::resolve_child_axis;
use super::{ChildAllocation, LayoutNode, NodeState, flex_specs, set_child};
use crate::solver::{FlexSolverScratch, solve_flex_water_filling_f64_with_scratch};
use crate::{LayoutDeps, LayoutError};
use kpui_style::{AlignItems, JustifyContent, Sizing};
use kpui_types::{Px, Size};

/// Solves row widths first so paragraph shaping receives its final cross-axis width.
pub(super) fn allocate_flex_row(
    node: &LayoutNode,
    nodes: &[LayoutNode],
    states: &mut [NodeState],
    inner_width: f32,
    inner_height: f32,
    scratch: &mut FlexSolverScratch,
) -> Result<(), LayoutError> {
    let (target, gap_total, margin_total) = axis_totals(node, nodes, inner_width, true);
    let specs = flex_specs(&node.children, nodes, states, true, inner_width)?;
    let mut widths = Vec::new();
    solve_flex_water_filling_f64_with_scratch(target, &specs, &mut widths, scratch)?;
    let free = f64::from(inner_width) - gap_total - margin_total - sum(&widths);
    let (leading, extra_gap) =
        distribute_free_space(node.style.justify_content(), widths.len(), free);
    place_row_children(
        node,
        nodes,
        states,
        super::AxisPlacement {
            inner: Size::new(Px(inner_width), Px(inner_height)),
            extents: &widths,
            leading,
            extra_gap,
        },
    )
}

/// Solves column heights and assigns cross widths before text shaping.
pub(super) fn allocate_flex_column(
    node: &LayoutNode,
    nodes: &[LayoutNode],
    states: &mut [NodeState],
    inner_width: f32,
    inner_height: f32,
    scratch: &mut FlexSolverScratch,
) -> Result<(), LayoutError> {
    let (target, gap_total, margin_total) = axis_totals(node, nodes, inner_height, false);
    let specs = flex_specs(&node.children, nodes, states, false, inner_height)?;
    let mut heights = Vec::new();
    solve_flex_water_filling_f64_with_scratch(target, &specs, &mut heights, scratch)?;
    let free = f64::from(inner_height) - gap_total - margin_total - sum(&heights);
    let (leading, extra_gap) =
        distribute_free_space(node.style.justify_content(), heights.len(), free);
    place_column_children(
        node,
        nodes,
        states,
        super::AxisPlacement {
            inner: Size::new(Px(inner_width), Px(inner_height)),
            extents: &heights,
            leading,
            extra_gap,
        },
    )
}

/// Computes solver space after signed margins and non-negative gaps are reserved.
fn axis_totals(
    node: &LayoutNode,
    nodes: &[LayoutNode],
    available: f32,
    horizontal: bool,
) -> (f64, f64, f64) {
    let children = &node.children;
    let gap_total = f64::from(node.style.gap().0) * children.len().saturating_sub(1) as f64;
    let margin_total = children
        .iter()
        .map(|child| {
            let margin = nodes[*child].style.margin();
            if horizontal {
                f64::from(margin.left.0) + f64::from(margin.right.0)
            } else {
                f64::from(margin.top.0) + f64::from(margin.bottom.0)
            }
        })
        .sum::<f64>();
    (
        (f64::from(available) - gap_total - margin_total).max(0.0),
        gap_total,
        margin_total,
    )
}

/// Returns leading and inter-item free space; negative free space packs from start.
pub(super) fn distribute_free_space(mode: JustifyContent, count: usize, free: f64) -> (f64, f64) {
    if count == 0 || !free.is_finite() || free <= 0.0 {
        return (0.0, 0.0);
    }
    match mode {
        JustifyContent::Start => (0.0, 0.0),
        JustifyContent::End => (free, 0.0),
        JustifyContent::Center => (free * 0.5, 0.0),
        JustifyContent::SpaceBetween if count > 1 => (0.0, free / (count - 1) as f64),
        JustifyContent::SpaceAround => {
            let between = free / count as f64;
            (between * 0.5, between)
        }
        JustifyContent::SpaceEvenly => {
            let between = free / (count + 1) as f64;
            (between, between)
        }
        _ => (0.0, 0.0),
    }
}

/// Aligns an auto-sized child in one cross-axis slot and returns offset plus final extent.
pub(in crate::engine) fn resolve_cross(
    align: AlignItems,
    sizing: Sizing,
    available: f32,
    margin_start: f32,
    margin_end: f32,
    natural: f32,
    reverse: bool,
) -> (f64, f32) {
    let stretch = align == AlignItems::Stretch && sizing == Sizing::FitContent;
    let extent = if stretch {
        (available - margin_start - margin_end).max(0.0)
    } else {
        natural
    };
    let start = if reverse {
        f64::from(available - margin_end - extent)
    } else {
        f64::from(margin_start)
    };
    let offset = match align {
        AlignItems::End if reverse => f64::from(margin_start),
        AlignItems::End => f64::from(available - margin_end - extent),
        AlignItems::Center => {
            f64::from(margin_start)
                + f64::from(available - margin_start - margin_end - extent) * 0.5
        }
        AlignItems::Start | AlignItems::Stretch | AlignItems::Baseline => start,
        _ => start,
    };
    (offset, extent)
}

/// Places row children with one signed cumulative cursor and shared margin/gap arithmetic.
fn place_row_children(
    node: &LayoutNode,
    nodes: &[LayoutNode],
    states: &mut [NodeState],
    placement: super::AxisPlacement<'_>,
) -> Result<(), LayoutError> {
    let inner_width = placement.inner.width.0;
    let inner_height = placement.inner.height.0;
    let widths = placement.extents;
    let leading = placement.leading;
    let extra_gap = placement.extra_gap;
    let padding = node.style.padding();
    let rtl = node.direction == crate::WritingDirection::RightToLeft;
    let sign = if rtl { -1.0 } else { 1.0 };
    let mut cursor = if rtl {
        f64::from(padding.left.0) + f64::from(inner_width) - leading
    } else {
        f64::from(padding.left.0) + leading
    };
    for (position, (child, width)) in node.children.iter().zip(widths).enumerate() {
        let child_node = &nodes[*child];
        let margin = child_node.style.margin();
        let child_width = *width as f32;
        let child_x = if rtl {
            cursor -= f64::from(margin.right.0) + f64::from(child_width);
            let origin = cursor;
            cursor -= f64::from(margin.left.0);
            origin
        } else {
            cursor += f64::from(margin.left.0);
            let origin = cursor;
            cursor += f64::from(child_width) + f64::from(margin.right.0);
            origin
        };
        let natural_height = resolve_child_axis(
            child_node.style.height(),
            states[*child].min_height,
            states[*child].max_height,
            inner_height,
            Some(child_width),
            false,
        )?;
        let (cross, child_height) = resolve_cross(
            node.style.align_items(),
            child_node.style.height(),
            inner_height,
            margin.top.0,
            margin.bottom.0,
            natural_height,
            false,
        );
        set_child(
            states,
            *child,
            ChildAllocation::new(
                [child_x, f64::from(padding.top.0) + cross],
                Size::new(Px(child_width), Px(child_height)),
                Size::new(Px(inner_width), Px(inner_height)),
            ),
        )?;
        observe_child(states, *child);
        if position + 1 < widths.len() {
            cursor += sign * (f64::from(node.style.gap().0) + extra_gap);
        }
    }
    Ok(())
}

/// Places column children with cumulative vertical edges and pre-shape cross widths.
fn place_column_children(
    node: &LayoutNode,
    nodes: &[LayoutNode],
    states: &mut [NodeState],
    placement: super::AxisPlacement<'_>,
) -> Result<(), LayoutError> {
    let inner_width = placement.inner.width.0;
    let inner_height = placement.inner.height.0;
    let heights = placement.extents;
    let leading = placement.leading;
    let extra_gap = placement.extra_gap;
    let padding = node.style.padding();
    let reverse = node.direction == crate::WritingDirection::RightToLeft;
    let mut cursor = f64::from(padding.top.0) + leading;
    for (position, (child, height)) in node.children.iter().zip(heights).enumerate() {
        let child_node = &nodes[*child];
        let margin = child_node.style.margin();
        cursor += f64::from(margin.top.0);
        let child_height = *height as f32;
        let natural_width = resolve_child_axis(
            child_node.style.width(),
            states[*child].min_width,
            states[*child].max_width,
            inner_width,
            Some(child_height),
            true,
        )?;
        let (cross, child_width) = resolve_cross(
            node.style.align_items(),
            child_node.style.width(),
            inner_width,
            margin.left.0,
            margin.right.0,
            natural_width,
            reverse,
        );
        set_child(
            states,
            *child,
            ChildAllocation::new(
                [f64::from(padding.left.0) + cross, cursor],
                Size::new(Px(child_width), Px(child_height)),
                Size::new(Px(inner_width), Px(inner_height)),
            ),
        )?;
        observe_child(states, *child);
        cursor += f64::from(child_height) + f64::from(margin.bottom.0);
        if position + 1 < heights.len() {
            cursor += f64::from(node.style.gap().0) + extra_gap;
        }
    }
    Ok(())
}

/// Records the resolved dimensions consumed by the parent allocation pass.
fn observe_child(states: &mut [NodeState], child: usize) {
    states[child].parent_observed = states[child]
        .parent_observed
        .union(LayoutDeps::RESOLVED_WIDTH)
        .union(LayoutDeps::RESOLVED_HEIGHT);
}

/// Sums solved extents in `f64` to retain a stable free-space residual.
fn sum(values: &[f64]) -> f64 {
    values.iter().copied().sum()
}

#[cfg(test)]
mod tests {
    use super::{distribute_free_space, resolve_cross};
    use kpui_style::{AlignItems, JustifyContent, Sizing};

    /// Locks each positive-free-space distribution tuple as `(leading, added gap)`.
    #[test]
    fn justify_modes_distribute_free_space_and_handle_single_items() {
        let cases = [
            (JustifyContent::Start, (0.0, 0.0)),
            (JustifyContent::End, (60.0, 0.0)),
            (JustifyContent::Center, (30.0, 0.0)),
            (JustifyContent::SpaceBetween, (0.0, 30.0)),
            (JustifyContent::SpaceAround, (10.0, 20.0)),
            (JustifyContent::SpaceEvenly, (15.0, 15.0)),
        ];
        for (mode, expected) in cases {
            assert_eq!(distribute_free_space(mode, 3, 60.0), expected);
            assert_eq!(distribute_free_space(mode, 0, 60.0), (0.0, 0.0));
            assert_eq!(distribute_free_space(mode, 3, -1.0), (0.0, 0.0));
        }
        assert_eq!(
            distribute_free_space(JustifyContent::SpaceBetween, 1, 60.0),
            (0.0, 0.0)
        );
        assert_eq!(
            distribute_free_space(JustifyContent::SpaceAround, 1, 60.0),
            (30.0, 60.0)
        );
        assert_eq!(
            distribute_free_space(JustifyContent::SpaceEvenly, 1, 60.0),
            (30.0, 30.0)
        );
    }

    /// Checks start, end, center, stretch, and baseline cross-axis positions.
    #[test]
    fn align_modes_resolve_every_cross_axis_policy() {
        let cases = [
            (AlignItems::Start, (10.0, 30.0)),
            (AlignItems::End, (50.0, 30.0)),
            (AlignItems::Center, (30.0, 30.0)),
            (AlignItems::Stretch, (10.0, 70.0)),
            (AlignItems::Baseline, (10.0, 30.0)),
        ];
        for (mode, expected) in cases {
            assert_eq!(
                resolve_cross(mode, Sizing::FitContent, 100.0, 10.0, 20.0, 30.0, false),
                expected
            );
        }
        let fixed = Sizing::Fixed(kpui_types::Px(30.0));
        assert_eq!(
            resolve_cross(AlignItems::Start, fixed, 100.0, 10.0, 20.0, 30.0, true),
            (50.0, 30.0)
        );
        assert_eq!(
            resolve_cross(AlignItems::End, fixed, 100.0, 10.0, 20.0, 30.0, true),
            (10.0, 30.0)
        );
    }
}
