// @author kongweiguang

//! Post-shape column main-axis reflow using measured paragraph heights.

use super::flex::distribute_free_space;
use super::sizing::make_flex_spec;
use super::{AxisPlacement, ChildAllocation, LayoutTree, NodeState, set_child};
use crate::solver::{FlexSolverScratch, solve_flex_water_filling_f64_with_scratch};
use crate::{LayoutError, valid_extent};
use kpui_style::{DisplayMode, ScrollGutterPolicy};
use kpui_types::{Px, Size};

/// Repositions column children after shaped paragraphs replace provisional text heights.
pub(in crate::engine) fn reflow_columns_after_shaping(
    tree: &LayoutTree,
    preorder: &[usize],
    states: &mut [NodeState],
    scratch: &mut FlexSolverScratch,
) -> Result<(), LayoutError> {
    for parent in preorder.iter().copied() {
        let node = &tree.nodes[parent];
        if matches!(
            node.style.display(),
            DisplayMode::FlexCol | DisplayMode::Scroll
        ) {
            reflow_column(tree, parent, states, scratch)?;
        }
    }
    Ok(())
}

/// Recomputes a column's final item sizes, justification, and cumulative vertical positions.
fn reflow_column(
    tree: &LayoutTree,
    parent: usize,
    states: &mut [NodeState],
    scratch: &mut FlexSolverScratch,
) -> Result<(), LayoutError> {
    let node = &tree.nodes[parent];
    let nodes = &tree.nodes;
    let padding = node.style.padding();
    let gutter = if node.style.display() == DisplayMode::Scroll
        && node.style.scroll_gutter() == ScrollGutterPolicy::Reserved
    {
        node.scrollbar_width.0
    } else {
        0.0
    };
    let inner_width = (states[parent].width - padding.left.0 - padding.right.0 - gutter).max(0.0);
    let inner_height = (states[parent].height - padding.top.0 - padding.bottom.0).max(0.0);
    if !valid_extent(inner_width) || !valid_extent(inner_height) {
        return Err(LayoutError::ConstraintViolation);
    }
    let (target, gaps, margins) = column_budget(node, nodes, inner_height);
    let specs = post_shape_specs(node, nodes, states, inner_height)?;
    let mut heights = Vec::new();
    solve_flex_water_filling_f64_with_scratch(target, &specs, &mut heights, scratch)?;
    let free = f64::from(inner_height) - gaps - margins - heights.iter().sum::<f64>();
    let (leading, extra_gap) =
        distribute_free_space(node.style.justify_content(), heights.len(), free);
    place_column(
        node,
        nodes,
        states,
        AxisPlacement {
            inner: Size::new(Px(inner_width), Px(inner_height)),
            extents: &heights,
            leading,
            extra_gap,
        },
    )
}

/// Rebuilds flex specs with post-shape height as the intrinsic base for each child.
fn post_shape_specs(
    node: &super::LayoutNode,
    nodes: &[super::LayoutNode],
    states: &[NodeState],
    available: f32,
) -> Result<Vec<crate::solver::FlexItemSpec64>, LayoutError> {
    let mut specs = Vec::with_capacity(node.children.len());
    for child in &node.children {
        let state = &states[*child];
        specs.push(make_flex_spec(
            nodes[*child].style.height(),
            state.min_height,
            state.height,
            available,
            state.width,
            false,
        )?);
    }
    Ok(specs)
}

/// Computes the signed margin and gap budget consumed before flex solving.
fn column_budget(
    node: &super::LayoutNode,
    nodes: &[super::LayoutNode],
    available: f32,
) -> (f64, f64, f64) {
    let count = node.children.len();
    let gaps = f64::from(node.style.gap().0) * count.saturating_sub(1) as f64;
    let margins = node
        .children
        .iter()
        .map(|child| {
            let margin = nodes[*child].style.margin();
            f64::from(margin.top.0) + f64::from(margin.bottom.0)
        })
        .sum::<f64>();
    (
        (f64::from(available) - gaps - margins).max(0.0),
        gaps,
        margins,
    )
}

/// Applies final column positions while preserving the widths assigned before text shaping.
fn place_column(
    node: &super::LayoutNode,
    nodes: &[super::LayoutNode],
    states: &mut [NodeState],
    placement: AxisPlacement<'_>,
) -> Result<(), LayoutError> {
    let inner_width = placement.inner.width.0;
    let inner_height = placement.inner.height.0;
    let heights = placement.extents;
    let leading = placement.leading;
    let extra_gap = placement.extra_gap;
    let padding = node.style.padding();
    let mut cursor = f64::from(padding.top.0) + leading;
    for (position, (child, height)) in node.children.iter().zip(heights).enumerate() {
        let margin = nodes[*child].style.margin();
        cursor += f64::from(margin.top.0);
        let child_height = *height as f32;
        if !valid_extent(child_height) {
            return Err(LayoutError::ConstraintViolation);
        }
        let child_x = states[*child].x;
        let child_width = states[*child].width;
        set_child(
            states,
            *child,
            ChildAllocation::new(
                [child_x, cursor],
                Size::new(Px(child_width), Px(child_height)),
                Size::new(Px(inner_width), Px(inner_height)),
            ),
        )?;
        states[*child].parent_observed = states[*child]
            .parent_observed
            .union(crate::LayoutDeps::RESOLVED_HEIGHT);
        cursor += f64::from(child_height) + f64::from(margin.bottom.0);
        if position + 1 < heights.len() {
            cursor += f64::from(node.style.gap().0) + extra_gap;
        }
    }
    Ok(())
}
