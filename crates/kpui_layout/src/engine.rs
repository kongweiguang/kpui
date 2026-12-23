// @author kongweiguang

//! Five-pass iterative engine orchestration and stable input/output snapshots.

mod allocation;
mod intrinsic;
mod mount_forest;
mod placement;
mod text;

pub use mount_forest::{
    ForestLayoutResult, LayoutAddress, LayoutForest, MAX_MOUNT_FOREST_DEPTH, MountFrame,
};

use crate::algorithm::LayoutAlgorithmRegistry;
use crate::memo::{
    LayoutBox, LayoutDeps, LayoutInput, LayoutMemoEntry, LayoutOutputs, MemoDecision,
    WritingDirection,
};
use crate::solver::FlexSolverScratch;
use crate::{Constraints, LayoutError};
use allocation::{AllocationContext, allocate_definite_sizes, reflow_columns_after_shaping};
use intrinsic::{build_preorder, measure_intrinsics, validate_nodes};
use kpui_style::LayoutStyle;
use kpui_text::{ParagraphLayout, ParagraphRequest, TextBackend};
use kpui_types::{DevicePx, Point, Px, Rect, ScaleFactor, Size};
use placement::{SnapScratch, align_cross_axis, place_and_snap};
use std::sync::Arc;
use text::measure_fixed_width_text;

/// One immutable flat-tree node accepted by the layout engine.
#[non_exhaustive]
#[derive(Clone, Debug)]
pub struct LayoutNode {
    style: LayoutStyle,
    children: Vec<usize>,
    content_size: Size<Px>,
    text: Option<ParagraphRequest>,
    direction: WritingDirection,
    position: Point<Px>,
    scrollbar_width: Px,
    style_revision: u64,
    text_revision: u64,
    custom_output: u64,
}

impl LayoutNode {
    /// Creates a node with a finite intrinsic content size.
    #[must_use]
    pub fn new(content_size: Size<Px>) -> Self {
        Self {
            style: LayoutStyle::new(),
            children: Vec::new(),
            content_size,
            text: None,
            direction: WritingDirection::LeftToRight,
            position: Point::new(Px(0.0), Px(0.0)),
            scrollbar_width: Px(0.0),
            style_revision: 0,
            text_revision: 0,
            custom_output: 0,
        }
    }

    /// Sets geometry style and its exact revision for memo invalidation.
    #[must_use]
    pub fn with_style(mut self, style: LayoutStyle, revision: u64) -> Self {
        self.style = style;
        self.style_revision = revision;
        self
    }

    /// Sets direct children by stable flat-tree indices.
    #[must_use]
    pub fn with_children(mut self, children: Vec<usize>) -> Self {
        self.children = children;
        self
    }

    /// Attaches a paragraph request and its text revision for fixed-width shaping.
    #[must_use]
    pub fn with_text(mut self, request: ParagraphRequest, revision: u64) -> Self {
        self.text = Some(request);
        self.text_revision = revision;
        self
    }

    /// Sets the output writing direction used by memo channel comparison.
    #[must_use]
    pub const fn with_direction(mut self, direction: WritingDirection) -> Self {
        self.direction = direction;
        self
    }

    /// Sets the explicit parent-local offset used by absolute children.
    #[must_use]
    pub const fn with_position(mut self, position: Point<Px>) -> Self {
        self.position = position;
        self
    }

    /// Sets the reserved vertical scrollbar slot width.
    #[must_use]
    pub const fn with_scrollbar_width(mut self, width: Px) -> Self {
        self.scrollbar_width = width;
        self
    }

    /// Sets the stable custom-algorithm output token included in memo comparisons.
    #[must_use]
    pub const fn with_custom_output(mut self, output: u64) -> Self {
        self.custom_output = output;
        self
    }
}

/// A checked single-root flat tree with a cached iterative preorder.
#[derive(Clone, Debug)]
pub struct LayoutTree {
    nodes: Vec<LayoutNode>,
    root: usize,
    preorder: Vec<usize>,
}

impl LayoutTree {
    /// Validates indices, unique parent ownership, root reachability, and acyclic structure.
    pub fn new(nodes: Vec<LayoutNode>, root: usize) -> Result<Self, LayoutError> {
        if root >= nodes.len() {
            return Err(LayoutError::ConstraintViolation);
        }
        let mut parents = vec![0_u8; nodes.len()];
        for node in &nodes {
            for child in &node.children {
                let Some(parent_count) = parents.get_mut(*child) else {
                    return Err(LayoutError::ConstraintViolation);
                };
                *parent_count = parent_count.saturating_add(1);
                if *parent_count > 1 {
                    return Err(LayoutError::ConstraintViolation);
                }
            }
        }
        if parents[root] != 0
            || parents
                .iter()
                .enumerate()
                .any(|(index, count)| index != root && *count != 1)
        {
            return Err(LayoutError::CyclicMeasureDependency);
        }
        let preorder = build_preorder(&nodes, root)?;
        Ok(Self {
            nodes,
            root,
            preorder,
        })
    }

    /// Returns the number of flat nodes.
    #[must_use]
    pub fn node_count(&self) -> usize {
        self.nodes.len()
    }
}

/// Public result snapshot containing logical boxes, snapped boxes, and retained text layouts.
#[derive(Clone, Debug)]
pub struct LayoutResult {
    boxes: Vec<LayoutBox>,
    physical_bounds: Vec<Rect<DevicePx>>,
    logical_origins: Vec<[f64; 2]>,
    constraints: Vec<Constraints>,
    paragraphs: Vec<Option<Arc<ParagraphLayout>>>,
    scrollbars: Vec<bool>,
    memo_decisions: Vec<MemoDecision>,
    min_intrinsic_widths: Vec<Px>,
    max_intrinsic_widths: Vec<Px>,
    first_baselines: Vec<Px>,
    last_baselines: Vec<Px>,
}

impl LayoutResult {
    /// Returns the committed logical layout boxes in flat-tree order.
    #[must_use]
    pub fn boxes(&self) -> &[LayoutBox] {
        &self.boxes
    }

    /// Returns shared-edge-snapped physical bounds in flat-tree order.
    #[must_use]
    pub fn physical_bounds(&self) -> &[Rect<DevicePx>] {
        &self.physical_bounds
    }

    /// Returns canonical accumulated logical origins before physical snapping.
    #[must_use]
    pub fn logical_origins(&self) -> &[[f64; 2]] {
        &self.logical_origins
    }

    /// Returns the immutable text layout retained for each node.
    #[must_use]
    pub fn paragraphs(&self) -> &[Option<Arc<ParagraphLayout>>] {
        &self.paragraphs
    }

    /// Returns final vertical scrollbar visibility per node.
    #[must_use]
    pub fn scrollbars(&self) -> &[bool] {
        &self.scrollbars
    }

    /// Returns per-node minimum intrinsic widths from pass 1.
    #[must_use]
    pub fn min_intrinsic_widths(&self) -> &[Px] {
        &self.min_intrinsic_widths
    }

    /// Returns per-node maximum intrinsic widths from pass 1.
    #[must_use]
    pub fn max_intrinsic_widths(&self) -> &[Px] {
        &self.max_intrinsic_widths
    }

    /// Returns first-line baselines after text shaping and pass 4 alignment.
    #[must_use]
    pub fn first_baselines(&self) -> &[Px] {
        &self.first_baselines
    }

    /// Returns last-line baselines after text shaping and pass 4 alignment.
    #[must_use]
    pub fn last_baselines(&self) -> &[Px] {
        &self.last_baselines
    }

    /// Returns the memo firewall result for each node.
    #[must_use]
    pub fn memo_decisions(&self) -> &[MemoDecision] {
        &self.memo_decisions
    }
}

/// Stateful frame engine; registry revisions and reusable solver buffers feed the memo firewall.
#[derive(Debug, Default)]
pub struct LayoutEngine {
    algorithms: LayoutAlgorithmRegistry,
    solver_scratch: FlexSolverScratch,
    snap_scratch: SnapScratch,
    memo_entries: Vec<Option<LayoutMemoEntry>>,
}

impl LayoutEngine {
    /// Returns mutable access to the custom algorithm registry.
    pub fn algorithms_mut(&mut self) -> &mut LayoutAlgorithmRegistry {
        &mut self.algorithms
    }

    /// Runs intrinsic, definite allocation, text, cross-axis/scrollbar, then placement passes.
    pub fn layout(
        &mut self,
        tree: &LayoutTree,
        root_constraints: Constraints,
        scale_factor: ScaleFactor,
        text_backend: Option<&dyn TextBackend>,
    ) -> Result<LayoutResult, LayoutError> {
        validate_nodes(&tree.nodes)?;
        let mut states = vec![NodeState::default(); tree.nodes.len()];
        measure_intrinsics(tree, &tree.preorder, &mut states)?;
        let mut allocation = AllocationContext {
            scale_factor,
            text_backend,
            algorithms: &self.algorithms,
            scratch: &mut self.solver_scratch,
        };
        allocate_definite_sizes(
            tree,
            &tree.preorder,
            &mut states,
            root_constraints,
            &mut allocation,
        )?;
        measure_fixed_width_text(tree, &mut states, scale_factor, text_backend)?;
        align_cross_axis(
            tree,
            &tree.preorder,
            &mut states,
            scale_factor,
            text_backend,
        )?;
        reflow_columns_after_shaping(tree, &tree.preorder, &mut states, &mut self.solver_scratch)?;
        let placement = place_and_snap(tree, &states, scale_factor, &mut self.snap_scratch)?;
        let memo_decisions = self.update_memos(tree, root_constraints, scale_factor, &states)?;
        Ok(self.build_result(
            states,
            placement.physical_bounds,
            placement.logical_origins,
            root_constraints,
            memo_decisions,
        ))
    }

    /// Updates exact input/output sidecars after all five passes have committed their values.
    fn update_memos(
        &mut self,
        tree: &LayoutTree,
        root_constraints: Constraints,
        scale_factor: ScaleFactor,
        states: &[NodeState],
    ) -> Result<Vec<MemoDecision>, LayoutError> {
        if self.memo_entries.len() != tree.nodes.len() {
            self.memo_entries.resize(tree.nodes.len(), None);
        }
        let mut decisions = Vec::with_capacity(tree.nodes.len());
        for (index, (node, state)) in tree.nodes.iter().zip(states).enumerate() {
            let child_order: Vec<_> = node.children.iter().map(|child| *child as u64).collect();
            let input = LayoutInput::new(
                state.constraints.unwrap_or(root_constraints),
                node.style_revision,
                node.text_revision,
                scale_factor,
                node.direction,
                &child_order,
                self.algorithms.revision(),
            );
            let output = LayoutOutputs::new(
                Size::new(Px(state.width), Px(state.height)),
                (Px(state.min_width), Px(state.max_width)),
                (Px(state.first_baseline), Px(state.last_baseline)),
                state.direction,
                state.scrollbar_visible,
                state.custom_output,
            )?;
            let decision = self.memo_entries[index].as_ref().map_or(
                MemoDecision {
                    stop_measure_propagation: false,
                    local_work: crate::memo::LayoutWork::LOCAL_REFRESH,
                },
                |previous| previous.decision(output),
            );
            decisions.push(decision);
            self.memo_entries[index] =
                Some(LayoutMemoEntry::new(input, output, state.parent_observed));
        }
        Ok(decisions)
    }

    /// Builds the public result from the final internal pass state.
    fn build_result(
        &self,
        states: Vec<NodeState>,
        physical_bounds: Vec<Rect<DevicePx>>,
        logical_origins: Vec<[f64; 2]>,
        root_constraints: Constraints,
        memo_decisions: Vec<MemoDecision>,
    ) -> LayoutResult {
        let mut boxes = Vec::with_capacity(states.len());
        let mut paragraphs = Vec::with_capacity(states.len());
        let mut scrollbars = Vec::with_capacity(states.len());
        let mut min_intrinsic_widths = Vec::with_capacity(states.len());
        let mut max_intrinsic_widths = Vec::with_capacity(states.len());
        let mut first_baselines = Vec::with_capacity(states.len());
        let mut last_baselines = Vec::with_capacity(states.len());
        let mut constraints = Vec::with_capacity(states.len());
        for (index, state) in states.into_iter().enumerate() {
            let origin = logical_origins[index];
            boxes.push(LayoutBox {
                x: origin[0] as f32,
                y: origin[1] as f32,
                width: state.width,
                height: state.height,
                baseline: state.first_baseline,
                clip: 0,
                transform: 0,
                dependencies: state.parent_observed,
                flags: 0,
            });
            paragraphs.push(state.paragraph);
            scrollbars.push(state.scrollbar_visible);
            min_intrinsic_widths.push(Px(state.min_width));
            max_intrinsic_widths.push(Px(state.max_width));
            first_baselines.push(Px(state.first_baseline));
            last_baselines.push(Px(state.last_baseline));
            constraints.push(state.constraints.unwrap_or(root_constraints));
        }
        LayoutResult {
            boxes,
            physical_bounds,
            logical_origins,
            constraints,
            paragraphs,
            scrollbars,
            memo_decisions,
            min_intrinsic_widths,
            max_intrinsic_widths,
            first_baselines,
            last_baselines,
        }
    }
}

/// Mutable data shared by passes without recursive layout calls.
#[derive(Clone, Debug, Default)]
pub(super) struct NodeState {
    pub(super) x: f64,
    pub(super) y: f64,
    pub(super) width: f32,
    pub(super) height: f32,
    pub(super) min_width: f32,
    pub(super) max_width: f32,
    pub(super) min_height: f32,
    pub(super) max_height: f32,
    pub(super) first_baseline: f32,
    pub(super) last_baseline: f32,
    pub(super) direction: WritingDirection,
    pub(super) scrollbar_visible: bool,
    pub(super) paragraph: Option<Arc<ParagraphLayout>>,
    pub(super) parent_observed: LayoutDeps,
    pub(super) custom_output: u64,
    pub(super) constraints: Option<Constraints>,
}

#[cfg(test)]
mod tests;
