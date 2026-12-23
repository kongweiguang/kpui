// @author kongweiguang

//! Flat arena storage and editing operations for dock pane topology.

use core::fmt;
use kpui_kernel::ReconcileError;
use kpui_layout::LayoutError;
use kpui_types::Px;

use crate::{DockTab, SplitAxis};

/// Stable checked index into a `DockTree` arena.
#[repr(transparent)]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct DockNodeId(u32);

impl DockNodeId {
    /// Creates an arena handle for crate-internal reconstruction paths.
    pub(crate) const fn from_index(index: u32) -> Self {
        Self(index)
    }

    /// Returns the arena index represented by this handle.
    #[must_use]
    pub const fn index(self) -> u32 {
        self.0
    }
}

/// One pane or split in the dock tree.
#[derive(Clone, Debug, PartialEq)]
pub enum DockNode {
    /// Empty leaf that can accept its first tab.
    Empty,
    /// Tabbed leaf and its currently selected tab index.
    Tabs { tabs: Vec<DockTab>, active: usize },
    /// Split container; the ratio is the first child's share along `axis`.
    Split {
        axis: SplitAxis,
        ratio: f32,
        first: DockNodeId,
        second: DockNodeId,
    },
}

/// Dock edge whose collapsed extent can be restored later.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum DockEdge {
    /// Left side panel edge.
    Left,
    /// Right side panel edge.
    Right,
    /// Bottom panel edge.
    Bottom,
}

/// Recoverable tree, layout, transfer, or persistence failure.
#[derive(Clone, Debug, PartialEq)]
pub enum DockError {
    /// A split ratio was `NaN` or infinite.
    InvalidRatio,
    /// A logical pixel extent was non-finite or negative.
    InvalidExtent,
    /// The node handle does not address this tree's arena.
    InvalidNode(DockNodeId),
    /// The requested operation requires a leaf or split of another kind.
    InvalidNodeKind(DockNodeId),
    /// A tab index is outside its pane's current tab range.
    InvalidTabIndex { index: usize, len: usize },
    /// A persisted tab has no stable panel identifier.
    MissingPanelId,
    /// A descriptor identifier did not match its tab identifier.
    PanelIdMismatch,
    /// A persistent panel identifier occurs more than once.
    DuplicatePanelId(u64),
    /// A mount callback returned an undefined runtime scope.
    InvalidMountedScope,
    /// A mount callback returned the same runtime scope for multiple panels.
    DuplicateMountedScope,
    /// Snapshot records are malformed or violate topology invariants.
    InvalidSnapshot,
    /// The kernel rejected an atomic live scope transfer.
    Transfer(ReconcileError),
    /// Fractional-DPI geometry could not be snapped safely.
    Layout(LayoutError),
}

impl fmt::Display for DockError {
    /// Formats the failure at a public dock API boundary.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidRatio => write!(f, "split ratio must be finite"),
            Self::InvalidExtent => write!(f, "edge extent must be finite and non-negative"),
            Self::InvalidNode(id) => write!(f, "dock node {} is not in this tree", id.index()),
            Self::InvalidNodeKind(id) => {
                write!(
                    f,
                    "dock node {} has the wrong kind for this operation",
                    id.index()
                )
            }
            Self::InvalidTabIndex { index, len } => {
                write!(f, "tab index {index} is outside a pane with {len} tabs")
            }
            Self::MissingPanelId => write!(f, "persistent dock snapshots require panel IDs"),
            Self::PanelIdMismatch => write!(f, "panel descriptor ID does not match its dock tab"),
            Self::DuplicatePanelId(id) => write!(f, "panel ID {id} occurs more than once"),
            Self::InvalidMountedScope => write!(f, "mount callback returned an undefined scope"),
            Self::DuplicateMountedScope => write!(f, "mount callback reused a runtime scope"),
            Self::InvalidSnapshot => write!(f, "dock snapshot is malformed or inconsistent"),
            Self::Transfer(error) => write!(f, "scope transfer failed: {error:?}"),
            Self::Layout(error) => write!(f, "dock layout failed: {error}"),
        }
    }
}

impl core::error::Error for DockError {}

/// Flat arena of dock split nodes, tab leaves, and transient presentation state.
#[derive(Clone, Debug, PartialEq)]
pub struct DockTree {
    pub(crate) nodes: Vec<DockNode>,
    pub(crate) root: DockNodeId,
    pub(crate) collapsed: [Option<(DockNodeId, Px)>; 3],
    pub(crate) maximized: Option<(DockNodeId, usize)>,
}

impl DockTree {
    /// Creates a tree with one empty root pane.
    #[must_use]
    pub fn new() -> Self {
        Self {
            nodes: vec![DockNode::Empty],
            root: DockNodeId(0),
            collapsed: [None; 3],
            maximized: None,
        }
    }

    /// Returns the root node handle.
    #[must_use]
    pub const fn root(&self) -> DockNodeId {
        self.root
    }

    /// Returns a node only when its checked arena index is live.
    #[must_use]
    pub fn node(&self, id: DockNodeId) -> Option<&DockNode> {
        self.nodes.get(id.0 as usize)
    }

    /// Replaces the tree with one root tab pane and clears transient presentation state.
    pub fn set_root_tabs(&mut self, tabs: Vec<DockTab>) -> DockNodeId {
        self.nodes.clear();
        self.nodes.push(DockNode::Tabs { tabs, active: 0 });
        self.root = DockNodeId(0);
        self.collapsed = [None; 3];
        self.maximized = None;
        self.root
    }

    /// Splits a leaf; `place_first` puts `new_tab` in the first child.
    pub fn split_node(
        &mut self,
        node: DockNodeId,
        axis: SplitAxis,
        ratio: f32,
        new_tab: DockTab,
        place_first: bool,
    ) -> Result<(DockNodeId, DockNodeId), DockError> {
        let ratio = clamp_ratio(ratio)?;
        let existing = self
            .nodes
            .get(node.0 as usize)
            .ok_or(DockError::InvalidNode(node))?;
        let (existing_tabs, existing_active) = match existing {
            DockNode::Empty => (Vec::new(), 0),
            DockNode::Tabs { tabs, active } => (tabs.clone(), *active),
            DockNode::Split { .. } => return Err(DockError::InvalidNodeKind(node)),
        };
        let first_index =
            u32::try_from(self.nodes.len()).map_err(|_| DockError::InvalidSnapshot)?;
        let second_index = first_index
            .checked_add(1)
            .ok_or(DockError::InvalidSnapshot)?;
        let existing_node = DockNode::Tabs {
            tabs: existing_tabs,
            active: existing_active,
        };
        let new_node = DockNode::Tabs {
            tabs: vec![new_tab],
            active: 0,
        };
        let (first_node, second_node) = if place_first {
            (new_node, existing_node)
        } else {
            (existing_node, new_node)
        };
        let first = DockNodeId(first_index);
        let second = DockNodeId(second_index);
        self.nodes.push(first_node);
        self.nodes.push(second_node);
        if self.maximized.is_some_and(|(max_node, _)| max_node == node) {
            self.maximized = None;
        }
        if let Some(slot) = self.nodes.get_mut(node.0 as usize) {
            *slot = DockNode::Split {
                axis,
                ratio,
                first,
                second,
            };
        }
        Ok((first, second))
    }

    /// Adds a tab to an empty or tabbed leaf while keeping the current selection.
    pub fn add_tab(&mut self, node: DockNodeId, tab: DockTab) -> Result<(), DockError> {
        let slot = self
            .nodes
            .get_mut(node.0 as usize)
            .ok_or(DockError::InvalidNode(node))?;
        match slot {
            DockNode::Empty => {
                *slot = DockNode::Tabs {
                    tabs: vec![tab],
                    active: 0,
                }
            }
            DockNode::Tabs { tabs, .. } => tabs.push(tab),
            DockNode::Split { .. } => return Err(DockError::InvalidNodeKind(node)),
        }
        Ok(())
    }

    /// Removes and returns a tab, selecting a valid neighboring tab when necessary.
    pub fn remove_tab(&mut self, node: DockNodeId, index: usize) -> Result<DockTab, DockError> {
        let prior_maximized = self.maximized;
        let slot = self
            .nodes
            .get_mut(node.0 as usize)
            .ok_or(DockError::InvalidNode(node))?;
        let DockNode::Tabs { tabs, active } = slot else {
            return Err(DockError::InvalidNodeKind(node));
        };
        if index >= tabs.len() {
            return Err(DockError::InvalidTabIndex {
                index,
                len: tabs.len(),
            });
        }
        let removed = tabs.remove(index);
        if tabs.is_empty() {
            *active = 0;
        } else if *active == index {
            *active = index.min(tabs.len() - 1);
        } else if *active > index {
            *active -= 1;
        }
        if let Some((_, max_index)) = prior_maximized.filter(|(max_node, _)| *max_node == node) {
            self.maximized = if max_index == index {
                None
            } else {
                Some((
                    node,
                    if max_index > index {
                        max_index - 1
                    } else {
                        max_index
                    },
                ))
            };
        }
        Ok(removed)
    }

    /// Selects a tab in a leaf pane.
    pub fn set_active_tab(&mut self, node: DockNodeId, index: usize) -> Result<(), DockError> {
        let slot = self
            .nodes
            .get_mut(node.0 as usize)
            .ok_or(DockError::InvalidNode(node))?;
        let DockNode::Tabs { tabs, active } = slot else {
            return Err(DockError::InvalidNodeKind(node));
        };
        if index >= tabs.len() {
            return Err(DockError::InvalidTabIndex {
                index,
                len: tabs.len(),
            });
        }
        *active = index;
        Ok(())
    }

    /// Updates a split ratio after rejecting non-finite values and clamping finite values.
    pub fn set_split_ratio(&mut self, node: DockNodeId, ratio: f32) -> Result<(), DockError> {
        let ratio = clamp_ratio(ratio)?;
        let slot = self
            .nodes
            .get_mut(node.0 as usize)
            .ok_or(DockError::InvalidNode(node))?;
        let DockNode::Split { ratio: current, .. } = slot else {
            return Err(DockError::InvalidNodeKind(node));
        };
        *current = ratio;
        Ok(())
    }

    /// Stores the collapsed pane and its last logical pixel extent for one edge.
    pub fn collapse_edge(
        &mut self,
        edge: DockEdge,
        node: DockNodeId,
        last_extent_px: Px,
    ) -> Result<(), DockError> {
        if self.node(node).is_none() {
            return Err(DockError::InvalidNode(node));
        }
        if !last_extent_px.0.is_finite() || last_extent_px.0 < 0.0 {
            return Err(DockError::InvalidExtent);
        }
        self.collapsed[edge_index(edge)] = Some((node, last_extent_px));
        Ok(())
    }

    /// Restores and clears one edge's remembered pane and extent.
    pub fn restore_edge(&mut self, edge: DockEdge) -> Option<(DockNodeId, Px)> {
        self.collapsed[edge_index(edge)].take()
    }

    /// Reports whether an edge currently has collapsed pane memory.
    #[must_use]
    pub const fn is_edge_collapsed(&self, edge: DockEdge) -> bool {
        self.collapsed[edge_index(edge)].is_some()
    }

    /// Maximizes one existing tab pane and remembers its exact tab selection.
    pub fn maximize_panel(&mut self, node: DockNodeId, tab_index: usize) -> Result<(), DockError> {
        let Some(DockNode::Tabs { tabs, .. }) = self.node(node) else {
            return if self.node(node).is_some() {
                Err(DockError::InvalidNodeKind(node))
            } else {
                Err(DockError::InvalidNode(node))
            };
        };
        if tab_index >= tabs.len() {
            return Err(DockError::InvalidTabIndex {
                index: tab_index,
                len: tabs.len(),
            });
        }
        self.maximized = Some((node, tab_index));
        Ok(())
    }

    /// Clears maximize state and returns the exact pane and tab selection it held.
    pub fn restore_maximize(&mut self) -> Option<(DockNodeId, usize)> {
        self.maximized.take()
    }

    /// Returns the current maximized pane and tab selection.
    #[must_use]
    pub const fn maximized(&self) -> Option<(DockNodeId, usize)> {
        self.maximized
    }

    /// Returns the checked tab slice for a pane leaf.
    #[must_use]
    pub fn pane_tabs(&self, node: DockNodeId) -> Option<&[DockTab]> {
        match self.node(node)? {
            DockNode::Tabs { tabs, .. } => Some(tabs),
            DockNode::Empty | DockNode::Split { .. } => None,
        }
    }

    /// Returns the current active tab index for a pane leaf.
    #[must_use]
    pub fn active_tab(&self, node: DockNodeId) -> Option<usize> {
        match self.node(node)? {
            DockNode::Tabs { active, .. } => Some(*active),
            DockNode::Empty | DockNode::Split { .. } => None,
        }
    }
}

impl Default for DockTree {
    /// Creates the same single-empty-pane state as `DockTree::new`.
    fn default() -> Self {
        Self::new()
    }
}

/// Rejects non-finite ratios and clamps finite ratios to a useful pane range.
fn clamp_ratio(ratio: f32) -> Result<f32, DockError> {
    if !ratio.is_finite() {
        return Err(DockError::InvalidRatio);
    }
    Ok(ratio.clamp(0.05, 0.95))
}

/// Maps each named edge to its fixed transient-state slot.
const fn edge_index(edge: DockEdge) -> usize {
    match edge {
        DockEdge::Left => 0,
        DockEdge::Right => 1,
        DockEdge::Bottom => 2,
    }
}
