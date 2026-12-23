// @author kongweiguang

//! Pass 1: bottom-up intrinsic widths with indefinite percentages treated as fit-content.

use super::{LayoutNode, LayoutTree, NodeState};
use crate::{LayoutDeps, LayoutError};
use kpui_style::{DisplayMode, Sizing};
use kpui_types::MAX_LAYOUT_EXTENT_PX;

/// Computes minimum and maximum intrinsic sizes in reverse preorder without recursion.
pub(super) fn measure_intrinsics(
    tree: &LayoutTree,
    preorder: &[usize],
    states: &mut [NodeState],
) -> Result<(), LayoutError> {
    for index in preorder.iter().rev().copied() {
        let node = &tree.nodes[index];
        let padding = node.style.padding();
        let horizontal_inset = padding.left.0 + padding.right.0;
        let vertical_inset = padding.top.0 + padding.bottom.0;
        let mut child_min_width = 0.0_f32;
        let mut child_max_width = 0.0_f32;
        let mut child_min_height = 0.0_f32;
        let mut child_max_height = 0.0_f32;
        let row = matches!(node.style.display(), DisplayMode::FlexRow);
        let column = matches!(
            node.style.display(),
            DisplayMode::FlexCol | DisplayMode::Scroll
        );
        for (position, child) in node.children.iter().copied().enumerate() {
            let child_state = &states[child];
            let margin = tree.nodes[child].style.margin();
            let outer_min_width = (f64::from(child_state.min_width)
                + f64::from(margin.left.0)
                + f64::from(margin.right.0))
            .max(0.0) as f32;
            let outer_max_width = (f64::from(child_state.max_width)
                + f64::from(margin.left.0)
                + f64::from(margin.right.0))
            .max(0.0) as f32;
            let outer_min_height = (f64::from(child_state.min_height)
                + f64::from(margin.top.0)
                + f64::from(margin.bottom.0))
            .max(0.0) as f32;
            let outer_max_height = (f64::from(child_state.max_height)
                + f64::from(margin.top.0)
                + f64::from(margin.bottom.0))
            .max(0.0) as f32;
            if row {
                child_min_width += outer_min_width;
                child_max_width += outer_max_width;
                child_min_height = child_min_height.max(outer_min_height);
                child_max_height = child_max_height.max(outer_max_height);
            } else if column {
                child_min_width = child_min_width.max(outer_min_width);
                child_max_width = child_max_width.max(outer_max_width);
                child_min_height += outer_min_height;
                child_max_height += outer_max_height;
            } else {
                child_min_width = child_min_width.max(outer_min_width);
                child_max_width = child_max_width.max(outer_max_width);
                child_min_height = child_min_height.max(outer_min_height);
                child_max_height = child_max_height.max(outer_max_height);
            }
            states[child].parent_observed = states[child]
                .parent_observed
                .union(LayoutDeps::MIN_INTRINSIC_WIDTH)
                .union(LayoutDeps::MAX_INTRINSIC_WIDTH);
            if position > 0 && row {
                child_min_width += node.style.gap().0;
                child_max_width += node.style.gap().0;
            } else if position > 0 && column {
                child_min_height += node.style.gap().0;
                child_max_height += node.style.gap().0;
            }
        }
        let own_min_width = node.content_size.width.0.max(child_min_width) + horizontal_inset;
        let own_max_width = node.content_size.width.0.max(child_max_width) + horizontal_inset;
        let own_min_height = node.content_size.height.0.max(child_min_height) + vertical_inset;
        let own_max_height = node.content_size.height.0.max(child_max_height) + vertical_inset;
        let (min_width, max_width) =
            intrinsic_pair(node.style.width(), own_min_width, own_max_width)?;
        let (min_height, max_height) =
            intrinsic_pair(node.style.height(), own_min_height, own_max_height)?;
        states[index].min_width = min_width;
        states[index].max_width = max_width;
        states[index].min_height = min_height;
        states[index].max_height = max_height;
        states[index].direction = node.direction;
        states[index].custom_output = node.custom_output;
    }
    Ok(())
}

/// Resolves indefinite-axis intrinsic contribution without treating Percent as zero.
fn intrinsic_pair(
    sizing: Sizing,
    min_content: f32,
    max_content: f32,
) -> Result<(f32, f32), LayoutError> {
    match sizing {
        Sizing::Fixed(value) => checked_pair(value.0, value.0),
        Sizing::Percent(percent) if percent.is_finite() && percent >= 0.0 => {
            checked_pair(min_content, max_content)
        }
        Sizing::Percent(_) => Err(LayoutError::ConstraintViolation),
        Sizing::MinMax { min, max } if valid_pair(min.0, max.0) => checked_pair(
            min_content.clamp(min.0, max.0),
            max_content.clamp(min.0, max.0),
        ),
        Sizing::Grow { weight, min, max } => {
            if !valid_weight(weight)
                || !min.is_none_or(|value| valid_extent(value.0))
                || !max.is_none_or(|value| valid_extent(value.0))
            {
                return Err(LayoutError::ConstraintViolation);
            }
            let lower = min.map_or(min_content, |value| value.0);
            let upper = max.map_or(max_content, |value| value.0);
            if lower > upper {
                return Err(LayoutError::ConstraintViolation);
            }
            checked_pair(
                min_content.clamp(lower, upper),
                max_content.clamp(lower, upper),
            )
        }
        Sizing::AspectRatio(ratio) if ratio.is_finite() && ratio > 0.0 => {
            checked_pair(min_content, max_content)
        }
        Sizing::AspectRatio(_) => Err(LayoutError::ConstraintViolation),
        Sizing::FitContent | _ => checked_pair(min_content, max_content),
    }
}

/// Validates finite intrinsic results inside the single-box extent domain.
fn checked_pair(minimum: f32, maximum: f32) -> Result<(f32, f32), LayoutError> {
    if !valid_extent(minimum) || !valid_extent(maximum) || minimum > maximum {
        return Err(LayoutError::ConstraintViolation);
    }
    Ok((minimum, maximum))
}

/// Validates a finite non-negative extent.
fn valid_extent(value: f32) -> bool {
    value.is_finite() && (0.0..=MAX_LAYOUT_EXTENT_PX).contains(&value)
}

/// Validates style-layer Grow weight bounds.
fn valid_weight(weight: f32) -> bool {
    weight == 0.0 || (1e-4..=1e6).contains(&weight)
}

/// Validates a closed pair of style extents.
fn valid_pair(minimum: f32, maximum: f32) -> bool {
    valid_extent(minimum) && valid_extent(maximum) && minimum <= maximum
}

/// Validates user-provided node geometry and insets before arithmetic or clamping.
pub(super) fn validate_nodes(nodes: &[LayoutNode]) -> Result<(), LayoutError> {
    for node in nodes {
        let padding = node.style.padding();
        let margin = node.style.margin();
        let values = [
            node.content_size.width.0,
            node.content_size.height.0,
            node.position.x.0,
            node.position.y.0,
            node.scrollbar_width.0,
            node.style.gap().0,
            padding.top.0,
            padding.right.0,
            padding.bottom.0,
            padding.left.0,
            margin.top.0,
            margin.right.0,
            margin.bottom.0,
            margin.left.0,
        ];
        if values
            .iter()
            .any(|value| !value.is_finite() || value.abs() > MAX_LAYOUT_EXTENT_PX)
            || node.scrollbar_width.0 < 0.0
            || node.style.gap().0 < 0.0
            || [
                padding.top.0,
                padding.right.0,
                padding.bottom.0,
                padding.left.0,
            ]
            .iter()
            .any(|value| *value < 0.0)
        {
            return Err(LayoutError::ConstraintViolation);
        }
    }
    Ok(())
}

/// Creates a deterministic preorder with an explicit stack and rejects repeated visits.
pub(super) fn build_preorder(nodes: &[LayoutNode], root: usize) -> Result<Vec<usize>, LayoutError> {
    let mut result = Vec::with_capacity(nodes.len());
    let mut stack = vec![root];
    let mut visited = vec![false; nodes.len()];
    while let Some(index) = stack.pop() {
        if visited[index] {
            return Err(LayoutError::CyclicMeasureDependency);
        }
        visited[index] = true;
        result.push(index);
        for child in nodes[index].children.iter().rev() {
            stack.push(*child);
        }
    }
    if result.len() != nodes.len() {
        return Err(LayoutError::CyclicMeasureDependency);
    }
    Ok(result)
}
