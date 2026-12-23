// @author kongweiguang

//! Virtual flattening of committed scope mounts into one iterative layout tree.

use super::{LayoutEngine, LayoutResult, LayoutTree};
use crate::{Constraints, LayoutError};
use kpui_kernel::{Kernel, Slot};
use kpui_text::TextBackend;
use kpui_types::{DevicePx, Rect, ScaleFactor, ScopeId};
use std::collections::{HashMap, HashSet};

/// Maximum combined node and mount depth accepted by the virtual forest.
pub const MAX_MOUNT_FOREST_DEPTH: usize = 128;

/// Stable address of a layout node inside one committed scope.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct LayoutAddress {
    scope: ScopeId,
    local_slot: u32,
}

impl LayoutAddress {
    /// Creates an address using a scope and its local layout slot index.
    #[must_use]
    pub const fn new(scope: ScopeId, local_slot: u32) -> Self {
        Self { scope, local_slot }
    }

    /// Returns the owning scope.
    #[must_use]
    pub const fn scope(self) -> ScopeId {
        self.scope
    }

    /// Returns the local slot index.
    #[must_use]
    pub const fn local_slot(self) -> u32 {
        self.local_slot
    }
}

/// Cross-scope context retained for one explicit child mount.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MountFrame {
    host_node: LayoutAddress,
    child_scope: ScopeId,
    logical_origin: [f64; 2],
    constraints: Constraints,
    inherited_transform: [f64; 6],
    inherited_clip: Option<[f64; 4]>,
}

impl MountFrame {
    /// Returns the host slot address.
    #[must_use]
    pub const fn host_node(self) -> LayoutAddress {
        self.host_node
    }

    /// Returns the attached scope.
    #[must_use]
    pub const fn child_scope(self) -> ScopeId {
        self.child_scope
    }

    /// Returns the canonical logical origin of the host node.
    #[must_use]
    pub const fn logical_origin(self) -> [f64; 2] {
        self.logical_origin
    }

    /// Returns the constraints applied to the child scope root.
    #[must_use]
    pub const fn constraints(self) -> Constraints {
        self.constraints
    }

    /// Returns the transform inherited across this mount edge.
    #[must_use]
    pub const fn inherited_transform(self) -> [f64; 6] {
        self.inherited_transform
    }

    /// Returns the optional clip inherited across this mount edge.
    #[must_use]
    pub const fn inherited_clip(self) -> Option<[f64; 4]> {
        self.inherited_clip
    }
}

/// Layout trees keyed by scope for committed mount-forest traversal.
#[derive(Clone, Debug)]
pub struct LayoutForest {
    root_scope: ScopeId,
    scopes: Vec<(ScopeId, LayoutTree)>,
}

impl LayoutForest {
    /// Creates a forest input and rejects duplicate or missing scope layouts.
    pub fn new(
        root_scope: ScopeId,
        scopes: Vec<(ScopeId, LayoutTree)>,
    ) -> Result<Self, LayoutError> {
        let mut seen = HashSet::with_capacity(scopes.len());
        if scopes.iter().any(|(scope, _)| !seen.insert(*scope)) {
            return Err(LayoutError::ConstraintViolation);
        }
        if !seen.contains(&root_scope) {
            return Err(LayoutError::MissingMountScope(root_scope));
        }
        Ok(Self { root_scope, scopes })
    }

    /// Returns the root scope selected for the flattened layout.
    #[must_use]
    pub const fn root_scope(&self) -> ScopeId {
        self.root_scope
    }
}

/// Flattened geometry and its mapping back to scope-local layout addresses.
#[derive(Clone, Debug)]
pub struct ForestLayoutResult {
    layout: LayoutResult,
    addresses: Vec<LayoutAddress>,
    mount_frames: Vec<MountFrame>,
}

impl ForestLayoutResult {
    /// Returns the flattened five-pass layout output.
    #[must_use]
    pub const fn layout(&self) -> &LayoutResult {
        &self.layout
    }

    /// Returns flattened addresses in the same order as layout boxes.
    #[must_use]
    pub fn addresses(&self) -> &[LayoutAddress] {
        &self.addresses
    }

    /// Returns cross-scope frames with canonical host origins and resolved constraints.
    #[must_use]
    pub fn mount_frames(&self) -> &[MountFrame] {
        &self.mount_frames
    }

    /// Finds a flattened node index by its stable scope-local address.
    #[must_use]
    pub fn index_of(&self, address: LayoutAddress) -> Option<usize> {
        self.addresses
            .iter()
            .position(|candidate| *candidate == address)
    }

    /// Returns physical bounds for one scope-local node address.
    #[must_use]
    pub fn physical_bounds(&self, address: LayoutAddress) -> Option<Rect<DevicePx>> {
        self.index_of(address)
            .and_then(|index| self.layout.physical_bounds().get(index).copied())
    }
}

struct ScopeVisit {
    scope: ScopeId,
    parent_frame: Option<PendingMountFrame>,
    depth_base: usize,
    transform: [f64; 6],
    clip: Option<[f64; 4]>,
}

struct MountScopeInput<'a> {
    scope: ScopeId,
    tree: &'a LayoutTree,
    depth_base: usize,
    transform: [f64; 6],
    clip: Option<[f64; 4]>,
    base: usize,
    local_depths: &'a [usize],
    addresses: &'a [LayoutAddress],
}

struct PendingMountFrame {
    host: LayoutAddress,
    host_index: usize,
    child_scope: ScopeId,
    child_root_index: usize,
    transform: [f64; 6],
    clip: Option<[f64; 4]>,
}

impl LayoutEngine {
    /// Runs all five layout passes over the virtual forest of committed explicit mounts.
    pub fn layout_mount_forest(
        &mut self,
        kernel: &Kernel,
        forest: &LayoutForest,
        root_constraints: Constraints,
        scale_factor: ScaleFactor,
        text_backend: Option<&dyn TextBackend>,
    ) -> Result<ForestLayoutResult, LayoutError> {
        let flattened = flatten_mount_forest(kernel, forest)?;
        let layout = self.layout(
            &flattened.tree,
            root_constraints,
            scale_factor,
            text_backend,
        )?;
        let mount_frames = flattened
            .pending_frames
            .into_iter()
            .map(|pending| MountFrame {
                host_node: pending.host,
                child_scope: pending.child_scope,
                logical_origin: layout.logical_origins()[pending.host_index],
                constraints: layout.constraints[pending.child_root_index],
                inherited_transform: pending.transform,
                inherited_clip: pending.clip,
            })
            .collect();
        Ok(ForestLayoutResult {
            layout,
            addresses: flattened.addresses,
            mount_frames,
        })
    }
}

struct FlattenedForest {
    tree: LayoutTree,
    addresses: Vec<LayoutAddress>,
    pending_frames: Vec<PendingMountFrame>,
}

/// Builds a combined flat tree using an explicit scope stack and checked global depth.
fn flatten_mount_forest(
    kernel: &Kernel,
    forest: &LayoutForest,
) -> Result<FlattenedForest, LayoutError> {
    let layouts: HashMap<_, _> = forest
        .scopes
        .iter()
        .map(|(scope, tree)| (*scope, tree))
        .collect();
    let mut visits = vec![ScopeVisit {
        scope: forest.root_scope,
        parent_frame: None,
        depth_base: 1,
        transform: [1.0, 0.0, 0.0, 1.0, 0.0, 0.0],
        clip: None,
    }];
    let mut visited_scopes = HashSet::with_capacity(forest.scopes.len());
    let mut nodes = Vec::new();
    let mut addresses = Vec::new();
    let mut pending_frames = Vec::new();
    let mut flattened_root = None;

    while let Some(visit) = visits.pop() {
        let ScopeVisit {
            scope,
            parent_frame,
            depth_base,
            transform,
            clip,
        } = visit;
        if !visited_scopes.insert(scope) {
            return Err(LayoutError::DuplicateMountScope(scope));
        }
        let tree = layouts
            .get(&scope)
            .copied()
            .ok_or(LayoutError::MissingMountScope(scope))?;
        let local_depths = tree_depths(tree)?;
        validate_scope_depth(depth_base, &local_depths)?;
        let (base, root_index) = append_scope_nodes(&mut nodes, &mut addresses, scope, tree)?;
        if let Some(mut frame) = parent_frame {
            frame.child_root_index = root_index;
            nodes
                .get_mut(frame.host_index)
                .ok_or(LayoutError::ConstraintViolation)?
                .children
                .push(root_index);
            pending_frames.push(frame);
        } else {
            flattened_root = Some(root_index);
        }
        let child_visits = mounted_scope_visits(
            kernel,
            &layouts,
            MountScopeInput {
                scope,
                tree,
                depth_base,
                transform,
                clip,
                base,
                local_depths: &local_depths,
                addresses: &addresses,
            },
        )?;
        visits.extend(child_visits.into_iter().rev());
    }
    if visited_scopes.len() != forest.scopes.len() {
        return Err(LayoutError::ConstraintViolation);
    }
    let tree = LayoutTree::new(
        nodes,
        flattened_root.ok_or(LayoutError::ConstraintViolation)?,
    )?;
    Ok(FlattenedForest {
        tree,
        addresses,
        pending_frames,
    })
}

/// Appends one scope's cloned nodes and remaps its child indices into the combined tree.
fn append_scope_nodes(
    nodes: &mut Vec<super::LayoutNode>,
    addresses: &mut Vec<LayoutAddress>,
    scope: ScopeId,
    tree: &LayoutTree,
) -> Result<(usize, usize), LayoutError> {
    let base = nodes.len();
    for (local_slot, node) in tree.nodes.iter().enumerate() {
        let mut flattened = node.clone();
        flattened.children = node.children.iter().map(|child| base + child).collect();
        nodes.push(flattened);
        addresses.push(LayoutAddress::new(
            scope,
            u32::try_from(local_slot).map_err(|_| LayoutError::ConstraintViolation)?,
        ));
    }
    Ok((base, base + tree.root))
}

/// Checks the node and mount depth before adding another scope's nodes.
fn validate_scope_depth(base: usize, local_depths: &[usize]) -> Result<(), LayoutError> {
    let max_depth = local_depths.iter().copied().max().unwrap_or(0);
    if base.saturating_add(max_depth) > MAX_MOUNT_FOREST_DEPTH {
        return Err(LayoutError::MountForestDepthExceeded {
            limit: MAX_MOUNT_FOREST_DEPTH,
        });
    }
    Ok(())
}

/// Queues explicit child mounts with inherited transform and clip state.
fn mounted_scope_visits(
    kernel: &Kernel,
    layouts: &HashMap<ScopeId, &LayoutTree>,
    input: MountScopeInput<'_>,
) -> Result<Vec<ScopeVisit>, LayoutError> {
    let mut children = Vec::new();
    for mount in kernel
        .committed_mounts(input.scope)
        .ok_or(LayoutError::ConstraintViolation)?
    {
        if mount.component_id().is_some() {
            continue;
        }
        let child_scope = kernel
            .mounted_child(mount)
            .ok_or(LayoutError::ConstraintViolation)?;
        let host_local = if mount.slot_index() == Slot::NONE_INDEX {
            input.tree.root
        } else {
            usize::try_from(mount.slot_index()).map_err(|_| LayoutError::ConstraintViolation)?
        };
        let host_depth = *input
            .local_depths
            .get(host_local)
            .ok_or(LayoutError::ConstraintViolation)?;
        let child_depth_base = input
            .depth_base
            .saturating_add(host_depth)
            .saturating_add(2);
        let host_index = input.base + host_local;
        let host = *input
            .addresses
            .get(host_index)
            .ok_or(LayoutError::ConstraintViolation)?;
        if !layouts.contains_key(&child_scope) {
            return Err(LayoutError::MissingMountScope(child_scope));
        }
        children.push(ScopeVisit {
            scope: child_scope,
            parent_frame: Some(PendingMountFrame {
                host,
                host_index,
                child_scope,
                child_root_index: 0,
                transform: input.transform,
                clip: input.clip,
            }),
            depth_base: child_depth_base,
            transform: input.transform,
            clip: input.clip,
        });
    }
    Ok(children)
}

/// Computes local node depths iteratively without recursive calls or an implicit call stack.
fn tree_depths(tree: &LayoutTree) -> Result<Vec<usize>, LayoutError> {
    let mut depths = vec![usize::MAX; tree.nodes.len()];
    let mut stack = vec![(tree.root, 0_usize)];
    while let Some((index, depth)) = stack.pop() {
        let Some(current) = depths.get_mut(index) else {
            return Err(LayoutError::ConstraintViolation);
        };
        if *current != usize::MAX {
            return Err(LayoutError::CyclicMeasureDependency);
        }
        *current = depth;
        for child in tree.nodes[index].children.iter().rev() {
            stack.push((*child, depth.saturating_add(1)));
        }
    }
    if depths.contains(&usize::MAX) {
        return Err(LayoutError::CyclicMeasureDependency);
    }
    Ok(depths)
}

#[cfg(test)]
mod tests;
