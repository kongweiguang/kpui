// @author kongweiguang

//! Pass 4 cross-axis and scrollbar convergence plus pass 5 shared-edge placement.

mod snap;

use super::allocation::resolve_cross;
use super::text::remeasure_scroll_text;
use super::{LayoutTree, NodeState};
use crate::LayoutError;
use crate::scrollbar::auto_first_pass;
use kpui_style::{AlignItems, DisplayMode, ScrollGutterPolicy, Sizing};
use kpui_text::TextBackend;
use kpui_types::{DevicePx, Rect, ScaleFactor};
pub(super) use snap::SnapScratch;
use snap::{
    parent_indices, snap_column_children, snap_independent_children, snap_rect, snap_row_children,
    valid_size, validate_global_rect,
};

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
        align_after_shape(tree, index, node, states)?;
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
    let full_height = content_height(tree, index, states);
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
                    Ok(content_height(tree, index, states))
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

/// Resolves cross-axis sizes and offsets after paragraph shaping has finalized text metrics.
fn align_after_shape(
    tree: &LayoutTree,
    parent: usize,
    node: &super::LayoutNode,
    states: &mut [NodeState],
) -> Result<(), LayoutError> {
    if node.children.is_empty() {
        return Ok(());
    }
    match node.style.display() {
        DisplayMode::FlexRow => align_row(parent, tree, node, states)?,
        DisplayMode::FlexCol | DisplayMode::Scroll => align_column(parent, tree, node, states),
        DisplayMode::Stack
        | DisplayMode::Overlay
        | DisplayMode::Absolute
        | DisplayMode::Custom(_) => {
            align_overlay(parent, tree, node, states)?;
        }
        _ => return Err(LayoutError::InvalidCustomOutput),
    }
    if !valid_size(states[parent].width) || !valid_size(states[parent].height) {
        return Err(LayoutError::ConstraintViolation);
    }
    Ok(())
}

/// Aligns row children by the configured cross-axis policy and refreshes fit height.
fn align_row(
    parent: usize,
    tree: &LayoutTree,
    node: &super::LayoutNode,
    states: &mut [NodeState],
) -> Result<(), LayoutError> {
    let padding = node.style.padding();
    if matches!(node.style.height(), Sizing::FitContent) {
        let content = node
            .children
            .iter()
            .map(|child| {
                let margin = tree.nodes[*child].style.margin();
                f64::from(states[*child].height)
                    + f64::from(margin.top.0)
                    + f64::from(margin.bottom.0)
            })
            .fold(0.0_f64, f64::max);
        states[parent].height =
            (content + f64::from(padding.top.0) + f64::from(padding.bottom.0)) as f32;
    }
    let inner_height = (states[parent].height - padding.top.0 - padding.bottom.0).max(0.0);
    let baseline_target = if node.style.align_items() == AlignItems::Baseline {
        node.children
            .iter()
            .map(|child| {
                f64::from(tree.nodes[*child].style.margin().top.0)
                    + f64::from(states[*child].first_baseline)
            })
            .reduce(f64::max)
    } else {
        None
    };
    let mut bottom = 0.0_f64;
    let mut last_baseline = 0.0_f64;
    for child in &node.children {
        let margin = tree.nodes[*child].style.margin();
        let (offset, height) = resolve_cross(
            node.style.align_items(),
            tree.nodes[*child].style.height(),
            inner_height,
            margin.top.0,
            margin.bottom.0,
            states[*child].height,
            false,
        );
        states[*child].height = height;
        states[*child].y = f64::from(padding.top.0)
            + baseline_target.map_or(offset, |target| {
                target - f64::from(states[*child].first_baseline)
            });
        bottom = bottom.max(states[*child].y + f64::from(height) + f64::from(margin.bottom.0));
        last_baseline =
            (states[*child].y + f64::from(states[*child].last_baseline)).max(last_baseline);
        states[*child].parent_observed = states[*child]
            .parent_observed
            .union(crate::LayoutDeps::RESOLVED_HEIGHT)
            .union(crate::LayoutDeps::FIRST_BASELINE)
            .union(crate::LayoutDeps::LAST_BASELINE);
    }
    if matches!(node.style.height(), Sizing::FitContent) {
        states[parent].height = (bottom + f64::from(padding.bottom.0))
            .max(f64::from(padding.top.0 + padding.bottom.0))
            as f32;
    }
    if let Some(target) = baseline_target {
        states[parent].first_baseline = (f64::from(padding.top.0) + target) as f32;
        states[parent].last_baseline = last_baseline as f32;
    }
    Ok(())
}

/// Aligns column children horizontally and recomputes both fit-content parent axes.
fn align_column(
    parent: usize,
    tree: &LayoutTree,
    node: &super::LayoutNode,
    states: &mut [NodeState],
) {
    let padding = node.style.padding();
    if matches!(node.style.width(), Sizing::FitContent) {
        let content = node
            .children
            .iter()
            .map(|child| {
                let margin = tree.nodes[*child].style.margin();
                f64::from(states[*child].width)
                    + f64::from(margin.left.0)
                    + f64::from(margin.right.0)
            })
            .fold(0.0_f64, f64::max);
        states[parent].width =
            (content + f64::from(padding.left.0) + f64::from(padding.right.0)) as f32;
    }
    if matches!(node.style.height(), Sizing::FitContent) {
        let content = node
            .children
            .iter()
            .map(|child| {
                let margin = tree.nodes[*child].style.margin();
                f64::from(states[*child].height)
                    + f64::from(margin.top.0)
                    + f64::from(margin.bottom.0)
            })
            .sum::<f64>()
            + f64::from(node.style.gap().0) * node.children.len().saturating_sub(1) as f64;
        states[parent].height =
            (content + f64::from(padding.top.0) + f64::from(padding.bottom.0)).max(0.0) as f32;
    }
    let inner_width = (states[parent].width - padding.left.0 - padding.right.0).max(0.0);
    let reverse = node.direction == crate::WritingDirection::RightToLeft;
    for child in &node.children {
        let margin = tree.nodes[*child].style.margin();
        let (offset, width) = resolve_cross(
            node.style.align_items(),
            tree.nodes[*child].style.width(),
            inner_width,
            margin.left.0,
            margin.right.0,
            states[*child].width,
            reverse,
        );
        states[*child].x = f64::from(padding.left.0) + offset;
        states[*child].width = width;
        states[*child].parent_observed = states[*child]
            .parent_observed
            .union(crate::LayoutDeps::RESOLVED_WIDTH);
    }
    if let Some(first) = node.children.first() {
        states[parent].first_baseline =
            (states[*first].y + f64::from(states[*first].first_baseline)) as f32;
    }
    if let Some(last) = node.children.last() {
        states[parent].last_baseline =
            (states[*last].y + f64::from(states[*last].last_baseline)) as f32;
    }
}

/// Resolves fit-content stack and overlay axes from the farthest child edge.
fn align_overlay(
    parent: usize,
    tree: &LayoutTree,
    node: &super::LayoutNode,
    states: &mut [NodeState],
) -> Result<(), LayoutError> {
    let right = node
        .children
        .iter()
        .map(|child| {
            states[*child].x
                + f64::from(states[*child].width)
                + f64::from(tree.nodes[*child].style.margin().right.0)
        })
        .fold(0.0_f64, f64::max);
    let bottom = node
        .children
        .iter()
        .map(|child| {
            states[*child].y
                + f64::from(states[*child].height)
                + f64::from(tree.nodes[*child].style.margin().bottom.0)
        })
        .fold(0.0_f64, f64::max);
    if !right.is_finite() || !bottom.is_finite() {
        return Err(LayoutError::ConstraintViolation);
    }
    let padding = node.style.padding();
    if matches!(node.style.width(), Sizing::FitContent) {
        states[parent].width = (right + f64::from(padding.right.0)) as f32;
    }
    if matches!(node.style.height(), Sizing::FitContent) {
        states[parent].height = (bottom + f64::from(padding.bottom.0)) as f32;
    }
    Ok(())
}

/// Computes the direct-child block extent for the first scrollbar trial and second result.
fn content_height(tree: &LayoutTree, index: usize, states: &[NodeState]) -> f32 {
    let node = &tree.nodes[index];
    match node.style.display() {
        DisplayMode::FlexCol | DisplayMode::Scroll => {
            node.children
                .iter()
                .map(|child| {
                    f64::from(states[*child].height)
                        + f64::from(tree.nodes[*child].style.margin().top.0)
                        + f64::from(tree.nodes[*child].style.margin().bottom.0)
                })
                .sum::<f64>() as f32
                + node.style.gap().0 * node.children.len().saturating_sub(1) as f32
        }
        _ => node
            .children
            .iter()
            .map(|child| {
                states[*child].y
                    + f64::from(states[*child].height)
                    + f64::from(tree.nodes[*child].style.margin().bottom.0)
            })
            .fold(0.0_f64, f64::max) as f32,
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

/// Canonical origins and physical bounds produced by pass 5.
pub(super) struct PlacementResult {
    pub(super) physical_bounds: Vec<Rect<DevicePx>>,
    pub(super) logical_origins: Vec<[f64; 2]>,
}

/// Runs pass 5 and derives canonical global origins before physical edge snapping.
pub(super) fn place_and_snap(
    tree: &LayoutTree,
    states: &[NodeState],
    scale_factor: ScaleFactor,
    scratch: &mut SnapScratch,
) -> Result<PlacementResult, LayoutError> {
    let parents = parent_indices(tree)?;
    let mut logical_origins = vec![[0.0_f64; 2]; states.len()];
    for index in tree.preorder.iter().copied() {
        let parent_origin = parents[index].map_or([0.0, 0.0], |parent| logical_origins[parent]);
        logical_origins[index] = [
            parent_origin[0] + states[index].x,
            parent_origin[1] + states[index].y,
        ];
        validate_global_rect(&logical_origins[index], &states[index])?;
    }
    let mut physical = vec![Rect::default(); states.len()];
    let root = tree.root;
    physical[root] = snap_rect(scale_factor, logical_origins[root], &states[root])?;
    for parent in tree.preorder.iter().copied() {
        match tree.nodes[parent].style.display() {
            DisplayMode::FlexRow => snap_row_children(
                tree,
                parent,
                states,
                &logical_origins,
                scale_factor,
                scratch,
                &mut physical,
            )?,
            DisplayMode::FlexCol | DisplayMode::Scroll => snap_column_children(
                tree,
                parent,
                states,
                &logical_origins,
                scale_factor,
                scratch,
                &mut physical,
            )?,
            _ => snap_independent_children(
                tree,
                parent,
                states,
                &logical_origins,
                scale_factor,
                &mut physical,
            )?,
        }
    }
    Ok(PlacementResult {
        physical_bounds: physical,
        logical_origins,
    })
}
