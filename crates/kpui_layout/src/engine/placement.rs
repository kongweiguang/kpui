// @author kongweiguang

//! Pass 4 cross-axis and scrollbar convergence plus pass 5 shared-edge placement.

use super::text::remeasure_scroll_text;
use super::{LayoutTree, NodeState};
use crate::LayoutError;
use crate::scrollbar::auto_first_pass;
use crate::snapping::{snap_partition_edges, snap_partition_edges_anchored};
use kpui_style::{DisplayMode, ScrollGutterPolicy, Sizing};
use kpui_text::TextBackend;
use kpui_types::{DevicePx, Point, Px, Rect, ScaleFactor, Size};

/// Resolves cross-axis dimensions, baselines, and stateless `AutoFirstPass` scrollbars.
pub(super) fn align_cross_axis(
    tree: &LayoutTree,
    preorder: &[usize],
    states: &mut [NodeState],
    scale_factor: ScaleFactor,
    backend: Option<&dyn TextBackend>,
) -> Result<(), LayoutError> {
    for index in preorder.iter().rev().copied() {
        let node = &tree.nodes[index];
        if node.style.display() == DisplayMode::Scroll {
            resolve_scrollbar(tree, index, states, scale_factor, backend)?;
        }
        align_container(index, node, states)?;
    }
    Ok(())
}

/// Runs the full-width trial and retains the narrow measurement exactly once on overflow.
fn resolve_scrollbar(
    tree: &LayoutTree,
    index: usize,
    states: &mut [NodeState],
    scale_factor: ScaleFactor,
    backend: Option<&dyn TextBackend>,
) -> Result<(), LayoutError> {
    let node = &tree.nodes[index];
    let full_height = content_height(node, states);
    let padding = node.style.padding();
    let width = (states[index].width - padding.left.0 - padding.right.0).max(0.0);
    let height = (states[index].height - padding.top.0 - padding.bottom.0).max(0.0);
    let visible = match node.style.scroll_gutter() {
        ScrollGutterPolicy::Reserved | ScrollGutterPolicy::Overlay => full_height > height,
        ScrollGutterPolicy::AutoFirstPass => {
            let descendants = descendants(tree, index);
            let resolution = auto_first_pass(
                width,
                height,
                node.scrollbar_width.0,
                full_height,
                |reduced_width| {
                    remeasure_scroll_text(
                        tree,
                        states,
                        &descendants,
                        reduced_width,
                        scale_factor,
                        backend,
                    )?;
                    Ok(content_height(node, states))
                },
            )?;
            resolution.visible
        }
        _ => return Err(LayoutError::ScrollbarFeedbackExhausted),
    };
    states[index].scrollbar_visible = visible;
    states[index].parent_observed = states[index]
        .parent_observed
        .union(crate::LayoutDeps::SCROLLBAR_VISIBILITY);
    Ok(())
}

/// Aligns baselines and updates fit-content cross-axis sizes from final child measurements.
fn align_container(
    index: usize,
    node: &super::LayoutNode,
    states: &mut [NodeState],
) -> Result<(), LayoutError> {
    let children = &node.children;
    let padding = node.style.padding();
    match node.style.display() {
        DisplayMode::FlexRow => align_row(index, node, states)?,
        DisplayMode::FlexCol | DisplayMode::Scroll => {
            if matches!(node.style.width(), Sizing::FitContent) {
                let child_width = children
                    .iter()
                    .map(|child| states[*child].width)
                    .fold(0.0_f32, f32::max);
                states[index].width = child_width + padding.left.0 + padding.right.0;
            }
            if matches!(node.style.height(), Sizing::FitContent) {
                let total = children
                    .iter()
                    .map(|child| states[*child].height)
                    .sum::<f32>()
                    + node.style.gap().0 * children.len().saturating_sub(1) as f32
                    + padding.top.0
                    + padding.bottom.0;
                states[index].height = total;
            }
            align_column_baselines(index, node, states);
        }
        DisplayMode::Stack
        | DisplayMode::Overlay
        | DisplayMode::Absolute
        | DisplayMode::Custom(_) => {
            align_overlay(index, node, states)?;
        }
        _ => return Err(LayoutError::InvalidCustomOutput),
    }
    let current = &states[index];
    if !valid_size(current.width) || !valid_size(current.height) {
        return Err(LayoutError::ConstraintViolation);
    }
    Ok(())
}

/// Applies first and last baseline alignment across a flex row.
fn align_row(
    parent: usize,
    node: &super::LayoutNode,
    states: &mut [NodeState],
) -> Result<(), LayoutError> {
    let Some(first_target) = node
        .children
        .iter()
        .map(|child| states[*child].first_baseline)
        .reduce(f32::max)
    else {
        return Ok(());
    };
    let last_target = node
        .children
        .iter()
        .map(|child| states[*child].last_baseline)
        .fold(0.0_f32, f32::max);
    let mut bottom = 0.0_f32;
    for child in &node.children {
        let offset = (first_target - states[*child].first_baseline).max(0.0);
        states[*child].y += offset;
        bottom = bottom.max(states[*child].y + states[*child].height);
        states[*child].parent_observed = states[*child]
            .parent_observed
            .union(crate::LayoutDeps::FIRST_BASELINE)
            .union(crate::LayoutDeps::LAST_BASELINE);
    }
    if matches!(node.style.height(), Sizing::FitContent) {
        states[parent].height = bottom + node.style.padding().bottom.0;
    }
    states[parent].first_baseline = first_target;
    states[parent].last_baseline = last_target;
    Ok(())
}

/// Carries first and last baselines through a vertical sequence.
fn align_column_baselines(parent: usize, node: &super::LayoutNode, states: &mut [NodeState]) {
    if let Some(first) = node.children.first() {
        states[parent].first_baseline = states[*first].y + states[*first].first_baseline;
    }
    if let Some(last) = node.children.last() {
        states[parent].last_baseline = states[*last].y + states[*last].last_baseline;
    }
}

/// Resolves fit-content stack and overlay cross axes from the farthest child edge.
fn align_overlay(
    parent: usize,
    node: &super::LayoutNode,
    states: &mut [NodeState],
) -> Result<(), LayoutError> {
    let right = node
        .children
        .iter()
        .map(|child| states[*child].x + states[*child].width)
        .fold(0.0_f32, f32::max);
    let bottom = node
        .children
        .iter()
        .map(|child| states[*child].y + states[*child].height)
        .fold(0.0_f32, f32::max);
    if !right.is_finite() || !bottom.is_finite() {
        return Err(LayoutError::ConstraintViolation);
    }
    if matches!(node.style.width(), Sizing::FitContent) {
        states[parent].width = right + node.style.padding().right.0;
    }
    if matches!(node.style.height(), Sizing::FitContent) {
        states[parent].height = bottom + node.style.padding().bottom.0;
    }
    Ok(())
}

/// Computes the direct-child block extent for the first scrollbar trial and second result.
fn content_height(node: &super::LayoutNode, states: &[NodeState]) -> f32 {
    match node.style.display() {
        DisplayMode::FlexCol | DisplayMode::Scroll => {
            node.children
                .iter()
                .map(|child| states[*child].height)
                .sum::<f32>()
                + node.style.gap().0 * node.children.len().saturating_sub(1) as f32
        }
        _ => node
            .children
            .iter()
            .map(|child| states[*child].y + states[*child].height)
            .fold(0.0_f32, f32::max),
    }
}

/// Gathers a scroll subtree iteratively so one narrow trial can re-shape every text descendant.
fn descendants(tree: &LayoutTree, root: usize) -> Vec<usize> {
    let mut result = Vec::new();
    let mut stack = tree.nodes[root].children.clone();
    while let Some(index) = stack.pop() {
        result.push(index);
        stack.extend(tree.nodes[index].children.iter().copied());
    }
    result
}

/// Runs pass 5 and derives finite logical extents plus shared physical sibling edges.
pub(super) fn place_and_snap(
    tree: &LayoutTree,
    states: &mut [NodeState],
    scale_factor: ScaleFactor,
) -> Result<Vec<Rect<DevicePx>>, LayoutError> {
    let parents = parent_indices(tree)?;
    for index in tree.preorder.iter().copied() {
        if let Some(parent) = parents[index] {
            states[index].x += states[parent].x;
            states[index].y += states[parent].y;
        }
        validate_derived_rect(&states[index])?;
    }
    let mut physical = vec![Rect::default(); states.len()];
    let root = tree.root;
    physical[root] = snap_rect(scale_factor, &states[root])?;
    for parent in tree.preorder.iter().copied() {
        match tree.nodes[parent].style.display() {
            DisplayMode::FlexRow => {
                snap_row_children(tree, parent, states, scale_factor, &mut physical)?;
            }
            DisplayMode::FlexCol | DisplayMode::Scroll => {
                snap_column_children(tree, parent, states, scale_factor, &mut physical)?;
            }
            _ => snap_independent_children(tree, parent, states, scale_factor, &mut physical)?,
        }
    }
    Ok(physical)
}

/// Snaps a row's cumulative widths once and reuses each shared edge for both neighbors.
fn snap_row_children(
    tree: &LayoutTree,
    parent: usize,
    states: &[NodeState],
    scale: ScaleFactor,
    physical: &mut [Rect<DevicePx>],
) -> Result<(), LayoutError> {
    let children = &tree.nodes[parent].children;
    let gap = tree.nodes[parent].style.gap().0;
    let terminal =
        Px(states[parent].x + states[parent].width - tree.nodes[parent].style.padding().right.0);
    let edges = snap_axis_partition(children, states, gap, terminal, scale, true)?;
    for (position, child) in children.iter().copied().enumerate() {
        let (left, right) = edges[position];
        let top = scale
            .snap_edge(f64::from(states[child].y))
            .map_err(|_| LayoutError::ConstraintViolation)?;
        let bottom = scale
            .snap_edge(f64::from(states[child].y) + f64::from(states[child].height))
            .map_err(|_| LayoutError::ConstraintViolation)?;
        physical[child] = device_rect(left, top, right, bottom)?;
    }
    Ok(())
}

/// Snaps a column's cumulative heights once and shares every vertical boundary.
fn snap_column_children(
    tree: &LayoutTree,
    parent: usize,
    states: &[NodeState],
    scale: ScaleFactor,
    physical: &mut [Rect<DevicePx>],
) -> Result<(), LayoutError> {
    let children = &tree.nodes[parent].children;
    let gap = tree.nodes[parent].style.gap().0;
    let terminal =
        Px(states[parent].y + states[parent].height - tree.nodes[parent].style.padding().bottom.0);
    let edges = snap_axis_partition(children, states, gap, terminal, scale, false)?;
    for (position, child) in children.iter().copied().enumerate() {
        let (top, bottom) = edges[position];
        let left = scale
            .snap_edge(f64::from(states[child].x))
            .map_err(|_| LayoutError::ConstraintViolation)?;
        let right = scale
            .snap_edge(f64::from(states[child].x) + f64::from(states[child].width))
            .map_err(|_| LayoutError::ConstraintViolation)?;
        physical[child] = device_rect(left, top, right, bottom)?;
    }
    Ok(())
}

/// Builds a single gap-consistent main-axis partition so zero gaps never shift sibling edge indices.
fn snap_axis_partition(
    children: &[usize],
    states: &[NodeState],
    gap: f32,
    terminal: Px,
    scale: ScaleFactor,
    horizontal: bool,
) -> Result<Vec<(DevicePx, DevicePx)>, LayoutError> {
    if children.is_empty() {
        return Ok(Vec::new());
    }
    let has_gap = gap > 0.0;
    let start_coord = |index: usize| {
        if horizontal {
            states[index].x
        } else {
            states[index].y
        }
    };
    let extent = |index: usize| {
        if horizontal {
            states[index].width
        } else {
            states[index].height
        }
    };
    let start = Px(start_coord(children[0]));
    let span_cap = if has_gap {
        children.len() * 2
    } else {
        children.len()
    };
    let mut spans = Vec::with_capacity(span_cap);
    for (position, child) in children.iter().enumerate() {
        spans.push(Px(extent(*child)));
        if has_gap && position + 1 < children.len() {
            spans.push(Px(gap));
        }
    }
    let last = children[children.len() - 1];
    let fills_parent = (start_coord(last) + extent(last) - terminal.0).abs() <= 1e-4;
    let mut edges = Vec::new();
    if fills_parent {
        snap_partition_edges_anchored(scale, start, &spans, terminal, &mut edges)?;
    } else {
        snap_partition_edges(scale, start, &spans, &mut edges)?;
    }
    let stride = if has_gap { 2 } else { 1 };
    let mut pairs = Vec::with_capacity(children.len());
    for position in 0..children.len() {
        let edge_index = position * stride;
        pairs.push((edges[edge_index], edges[edge_index + 1]));
    }
    Ok(pairs)
}

/// Snaps overlapping and absolute child rectangles independently at their shared logical edges.
fn snap_independent_children(
    tree: &LayoutTree,
    parent: usize,
    states: &[NodeState],
    scale: ScaleFactor,
    physical: &mut [Rect<DevicePx>],
) -> Result<(), LayoutError> {
    for child in &tree.nodes[parent].children {
        physical[*child] = snap_rect(scale, &states[*child])?;
    }
    Ok(())
}

/// Converts one already validated node rectangle using shared logical edge arithmetic.
fn snap_rect(scale: ScaleFactor, state: &NodeState) -> Result<Rect<DevicePx>, LayoutError> {
    scale
        .snap_rect_to_device(Rect::from_xywh(state.x, state.y, state.width, state.height))
        .map_err(|_| LayoutError::ConstraintViolation)
}

/// Creates non-negative physical size from two shared edges with checked subtraction.
fn device_rect(
    left: DevicePx,
    top: DevicePx,
    right: DevicePx,
    bottom: DevicePx,
) -> Result<Rect<DevicePx>, LayoutError> {
    let width = right
        .0
        .checked_sub(left.0)
        .ok_or(LayoutError::ConstraintViolation)?;
    let height = bottom
        .0
        .checked_sub(top.0)
        .ok_or(LayoutError::ConstraintViolation)?;
    if width < 0 || height < 0 {
        return Err(LayoutError::ConstraintViolation);
    }
    Ok(Rect {
        origin: Point::new(left, top),
        size: Size::new(DevicePx(width), DevicePx(height)),
    })
}

/// Builds a unique child-to-parent map for iterative absolute coordinate accumulation.
fn parent_indices(tree: &LayoutTree) -> Result<Vec<Option<usize>>, LayoutError> {
    let mut parents = vec![None; tree.nodes.len()];
    for (parent, node) in tree.nodes.iter().enumerate() {
        for child in &node.children {
            if parents[*child].replace(parent).is_some() {
                return Err(LayoutError::CyclicMeasureDependency);
            }
        }
    }
    Ok(parents)
}

/// Validates each logical origin, size, and derived terminal edge before physical snapping.
fn validate_derived_rect(state: &NodeState) -> Result<(), LayoutError> {
    let right = f64::from(state.x) + f64::from(state.width);
    let bottom = f64::from(state.y) + f64::from(state.height);
    let values = [state.x, state.y, state.width, state.height];
    if values.iter().any(|value| !value.is_finite())
        || !right.is_finite()
        || !bottom.is_finite()
        || right.abs() > f64::from(kpui_types::MAX_LAYOUT_EXTENT_PX)
        || bottom.abs() > f64::from(kpui_types::MAX_LAYOUT_EXTENT_PX)
        || !valid_size(state.width)
        || !valid_size(state.height)
    {
        return Err(LayoutError::ConstraintViolation);
    }
    Ok(())
}

/// Validates a finite non-negative output size against the shared domain.
fn valid_size(value: f32) -> bool {
    value.is_finite() && (0.0..=kpui_types::MAX_LAYOUT_EXTENT_PX).contains(&value)
}
