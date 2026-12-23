// @author kongweiguang

//! Validated tree assembly and checked attachment of beyond-window popup subtrees.

use super::semantic::{UiaSemanticNode, UiaSemanticTree, UiaTreeError};
use kpui_types::{DevicePx, NodeId, Point, PopupId, Rect, Size};
use std::collections::{HashMap, HashSet};

/// Mutable assembly surface that freezes into an immutable `Arc<UiaSemanticTree>`.
#[derive(Debug)]
pub struct UiaSemanticTreeBuilder {
    pub(super) root: NodeId,
    pub(super) nodes: HashMap<NodeId, UiaSemanticNode>,
}

impl UiaSemanticTreeBuilder {
    /// Starts a tree around the logical root node ID.
    #[must_use]
    pub fn new(root: NodeId) -> Self {
        Self {
            root,
            nodes: HashMap::new(),
        }
    }

    /// Inserts a node once; duplicate IDs are rejected without replacing prior data.
    pub fn insert(&mut self, node: UiaSemanticNode) -> Result<(), UiaTreeError> {
        if !node.node_id.is_defined() {
            return Err(UiaTreeError::UndefinedNodeId);
        }
        if !valid_bounds(node.bounds) {
            return Err(UiaTreeError::InvalidBounds);
        }
        if self.nodes.contains_key(&node.node_id) {
            return Err(UiaTreeError::DuplicateNodeId);
        }
        self.nodes.insert(node.node_id, node);
        Ok(())
    }

    /// Attaches a detached popup subtree and translates its local pixel bounds to screen space.
    ///
    /// Popup nodes use coordinates local to their popup surface until this operation. The popup root
    /// receives `popup_bounds`, and descendants are translated by its physical screen origin.
    pub fn attach_popup_subtree(
        &mut self,
        popup_id: PopupId,
        anchor_node: NodeId,
        popup_bounds: Rect<DevicePx>,
    ) -> Result<(), UiaTreeError> {
        if !valid_bounds(popup_bounds) {
            return Err(UiaTreeError::InvalidBounds);
        }
        let Some(anchor) = self.nodes.get(&anchor_node) else {
            return Err(UiaTreeError::PopupAnchorMissing);
        };
        let roots: Vec<NodeId> = self
            .nodes
            .values()
            .filter(|node| node.popup_id == Some(popup_id) && node.parent.is_none())
            .map(UiaSemanticNode::node_id)
            .collect();
        if roots.len() != 1 {
            return Err(UiaTreeError::PopupRootMismatch);
        }
        let popup_root = roots[0];
        if popup_root == anchor_node || anchor.children.contains(&popup_root) {
            return Err(UiaTreeError::PopupAlreadyAttached);
        }
        let popup_nodes: Vec<NodeId> = self
            .nodes
            .values()
            .filter(|node| node.popup_id == Some(popup_id))
            .map(UiaSemanticNode::node_id)
            .collect();
        if popup_nodes.is_empty() {
            return Err(UiaTreeError::PopupMissing);
        }
        self.translate_popup_nodes(popup_id, popup_root, popup_bounds, &popup_nodes)?;
        let Some(root_node) = self.nodes.get_mut(&popup_root) else {
            return Err(UiaTreeError::PopupMissing);
        };
        root_node.parent = Some(anchor_node);
        let Some(anchor) = self.nodes.get_mut(&anchor_node) else {
            return Err(UiaTreeError::PopupAnchorMissing);
        };
        anchor.children.push(popup_root);
        Ok(())
    }

    /// Validates a connected, symmetric tree and freezes it for lock-free shared reads.
    pub fn build(self) -> Result<std::sync::Arc<UiaSemanticTree>, UiaTreeError> {
        validate_tree(self.root, &self.nodes)?;
        Ok(std::sync::Arc::new(UiaSemanticTree {
            root: self.root,
            nodes: self.nodes,
        }))
    }

    /// Translates only popup-owned nodes after checking every coordinate for integer overflow.
    fn translate_popup_nodes(
        &mut self,
        popup_id: PopupId,
        popup_root: NodeId,
        popup_bounds: Rect<DevicePx>,
        popup_nodes: &[NodeId],
    ) -> Result<(), UiaTreeError> {
        let origin_x = popup_bounds.origin.x.0;
        let origin_y = popup_bounds.origin.y.0;
        let translations: Option<Vec<(NodeId, Rect<DevicePx>)>> = popup_nodes
            .iter()
            .map(|node_id| {
                let node = self.nodes.get(node_id)?;
                let bounds = if *node_id == popup_root {
                    Some(popup_bounds)
                } else {
                    translate(node.bounds, origin_x, origin_y)
                }?;
                Some((*node_id, bounds))
            })
            .collect();
        let Some(translations) = translations else {
            return Err(UiaTreeError::PopupBoundsOverflow);
        };
        if translations
            .iter()
            .any(|(_, bounds)| !valid_bounds(*bounds))
        {
            return Err(UiaTreeError::PopupBoundsOverflow);
        }
        for (node_id, bounds) in translations {
            let Some(node) = self.nodes.get_mut(&node_id) else {
                return Err(UiaTreeError::PopupMissing);
            };
            if node.popup_id != Some(popup_id) {
                return Err(UiaTreeError::PopupMissing);
            }
            node.bounds = bounds;
        }
        Ok(())
    }
}

/// Checks that the root, parent/child edges, bounds, and reachability form one tree.
fn validate_tree(
    root: NodeId,
    nodes: &HashMap<NodeId, UiaSemanticNode>,
) -> Result<(), UiaTreeError> {
    let Some(root_node) = nodes.get(&root) else {
        return Err(UiaTreeError::RootMissing);
    };
    if root_node.parent.is_some() {
        return Err(UiaTreeError::ParentMismatch);
    }
    for node in nodes.values() {
        if !node.node_id.is_defined() {
            return Err(UiaTreeError::UndefinedNodeId);
        }
        if !valid_bounds(node.bounds) {
            return Err(UiaTreeError::InvalidBounds);
        }
        if node.node_id != root && node.parent.is_none() {
            return Err(UiaTreeError::MissingParent);
        }
        if let Some(parent) = node.parent
            && !nodes.contains_key(&parent)
        {
            return Err(UiaTreeError::MissingParent);
        }
        let mut unique = HashSet::with_capacity(node.children.len());
        for child_id in &node.children {
            if !unique.insert(*child_id) {
                return Err(UiaTreeError::DuplicateChild);
            }
            let Some(child) = nodes.get(child_id) else {
                return Err(UiaTreeError::ParentMismatch);
            };
            if child.parent != Some(node.node_id) {
                return Err(UiaTreeError::ParentMismatch);
            }
        }
    }
    let mut visited = HashSet::with_capacity(nodes.len());
    let mut pending = vec![root];
    while let Some(node_id) = pending.pop() {
        if !visited.insert(node_id) {
            continue;
        }
        if let Some(node) = nodes.get(&node_id) {
            pending.extend(node.children.iter().copied());
        }
    }
    if visited.len() != nodes.len() {
        return Err(UiaTreeError::UnreachableNode);
    }
    Ok(())
}

/// Translates a popup-local rectangle with checked physical screen coordinates.
fn translate(bounds: Rect<DevicePx>, x: i32, y: i32) -> Option<Rect<DevicePx>> {
    Some(Rect {
        origin: Point::new(
            DevicePx(bounds.origin.x.0.checked_add(x)?),
            DevicePx(bounds.origin.y.0.checked_add(y)?),
        ),
        size: Size::new(bounds.size.width, bounds.size.height),
    })
}

/// Validates non-negative physical dimensions while allowing negative monitor origins.
fn valid_bounds(bounds: Rect<DevicePx>) -> bool {
    bounds.size.width.0 >= 0 && bounds.size.height.0 >= 0
}
