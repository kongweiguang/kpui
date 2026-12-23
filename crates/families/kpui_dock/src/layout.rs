// @author kongweiguang

//! Fractional-DPI pane geometry with shared snapped boundaries.

use kpui_layout::snapping::snap_partition_edges_anchored;
use kpui_types::{DevicePx, Point, Px, Rect, ScaleFactor, Size};

use crate::{DockError, DockNode, DockNodeId, DockTree, SplitAxis};

/// Logical and physical rectangles for one visible leaf pane.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PaneRect {
    node: DockNodeId,
    logical: Rect<Px>,
    physical: Rect<DevicePx>,
}

impl PaneRect {
    /// Returns the leaf node that owns this pane rectangle.
    #[must_use]
    pub const fn node(&self) -> DockNodeId {
        self.node
    }

    /// Returns the unsnapped logical rectangle.
    #[must_use]
    pub const fn logical(&self) -> Rect<Px> {
        self.logical
    }

    /// Returns the shared-edge-snapped physical rectangle.
    #[must_use]
    pub const fn physical(&self) -> Rect<DevicePx> {
        self.physical
    }
}

impl DockTree {
    /// Computes visible leaf rectangles and snaps each split partition as a shared edge set.
    pub fn compute_layout(
        &self,
        bounds: Rect<Px>,
        scale: ScaleFactor,
    ) -> Result<Vec<PaneRect>, DockError> {
        if !bounds.is_within_layout_extent() {
            return Err(DockError::Layout(
                kpui_layout::LayoutError::ConstraintViolation,
            ));
        }
        if let Some((node, _tab_index)) = self.maximized() {
            if self.pane_tabs(node).is_none() {
                return Err(DockError::InvalidNodeKind(node));
            }
            let physical = snap_bounds(bounds, scale)?;
            return Ok(vec![PaneRect {
                node,
                logical: bounds,
                physical,
            }]);
        }
        let root_physical = snap_bounds(bounds, scale)?;
        let mut pending = vec![(self.root, bounds, root_physical)];
        let mut panes = Vec::new();
        while let Some((node, logical, physical)) = pending.pop() {
            match self.node(node).ok_or(DockError::InvalidNode(node))? {
                DockNode::Empty | DockNode::Tabs { .. } => {
                    panes.push(PaneRect {
                        node,
                        logical,
                        physical,
                    });
                }
                DockNode::Split {
                    axis,
                    ratio,
                    first,
                    second,
                } => {
                    let children = split_rectangles(logical, physical, *axis, *ratio, scale)?;
                    pending.push((*second, children.1.0, children.1.1));
                    pending.push((*first, children.0.0, children.0.1));
                }
            }
        }
        Ok(panes)
    }
}

type PaneGeometry = (Rect<Px>, Rect<DevicePx>);
type SplitGeometry = (PaneGeometry, PaneGeometry);

/// Snaps bounds with the same f32 terminal coordinates passed to split anchoring.
fn snap_bounds(bounds: Rect<Px>, scale: ScaleFactor) -> Result<Rect<DevicePx>, DockError> {
    let left = scale
        .snap_edge(f64::from(bounds.origin.x.0))
        .map_err(|_| DockError::Layout(kpui_layout::LayoutError::ConstraintViolation))?;
    let top = scale
        .snap_edge(f64::from(bounds.origin.y.0))
        .map_err(|_| DockError::Layout(kpui_layout::LayoutError::ConstraintViolation))?;
    let right = scale
        .snap_edge(f64::from(bounds.max_x()))
        .map_err(|_| DockError::Layout(kpui_layout::LayoutError::ConstraintViolation))?;
    let bottom = scale
        .snap_edge(f64::from(bounds.max_y()))
        .map_err(|_| DockError::Layout(kpui_layout::LayoutError::ConstraintViolation))?;
    physical_rect(left, top, right, bottom)
}

/// Splits parent bounds using one shared set of anchored physical edges.
fn split_rectangles(
    logical: Rect<Px>,
    physical: Rect<DevicePx>,
    axis: SplitAxis,
    ratio: f32,
    scale: ScaleFactor,
) -> Result<SplitGeometry, DockError> {
    let (first_extent, second_extent, edges) = snap_split_edges(logical, axis, ratio, scale)?;
    match axis {
        SplitAxis::Horizontal => {
            horizontal_children(logical, physical, first_extent, second_extent, edges)
        }
        SplitAxis::Vertical => {
            vertical_children(logical, physical, first_extent, second_extent, edges)
        }
    }
}

/// Computes logical child extents and snaps their shared split and terminal edges.
fn snap_split_edges(
    logical: Rect<Px>,
    axis: SplitAxis,
    ratio: f32,
    scale: ScaleFactor,
) -> Result<(f32, f32, [DevicePx; 3]), DockError> {
    let (start, first_extent, second_extent, terminal) = match axis {
        SplitAxis::Horizontal => {
            let first = logical.size.width.0 * ratio;
            (
                logical.origin.x,
                first,
                logical.size.width.0 - first,
                Px(logical.max_x()),
            )
        }
        SplitAxis::Vertical => {
            let first = logical.size.height.0 * ratio;
            (
                logical.origin.y,
                first,
                logical.size.height.0 - first,
                Px(logical.max_y()),
            )
        }
    };
    if !first_extent.is_finite() || !second_extent.is_finite() {
        return Err(DockError::Layout(
            kpui_layout::LayoutError::ConstraintViolation,
        ));
    }
    let mut edges = Vec::with_capacity(3);
    snap_partition_edges_anchored(
        scale,
        start,
        &[Px(first_extent), Px(second_extent)],
        terminal,
        &mut edges,
    )
    .map_err(DockError::Layout)?;
    let edge_start = *edges.first().ok_or(DockError::Layout(
        kpui_layout::LayoutError::ConstraintViolation,
    ))?;
    let edge_split = *edges.get(1).ok_or(DockError::Layout(
        kpui_layout::LayoutError::ConstraintViolation,
    ))?;
    let edge_end = *edges.get(2).ok_or(DockError::Layout(
        kpui_layout::LayoutError::ConstraintViolation,
    ))?;
    Ok((
        first_extent,
        second_extent,
        [edge_start, edge_split, edge_end],
    ))
}

/// Builds the two horizontally adjacent logical and physical child rectangles.
fn horizontal_children(
    logical: Rect<Px>,
    physical: Rect<DevicePx>,
    first_extent: f32,
    second_extent: f32,
    edges: [DevicePx; 3],
) -> Result<SplitGeometry, DockError> {
    let [edge_start, edge_split, edge_end] = edges;
    let logical_split = logical.origin.x.0 + first_extent;
    let first_logical = Rect::from_xywh(
        logical.origin.x.0,
        logical.origin.y.0,
        first_extent,
        logical.size.height.0,
    );
    let second_logical = Rect::from_xywh(
        logical_split,
        logical.origin.y.0,
        second_extent,
        logical.size.height.0,
    );
    let bottom = physical_bottom(physical)?;
    let first_physical = physical_rect(edge_start, physical.origin.y, edge_split, bottom)?;
    let second_physical = physical_rect(edge_split, physical.origin.y, edge_end, bottom)?;
    Ok((
        (first_logical, first_physical),
        (second_logical, second_physical),
    ))
}

/// Builds the two vertically adjacent logical and physical child rectangles.
fn vertical_children(
    logical: Rect<Px>,
    physical: Rect<DevicePx>,
    first_extent: f32,
    second_extent: f32,
    edges: [DevicePx; 3],
) -> Result<SplitGeometry, DockError> {
    let [edge_start, edge_split, edge_end] = edges;
    let logical_split = logical.origin.y.0 + first_extent;
    let first_logical = Rect::from_xywh(
        logical.origin.x.0,
        logical.origin.y.0,
        logical.size.width.0,
        first_extent,
    );
    let second_logical = Rect::from_xywh(
        logical.origin.x.0,
        logical_split,
        logical.size.width.0,
        second_extent,
    );
    let right = physical_right(physical)?;
    let first_physical = physical_rect(physical.origin.x, edge_start, right, edge_split)?;
    let second_physical = physical_rect(physical.origin.x, edge_split, right, edge_end)?;
    Ok((
        (first_logical, first_physical),
        (second_logical, second_physical),
    ))
}

/// Returns the checked right device edge of a physical parent rectangle.
fn physical_right(rect: Rect<DevicePx>) -> Result<DevicePx, DockError> {
    rect.origin
        .x
        .0
        .checked_add(rect.size.width.0)
        .map(DevicePx)
        .ok_or(DockError::Layout(
            kpui_layout::LayoutError::ConstraintViolation,
        ))
}

/// Returns the checked bottom device edge of a physical parent rectangle.
fn physical_bottom(rect: Rect<DevicePx>) -> Result<DevicePx, DockError> {
    rect.origin
        .y
        .0
        .checked_add(rect.size.height.0)
        .map(DevicePx)
        .ok_or(DockError::Layout(
            kpui_layout::LayoutError::ConstraintViolation,
        ))
}

/// Builds a non-negative device rectangle from its shared physical edges.
fn physical_rect(
    left: DevicePx,
    top: DevicePx,
    right: DevicePx,
    bottom: DevicePx,
) -> Result<Rect<DevicePx>, DockError> {
    let width = right
        .0
        .checked_sub(left.0)
        .filter(|extent| *extent >= 0)
        .ok_or(DockError::Layout(
            kpui_layout::LayoutError::ConstraintViolation,
        ))?;
    let height = bottom
        .0
        .checked_sub(top.0)
        .filter(|extent| *extent >= 0)
        .ok_or(DockError::Layout(
            kpui_layout::LayoutError::ConstraintViolation,
        ))?;
    Ok(Rect {
        origin: Point::new(left, top),
        size: Size::new(DevicePx(width), DevicePx(height)),
    })
}
