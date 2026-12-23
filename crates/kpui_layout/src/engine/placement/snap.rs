// @author kongweiguang

//! Global logical-edge snapping helpers with reusable sibling scratch storage.

use super::super::{LayoutTree, NodeState};
use crate::LayoutError;
use kpui_types::{DevicePx, Point, Rect, ScaleFactor};

/// Scratch retained across layout calls for non-monotonic signed-margin partitions.
#[derive(Debug, Default)]
pub(in crate::engine) struct SnapScratch {
    pairs: Vec<(DevicePx, DevicePx)>,
}

/// Snaps a row's global child edges and shares an exactly matching terminal edge.
pub(super) fn snap_row_children(
    tree: &LayoutTree,
    parent: usize,
    states: &[NodeState],
    origins: &[[f64; 2]],
    scale: ScaleFactor,
    scratch: &mut SnapScratch,
    physical: &mut [Rect<DevicePx>],
) -> Result<(), LayoutError> {
    let children = &tree.nodes[parent].children;
    snap_axis_partition(children, states, origins, scale, true, scratch)?;
    let terminal = origins[parent][0] + f64::from(states[parent].width)
        - f64::from(tree.nodes[parent].style.padding().right.0);
    if let Some((_, end)) = scratch.pairs.last_mut() {
        let last = children[children.len() - 1];
        let child_end = origins[last][0] + f64::from(states[last].width);
        if (child_end - terminal).abs() <= 1e-4 {
            *end = scale
                .snap_edge(terminal)
                .map_err(|_| LayoutError::ConstraintViolation)?;
        }
    }
    for (position, child) in children.iter().copied().enumerate() {
        let (left, right) = scratch.pairs[position];
        let top = scale
            .snap_edge(origins[child][1])
            .map_err(|_| LayoutError::ConstraintViolation)?;
        let bottom = scale
            .snap_edge(origins[child][1] + f64::from(states[child].height))
            .map_err(|_| LayoutError::ConstraintViolation)?;
        physical[child] = device_rect(left, top, right, bottom)?;
    }
    Ok(())
}

/// Snaps a column's global child edges and shares an exactly matching terminal edge.
pub(super) fn snap_column_children(
    tree: &LayoutTree,
    parent: usize,
    states: &[NodeState],
    origins: &[[f64; 2]],
    scale: ScaleFactor,
    scratch: &mut SnapScratch,
    physical: &mut [Rect<DevicePx>],
) -> Result<(), LayoutError> {
    let children = &tree.nodes[parent].children;
    snap_axis_partition(children, states, origins, scale, false, scratch)?;
    let terminal = origins[parent][1] + f64::from(states[parent].height)
        - f64::from(tree.nodes[parent].style.padding().bottom.0);
    if let Some((_, end)) = scratch.pairs.last_mut() {
        let last = children[children.len() - 1];
        let child_end = origins[last][1] + f64::from(states[last].height);
        if (child_end - terminal).abs() <= 1e-4 {
            *end = scale
                .snap_edge(terminal)
                .map_err(|_| LayoutError::ConstraintViolation)?;
        }
    }
    for (position, child) in children.iter().copied().enumerate() {
        let (top, bottom) = scratch.pairs[position];
        let left = scale
            .snap_edge(origins[child][0])
            .map_err(|_| LayoutError::ConstraintViolation)?;
        let right = scale
            .snap_edge(origins[child][0] + f64::from(states[child].width))
            .map_err(|_| LayoutError::ConstraintViolation)?;
        physical[child] = device_rect(left, top, right, bottom)?;
    }
    Ok(())
}

/// Reuses the engine-owned pair buffer while snapping signed or ordinary child spans.
fn snap_axis_partition(
    children: &[usize],
    states: &[NodeState],
    origins: &[[f64; 2]],
    scale: ScaleFactor,
    horizontal: bool,
    scratch: &mut SnapScratch,
) -> Result<(), LayoutError> {
    scratch.pairs.clear();
    if scratch.pairs.capacity() < children.len() {
        scratch.pairs.reserve(children.len());
    }
    for child in children {
        let axis = usize::from(!horizontal);
        let start = origins[*child][axis];
        let extent = if horizontal {
            f64::from(states[*child].width)
        } else {
            f64::from(states[*child].height)
        };
        let left = scale
            .snap_edge(start)
            .map_err(|_| LayoutError::ConstraintViolation)?;
        let right = scale
            .snap_edge(start + extent)
            .map_err(|_| LayoutError::ConstraintViolation)?;
        scratch.pairs.push((left, right));
    }
    Ok(())
}

/// Snaps overlapping, absolute, and mounted child rectangles in global logical coordinates.
pub(super) fn snap_independent_children(
    tree: &LayoutTree,
    parent: usize,
    states: &[NodeState],
    origins: &[[f64; 2]],
    scale: ScaleFactor,
    physical: &mut [Rect<DevicePx>],
) -> Result<(), LayoutError> {
    for child in &tree.nodes[parent].children {
        physical[*child] = snap_rect(scale, origins[*child], &states[*child])?;
    }
    Ok(())
}

/// Converts a validated logical rectangle from its canonical accumulated origin.
pub(super) fn snap_rect(
    scale: ScaleFactor,
    origin: [f64; 2],
    state: &NodeState,
) -> Result<Rect<DevicePx>, LayoutError> {
    let left = scale
        .snap_edge(origin[0])
        .map_err(|_| LayoutError::ConstraintViolation)?;
    let top = scale
        .snap_edge(origin[1])
        .map_err(|_| LayoutError::ConstraintViolation)?;
    let right = scale
        .snap_edge(origin[0] + f64::from(state.width))
        .map_err(|_| LayoutError::ConstraintViolation)?;
    let bottom = scale
        .snap_edge(origin[1] + f64::from(state.height))
        .map_err(|_| LayoutError::ConstraintViolation)?;
    device_rect(left, top, right, bottom)
}

/// Validates global finite origins and terminal edges before conversion to physical pixels.
pub(super) fn validate_global_rect(
    origin: &[f64; 2],
    state: &NodeState,
) -> Result<(), LayoutError> {
    let right = origin[0] + f64::from(state.width);
    let bottom = origin[1] + f64::from(state.height);
    if origin.iter().any(|value| {
        !value.is_finite() || value.abs() > f64::from(kpui_types::MAX_LAYOUT_EXTENT_PX)
    }) || !right.is_finite()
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
        size: kpui_types::Size::new(DevicePx(width), DevicePx(height)),
    })
}

/// Builds a unique child-to-parent map for iterative absolute coordinate accumulation.
pub(super) fn parent_indices(tree: &LayoutTree) -> Result<Vec<Option<usize>>, LayoutError> {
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

/// Validates a finite non-negative output size against the shared domain.
pub(super) fn valid_size(value: f32) -> bool {
    value.is_finite() && (0.0..=kpui_types::MAX_LAYOUT_EXTENT_PX).contains(&value)
}
