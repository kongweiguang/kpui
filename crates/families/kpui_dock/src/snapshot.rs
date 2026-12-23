// @author kongweiguang

//! Scope-free persistence records and tree-to-snapshot conversion.

use std::collections::{HashMap, HashSet};

use kpui_types::{Px, ScopeId};

use crate::{DockEdge, DockError, DockNode, DockNodeId, DockTab, DockTree, SplitAxis};

/// Persistent panel metadata that deliberately contains no runtime scope handle.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PanelDescriptor {
    pub(crate) panel_id: crate::PanelId,
    pub(crate) kind: String,
    pub(crate) title: String,
    pub(crate) state: String,
}

impl PanelDescriptor {
    /// Creates a persistent descriptor with empty title and state text.
    #[must_use]
    pub fn new(panel_id: crate::PanelId, kind: impl Into<String>) -> Self {
        Self {
            panel_id,
            kind: kind.into(),
            title: String::new(),
            state: String::new(),
        }
    }

    /// Sets the optional human-readable title stored with this panel.
    #[must_use]
    pub fn with_title(mut self, title: impl Into<String>) -> Self {
        self.title = title.into();
        self
    }

    /// Sets opaque panel state text stored with this descriptor.
    #[must_use]
    pub fn with_state(mut self, state: impl Into<String>) -> Self {
        self.state = state.into();
        self
    }

    /// Returns the stable panel identifier.
    #[must_use]
    pub const fn panel_id(&self) -> crate::PanelId {
        self.panel_id
    }

    /// Returns the panel kind key.
    #[must_use]
    pub fn kind(&self) -> &str {
        &self.kind
    }

    /// Returns the persisted title text.
    #[must_use]
    pub fn title(&self) -> &str {
        &self.title
    }

    /// Returns the persisted opaque panel state text.
    #[must_use]
    pub fn state(&self) -> &str {
        &self.state
    }
}

/// Scope-free kind of one persisted arena node.
#[derive(Clone, Debug, PartialEq)]
pub enum SnapshotNodeKind {
    /// Empty leaf pane.
    Empty,
    /// Stable panel IDs in tab order and the selected tab index.
    Tabs {
        panels: Vec<crate::PanelId>,
        active: usize,
    },
    /// Split metadata and its two child arena handles.
    Split {
        axis: SplitAxis,
        ratio: f32,
        first: DockNodeId,
        second: DockNodeId,
    },
}

/// One scope-free node record in a persistent dock snapshot.
#[derive(Clone, Debug, PartialEq)]
pub struct SnapshotNode {
    pub(crate) id: DockNodeId,
    pub(crate) kind: SnapshotNodeKind,
}

impl SnapshotNode {
    /// Returns the stable snapshot-local arena index.
    #[must_use]
    pub const fn id(&self) -> DockNodeId {
        self.id
    }

    /// Returns this node's persistent topology record.
    #[must_use]
    pub const fn kind(&self) -> &SnapshotNodeKind {
        &self.kind
    }
}

/// Remembered collapsed edge data, independent of any runtime scope.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CollapsedEdgeMemory {
    pub(crate) edge: DockEdge,
    pub(crate) node: DockNodeId,
    pub(crate) last_extent_px: Px,
}

impl CollapsedEdgeMemory {
    /// Returns the collapsed edge name.
    #[must_use]
    pub const fn edge(&self) -> DockEdge {
        self.edge
    }

    /// Returns the associated snapshot node handle.
    #[must_use]
    pub const fn node(&self) -> DockNodeId {
        self.node
    }

    /// Returns the saved logical extent in pixels.
    #[must_use]
    pub const fn last_extent_px(&self) -> Px {
        self.last_extent_px
    }
}

/// Persistent topology, panel descriptions, and collapsed edge memory only.
#[derive(Clone, Debug, PartialEq)]
pub struct DockSnapshot {
    pub(crate) root: DockNodeId,
    pub(crate) nodes: Vec<SnapshotNode>,
    pub(crate) collapsed: Vec<CollapsedEdgeMemory>,
    pub(crate) panels: Vec<PanelDescriptor>,
}

impl DockSnapshot {
    /// Returns the snapshot root handle.
    #[must_use]
    pub const fn root(&self) -> DockNodeId {
        self.root
    }

    /// Returns node records in arena-index order.
    #[must_use]
    pub fn nodes(&self) -> &[SnapshotNode] {
        &self.nodes
    }

    /// Returns remembered collapsed edges in left, right, bottom order.
    #[must_use]
    pub fn collapsed_edges(&self) -> &[CollapsedEdgeMemory] {
        &self.collapsed
    }

    /// Returns panel descriptors sorted by stable panel identifier.
    #[must_use]
    pub fn panels(&self) -> &[PanelDescriptor] {
        &self.panels
    }
}

impl DockTree {
    /// Captures topology and describes each tab without copying runtime scope handles.
    pub fn to_snapshot(
        &self,
        describe: impl Fn(&DockTab) -> Result<PanelDescriptor, DockError>,
    ) -> Result<DockSnapshot, DockError> {
        let mut panels = Vec::new();
        let mut used_ids = HashSet::new();
        let mut nodes = Vec::with_capacity(self.nodes.len());
        for (index, node) in self.nodes.iter().enumerate() {
            let id = DockNodeId::from_index(
                u32::try_from(index).map_err(|_| DockError::InvalidSnapshot)?,
            );
            let kind = match node {
                DockNode::Empty => SnapshotNodeKind::Empty,
                DockNode::Tabs { tabs, active } => {
                    if (*active >= tabs.len() && !tabs.is_empty())
                        || (tabs.is_empty() && *active != 0)
                    {
                        return Err(DockError::InvalidSnapshot);
                    }
                    let mut ids = Vec::with_capacity(tabs.len());
                    for tab in tabs {
                        let tab_id = tab.panel_id().ok_or(DockError::MissingPanelId)?;
                        let descriptor = describe(tab)?;
                        if descriptor.panel_id() != tab_id {
                            return Err(DockError::PanelIdMismatch);
                        }
                        if !used_ids.insert(tab_id.value()) {
                            return Err(DockError::DuplicatePanelId(tab_id.value()));
                        }
                        ids.push(tab_id);
                        panels.push(descriptor);
                    }
                    SnapshotNodeKind::Tabs {
                        panels: ids,
                        active: *active,
                    }
                }
                DockNode::Split {
                    axis,
                    ratio,
                    first,
                    second,
                } => SnapshotNodeKind::Split {
                    axis: *axis,
                    ratio: *ratio,
                    first: *first,
                    second: *second,
                },
            };
            nodes.push(SnapshotNode { id, kind });
        }
        panels.sort_by_key(|panel| panel.panel_id().value());
        let collapsed = self.collapsed_records();
        let snapshot = DockSnapshot {
            root: self.root,
            nodes,
            collapsed,
            panels,
        };
        validate_snapshot(&snapshot)?;
        Ok(snapshot)
    }

    /// Copies remembered edge state into deterministic left, right, bottom order.
    fn collapsed_records(&self) -> Vec<CollapsedEdgeMemory> {
        [DockEdge::Left, DockEdge::Right, DockEdge::Bottom]
            .into_iter()
            .enumerate()
            .filter_map(|(index, edge)| {
                self.collapsed[index].map(|(node, last_extent_px)| CollapsedEdgeMemory {
                    edge,
                    node,
                    last_extent_px,
                })
            })
            .collect()
    }
}

/// Resolves fresh runtime scopes and reconstructs the live tree from scope-free records.
pub fn restore_from_snapshot(
    snapshot: &DockSnapshot,
    mut mount: impl FnMut(&PanelDescriptor) -> Result<ScopeId, DockError>,
) -> Result<DockTree, DockError> {
    validate_snapshot(snapshot)?;
    let mut mounted = HashMap::with_capacity(snapshot.panels.len());
    let mut scope_ids = HashSet::new();
    for panel in &snapshot.panels {
        let scope = mount(panel)?;
        if !scope.is_defined() {
            return Err(DockError::InvalidMountedScope);
        }
        if !scope_ids.insert(scope.raw()) {
            return Err(DockError::DuplicateMountedScope);
        }
        mounted.insert(panel.panel_id().value(), scope);
    }
    let mut nodes = Vec::with_capacity(snapshot.nodes.len());
    for record in &snapshot.nodes {
        nodes.push(restore_node(record, &mounted)?);
    }
    let mut tree = DockTree::new();
    tree.nodes = nodes;
    tree.root = snapshot.root;
    for memory in &snapshot.collapsed {
        tree.collapsed[edge_slot(memory.edge)] = Some((memory.node, memory.last_extent_px));
    }
    Ok(tree)
}

/// Rebuilds one live node after all panel scopes have been resolved.
fn restore_node(
    record: &SnapshotNode,
    mounted: &HashMap<u64, ScopeId>,
) -> Result<DockNode, DockError> {
    match &record.kind {
        SnapshotNodeKind::Empty => Ok(DockNode::Empty),
        SnapshotNodeKind::Tabs { panels, active } => {
            let mut tabs = Vec::with_capacity(panels.len());
            for panel in panels {
                let scope = mounted
                    .get(&panel.value())
                    .copied()
                    .ok_or(DockError::InvalidSnapshot)?;
                tabs.push(DockTab::new(scope, 0).with_panel_id(*panel));
            }
            Ok(DockNode::Tabs {
                tabs,
                active: *active,
            })
        }
        SnapshotNodeKind::Split {
            axis,
            ratio,
            first,
            second,
        } => Ok(DockNode::Split {
            axis: *axis,
            ratio: *ratio,
            first: *first,
            second: *second,
        }),
    }
}

/// Validates arena indexing, graph reachability, panel references, and edge memory.
pub(super) fn validate_snapshot(snapshot: &DockSnapshot) -> Result<(), DockError> {
    let count = snapshot.nodes.len();
    if count == 0 || snapshot.root.index() as usize >= count {
        return Err(DockError::InvalidSnapshot);
    }
    let mut by_index = vec![None; count];
    for node in &snapshot.nodes {
        let index = node.id.index() as usize;
        let slot = by_index.get_mut(index).ok_or(DockError::InvalidSnapshot)?;
        if slot.is_some() {
            return Err(DockError::InvalidSnapshot);
        }
        *slot = Some(&node.kind);
    }
    if by_index.iter().any(Option::is_none) {
        return Err(DockError::InvalidSnapshot);
    }
    let mut parents = vec![0_u8; count];
    let mut referenced_panels = HashSet::new();
    for kind in by_index.iter().flatten() {
        match kind {
            SnapshotNodeKind::Empty => {}
            SnapshotNodeKind::Tabs { panels, active } => {
                if (*active >= panels.len() && !panels.is_empty())
                    || (panels.is_empty() && *active != 0)
                {
                    return Err(DockError::InvalidSnapshot);
                }
                for panel in panels {
                    if !referenced_panels.insert(panel.value()) {
                        return Err(DockError::DuplicatePanelId(panel.value()));
                    }
                }
            }
            SnapshotNodeKind::Split {
                ratio,
                first,
                second,
                ..
            } => {
                if !ratio.is_finite() || !(0.05..=0.95).contains(ratio) {
                    return Err(DockError::InvalidSnapshot);
                }
                increment_parent(&mut parents, *first)?;
                increment_parent(&mut parents, *second)?;
            }
        }
    }
    validate_graph(snapshot.root, &by_index, &parents)?;
    validate_panel_records(&snapshot.panels, &referenced_panels)?;
    validate_edges(&snapshot.collapsed, count)?;
    Ok(())
}

/// Counts one checked incoming split edge for a snapshot node.
fn increment_parent(parents: &mut [u8], child: DockNodeId) -> Result<(), DockError> {
    let count = parents
        .get_mut(child.index() as usize)
        .ok_or(DockError::InvalidSnapshot)?;
    *count = count.checked_add(1).ok_or(DockError::InvalidSnapshot)?;
    if *count > 1 {
        return Err(DockError::InvalidSnapshot);
    }
    Ok(())
}

/// Ensures every arena record is reachable exactly once from the root.
fn validate_graph(
    root: DockNodeId,
    nodes: &[Option<&SnapshotNodeKind>],
    parents: &[u8],
) -> Result<(), DockError> {
    let root_index = root.index() as usize;
    if parents.get(root_index) != Some(&0)
        || parents.iter().filter(|count| **count == 0).count() != 1
    {
        return Err(DockError::InvalidSnapshot);
    }
    let mut visited = vec![false; parents.len()];
    let mut pending = vec![root_index];
    while let Some(index) = pending.pop() {
        let visited_slot = visited.get_mut(index).ok_or(DockError::InvalidSnapshot)?;
        if *visited_slot {
            return Err(DockError::InvalidSnapshot);
        }
        *visited_slot = true;
        match nodes.get(index).and_then(|node| *node) {
            Some(SnapshotNodeKind::Split { first, second, .. }) => {
                pending.push(second.index() as usize);
                pending.push(first.index() as usize);
            }
            Some(SnapshotNodeKind::Empty | SnapshotNodeKind::Tabs { .. }) => {}
            None => return Err(DockError::InvalidSnapshot),
        }
    }
    if visited.iter().any(|seen| !seen) {
        return Err(DockError::InvalidSnapshot);
    }
    Ok(())
}

/// Checks the descriptor set matches all tab references exactly once.
fn validate_panel_records(
    panels: &[PanelDescriptor],
    referenced: &HashSet<u64>,
) -> Result<(), DockError> {
    let mut records = HashSet::new();
    for panel in panels {
        let id = panel.panel_id().value();
        if !records.insert(id) {
            return Err(DockError::DuplicatePanelId(id));
        }
    }
    if &records != referenced {
        return Err(DockError::InvalidSnapshot);
    }
    Ok(())
}

/// Checks edge uniqueness, node references, and saved logical extents.
fn validate_edges(edges: &[CollapsedEdgeMemory], node_count: usize) -> Result<(), DockError> {
    let mut seen = [false; 3];
    for memory in edges {
        let slot = edge_slot(memory.edge);
        if seen[slot]
            || memory.node.index() as usize >= node_count
            || !memory.last_extent_px.0.is_finite()
            || memory.last_extent_px.0 < 0.0
        {
            return Err(DockError::InvalidSnapshot);
        }
        seen[slot] = true;
    }
    Ok(())
}

/// Maps a named edge to its fixed transient-state slot.
pub(super) const fn edge_slot(edge: DockEdge) -> usize {
    match edge {
        DockEdge::Left => 0,
        DockEdge::Right => 1,
        DockEdge::Bottom => 2,
    }
}
