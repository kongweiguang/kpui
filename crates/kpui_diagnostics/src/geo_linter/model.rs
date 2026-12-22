// @author kongweiguang

//! Borrowed lint frame models and reusable analysis scratch state.

use std::collections::HashMap;

use kpui_types::{LocalNodeKey, NodeId, Px, Rect, Revision, ScopeId};

mod node;

pub use node::LintNode;

/// Semantic role used by accessibility lint exemptions.
#[non_exhaustive]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SemanticRole {
    /// Generic content with no automatic decoration exemption.
    #[default]
    Generic,
    /// Button or action control.
    Button,
    /// Inline hyperlink.
    Link,
    /// Readable text node.
    Text,
    /// Non-interactive decorative content.
    Decoration,
    /// Password field whose value must be redacted.
    Password,
    /// Structural container.
    Container,
}

/// Text clipping behavior declared by a text-producing control.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum TextOverflow {
    /// Clip content at the effective ancestor boundary.
    #[default]
    Clip,
    /// A successful ellipsis makes the remaining clipping intentional.
    Ellipsis,
    /// A scrollable text viewport intentionally clips its offscreen content.
    Scroll,
}

/// Advance and ink rectangles in the node's local coordinate space.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TextBounds {
    /// Shaped advance rectangle used for layout.
    pub advance: Rect<Px>,
    /// Painted ink rectangle, which may extend beyond advances.
    pub ink: Rect<Px>,
}

/// Scrollable axes that exempt child overflow on the selected dimensions.
#[non_exhaustive]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ScrollAxes {
    /// No axis scrolls.
    #[default]
    None,
    /// Horizontal scrolling only.
    Horizontal,
    /// Vertical scrolling only.
    Vertical,
    /// Both axes scroll.
    Both,
}

impl ScrollAxes {
    /// Returns whether horizontal overflow is expected.
    #[must_use]
    pub const fn horizontal(self) -> bool {
        matches!(self, Self::Horizontal | Self::Both)
    }

    /// Returns whether vertical overflow is expected.
    #[must_use]
    pub const fn vertical(self) -> bool {
        matches!(self, Self::Vertical | Self::Both)
    }
}

/// Visibility state for hit testing and accessibility checks.
#[non_exhaustive]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Visibility {
    /// The node participates in interaction and semantic checks.
    #[default]
    Visible,
    /// The node is hidden from interaction and semantic checks.
    Hidden,
}

/// Keyboard reachability mode for one node.
#[non_exhaustive]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum FocusBehavior {
    /// Not a focus target.
    #[default]
    None,
    /// A sequential Tab stop.
    TabStop,
    /// A member in a roving-tabindex group.
    Roving { reachable_by_arrow: bool },
    /// Focus is only granted by an explicit programmatic request.
    ProgrammaticOnly,
    /// Declared focusable but absent from all active navigation paths.
    Unreachable,
}

impl FocusBehavior {
    /// Returns whether the node participates in focus semantics.
    #[must_use]
    pub const fn is_focusable(self) -> bool {
        !matches!(self, Self::None)
    }

    /// Returns whether normal keyboard navigation can reach the target.
    #[must_use]
    pub const fn is_keyboard_reachable(self) -> bool {
        matches!(
            self,
            Self::TabStop
                | Self::Roving {
                    reachable_by_arrow: true
                }
        )
    }
}

/// Borrowed geometry and semantic tree presented to the linter.
#[derive(Clone, Copy, Debug)]
pub struct LintFrame<'a> {
    pub(crate) scope: ScopeId,
    pub(crate) frame: u64,
    pub(crate) revision: Revision,
    pub(crate) nodes: &'a [LintNode<'a>],
    pub(crate) focus_trap_root: Option<NodeId>,
}

impl<'a> LintFrame<'a> {
    /// Creates a frame view without copying node records.
    #[must_use]
    pub const fn new(
        scope: ScopeId,
        frame: u64,
        revision: Revision,
        nodes: &'a [LintNode<'a>],
    ) -> Self {
        Self {
            scope,
            frame,
            revision,
            nodes,
            focus_trap_root: None,
        }
    }

    /// Restricts active focus navigation to a modal trap subtree.
    #[must_use]
    pub const fn with_focus_trap(mut self, root: NodeId) -> Self {
        self.focus_trap_root = Some(root);
        self
    }

    /// Returns the borrowed node slice.
    #[must_use]
    pub const fn nodes(&self) -> &'a [LintNode<'a>] {
        self.nodes
    }

    /// Returns the frame sequence number.
    #[must_use]
    pub const fn frame_number(&self) -> u64 {
        self.frame
    }

    /// Returns the committed state revision.
    #[must_use]
    pub const fn revision(&self) -> Revision {
        self.revision
    }

    /// Returns the owning component scope.
    #[must_use]
    pub const fn scope(&self) -> ScopeId {
        self.scope
    }
}

/// Configurable full-linter policy.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LintPolicy {
    min_hit_target_px: f32,
}

impl Default for LintPolicy {
    fn default() -> Self {
        Self {
            min_hit_target_px: 20.0,
        }
    }
}

impl LintPolicy {
    /// Creates a policy with the default ergonomic target threshold.
    #[must_use]
    pub const fn new() -> Self {
        Self {
            min_hit_target_px: 20.0,
        }
    }

    /// Sets the minimum target size, bounded to the supported `0..=24 Px` policy range.
    #[must_use]
    pub fn with_min_hit_target_px(mut self, value: f32) -> Self {
        if value.is_finite() {
            self.min_hit_target_px = value.clamp(0.0, 24.0);
        }
        self
    }

    /// Returns the configured minimum target width and height.
    #[must_use]
    pub const fn min_hit_target_px(self) -> f32 {
        self.min_hit_target_px
    }
}

/// Reusable scratch storage; retained vectors and maps avoid per-frame setup allocation after warmup.
#[derive(Debug, Default)]
pub struct LintScratch {
    pub(crate) node_indices: HashMap<NodeId, usize>,
    pub(crate) duplicate_keys: HashMap<(NodeId, LocalNodeKey), usize>,
    pub(crate) hit_bounds: Vec<Option<Rect<Px>>>,
    pub(crate) interval_nodes: Vec<crate::geo_linter::interval_tree::IntervalNode>,
    pub(crate) events: Vec<crate::geo_linter::overlap::SweepEvent>,
    pub(crate) plane_roots: HashMap<i32, Option<usize>>,
    pub(crate) node_ranges: HashMap<NodeId, (usize, usize)>,
    children: Vec<Vec<usize>>,
    traversal: Vec<(usize, usize)>,
}

impl LintScratch {
    /// Creates empty reusable scratch tables.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    pub(crate) fn prepare(&mut self, nodes: &[LintNode<'_>]) {
        self.node_indices.clear();
        self.duplicate_keys.clear();
        self.plane_roots.clear();
        self.node_ranges.clear();
        self.node_indices.reserve(nodes.len());
        self.duplicate_keys.reserve(nodes.len());
        for (index, node) in nodes.iter().enumerate() {
            self.node_indices.insert(node.id, index);
        }
        self.children.resize_with(nodes.len(), Vec::new);
        for child_list in &mut self.children {
            child_list.clear();
        }
        for (index, node) in nodes.iter().enumerate() {
            if let Some(&parent) = self.node_indices.get(&node.parent)
                && parent != index
            {
                self.children[parent].push(index);
            }
        }
        let mut clock = 0;
        for index in 0..nodes.len() {
            let parent_exists = self.node_indices.contains_key(&nodes[index].parent);
            if !parent_exists {
                self.index_component(index, nodes, &mut clock);
            }
        }
        for index in 0..nodes.len() {
            if !self.node_ranges.contains_key(&nodes[index].id) {
                self.index_component(index, nodes, &mut clock);
            }
        }
        self.hit_bounds.resize(nodes.len(), None);
        self.hit_bounds.fill(None);
        self.interval_nodes.resize(
            nodes.len(),
            crate::geo_linter::interval_tree::IntervalNode::default(),
        );
        self.interval_nodes
            .fill(crate::geo_linter::interval_tree::IntervalNode::default());
        self.events.clear();
        self.traversal.clear();
    }

    fn index_component(&mut self, root: usize, nodes: &[LintNode<'_>], clock: &mut usize) {
        if self.node_ranges.contains_key(&nodes[root].id) {
            return;
        }
        self.node_ranges
            .insert(nodes[root].id, (*clock, usize::MAX));
        *clock += 1;
        self.traversal.push((root, 0));
        while let Some(&(index, child_cursor)) = self.traversal.last() {
            if let Some(&child) = self.children[index].get(child_cursor) {
                if let Some(last) = self.traversal.last_mut() {
                    last.1 += 1;
                }
                if let std::collections::hash_map::Entry::Vacant(entry) =
                    self.node_ranges.entry(nodes[child].id)
                {
                    entry.insert((*clock, usize::MAX));
                    *clock += 1;
                    self.traversal.push((child, 0));
                }
            } else {
                let entry = self
                    .node_ranges
                    .get(&nodes[index].id)
                    .map_or(*clock, |range| range.0);
                self.node_ranges.insert(nodes[index].id, (entry, *clock));
                self.traversal.pop();
            }
        }
    }
}
