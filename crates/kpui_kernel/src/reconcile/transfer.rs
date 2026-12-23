// @author kongweiguang

//! Atomic mounted-scope transfer with revision checks and mount declaration updates.

use super::{Kernel, ReconcileError};
use crate::node_arena::NodeMeta;
use crate::payload::MountDescriptor;
use crate::slot::{Slot, SlotFlags};
use kpui_types::{LocalNodeKey, NodeId, ScopeId};
use std::collections::{HashMap, HashSet};

/// Optimistic request to move one explicit child scope between committed mount slots.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TransferRequest {
    child: ScopeId,
    expected_source: NodeId,
    destination: NodeId,
    expected_mount_revision: u64,
}

impl TransferRequest {
    /// Creates a request that is accepted only while the mount revision still matches.
    #[must_use]
    pub const fn new(
        child: ScopeId,
        expected_source: NodeId,
        destination: NodeId,
        expected_mount_revision: u64,
    ) -> Self {
        Self {
            child,
            expected_source,
            destination,
            expected_mount_revision,
        }
    }

    /// Returns the scope whose mount is moving.
    #[must_use]
    pub const fn child(self) -> ScopeId {
        self.child
    }

    /// Returns the mount node that must currently own `child`.
    #[must_use]
    pub const fn expected_source(self) -> NodeId {
        self.expected_source
    }

    /// Returns the target mount node.
    #[must_use]
    pub const fn destination(self) -> NodeId {
        self.destination
    }

    /// Returns the optimistic revision observed when this request was created.
    #[must_use]
    pub const fn expected_mount_revision(self) -> u64 {
        self.expected_mount_revision
    }
}

/// Prepared state for one atomic mount transfer batch.
struct TransferCandidate {
    next_revision: u64,
    mounts: HashMap<ScopeId, Vec<MountDescriptor>>,
    nodes: HashMap<NodeId, NodeMeta>,
    roots: Vec<ScopeRootCandidate>,
}

/// Child-scope root metadata updated together with its parent mount.
struct ScopeRootCandidate {
    child: ScopeId,
    root_id: NodeId,
    metadata: NodeMeta,
}

/// Applies a transfer batch as one candidate update to mount declarations and parent links.
pub(super) fn transfer_mounted_scopes(
    kernel: &mut Kernel,
    requests: &[TransferRequest],
) -> Result<(), ReconcileError> {
    if requests.is_empty() {
        return Ok(());
    }
    let candidate = prepare_transfer(kernel, requests)?;
    publish_transfer(kernel, requests, candidate);
    Ok(())
}

/// Builds every changed mount and node record before publishing any of them.
fn prepare_transfer(
    kernel: &Kernel,
    requests: &[TransferRequest],
) -> Result<TransferCandidate, ReconcileError> {
    let next_revision = next_mount_revision(kernel, requests)?;
    validate_requests(kernel, requests)?;
    let mounts = build_mount_candidates(kernel, requests)?;
    let (nodes, roots) = build_node_candidates(kernel, requests)?;
    Ok(TransferCandidate {
        next_revision,
        mounts,
        nodes,
        roots,
    })
}

/// Checks optimistic revision equality before any other candidate work or mutation.
fn next_mount_revision(
    kernel: &Kernel,
    requests: &[TransferRequest],
) -> Result<u64, ReconcileError> {
    for request in requests {
        if request.expected_mount_revision != kernel.mount_revision {
            return Err(ReconcileError::StaleMountRevision {
                expected: request.expected_mount_revision,
                current: kernel.mount_revision,
            });
        }
    }
    kernel
        .mount_revision
        .checked_add(1)
        .ok_or(ReconcileError::MountRevisionExhausted)
}

/// Validates unique sources, destinations, explicit mounts, occupancy, and attachment cycles.
fn validate_requests(kernel: &Kernel, requests: &[TransferRequest]) -> Result<(), ReconcileError> {
    let mut children = HashSet::with_capacity(requests.len());
    let mut sources = HashSet::with_capacity(requests.len());
    let mut destinations = HashSet::with_capacity(requests.len());
    for request in requests {
        if !children.insert(request.child)
            || !sources.insert(request.expected_source)
            || !destinations.insert(request.destination)
        {
            return Err(ReconcileError::InvalidTransfer);
        }
        let source = kernel
            .nodes
            .get(request.expected_source)
            .ok_or(ReconcileError::InvalidTransfer)?;
        if source.mounted_scope() != Some(request.child) {
            return Err(ReconcileError::InvalidTransfer);
        }
        validate_explicit_mount(kernel, request.expected_source, request.child)?;
        let target = kernel
            .nodes
            .get(request.destination)
            .ok_or(ReconcileError::InvalidTransfer)?;
        if request.destination != request.expected_source {
            validate_mount_target(kernel, request.destination, target)?;
            if let Some(occupant) = target.mounted_scope()
                && !requests.iter().any(|other| other.child == occupant)
            {
                return Err(ReconcileError::MountDestinationOccupied);
            }
        }
        reject_ancestor_cycle(kernel, request.child, target.scope())?;
    }
    Ok(())
}

/// Builds declaration snapshots after removing every source and inserting every destination.
fn build_mount_candidates(
    kernel: &Kernel,
    requests: &[TransferRequest],
) -> Result<HashMap<ScopeId, Vec<MountDescriptor>>, ReconcileError> {
    let mut candidates = HashMap::<ScopeId, Vec<MountDescriptor>>::new();
    for request in requests {
        if request.expected_source == request.destination {
            continue;
        }
        let source = kernel
            .nodes
            .get(request.expected_source)
            .ok_or(ReconcileError::InvalidTransfer)?;
        let mounts = candidates
            .entry(source.scope())
            .or_insert_with(|| current_mounts(kernel, source.scope()));
        let source_slot = descriptor_slot(kernel, request.expected_source)?;
        let before = mounts.len();
        mounts.retain(|mount| {
            mount.slot_index() != source_slot || mount.child_scope() != request.child
        });
        if mounts.len() == before {
            return Err(ReconcileError::InvalidTransfer);
        }
    }
    for request in requests {
        if request.expected_source == request.destination {
            continue;
        }
        let target = kernel
            .nodes
            .get(request.destination)
            .ok_or(ReconcileError::InvalidTransfer)?;
        let target_slot = descriptor_slot(kernel, request.destination)?;
        let mounts = candidates
            .entry(target.scope())
            .or_insert_with(|| current_mounts(kernel, target.scope()));
        if mounts.iter().any(|mount| {
            mount.slot_index() == target_slot
                && (mount.child_scope().is_defined() || mount.component_id().is_some())
        }) {
            return Err(ReconcileError::MountDestinationOccupied);
        }
        mounts.push(MountDescriptor::new(target_slot, request.child, None));
    }
    validate_mount_candidates(&candidates)?;
    for mounts in candidates.values_mut() {
        mounts.sort_by_key(|mount| mount.slot_index());
    }
    Ok(candidates)
}

/// Rejects duplicate child-scope declarations inside one host scope candidate.
fn validate_mount_candidates(
    candidates: &HashMap<ScopeId, Vec<MountDescriptor>>,
) -> Result<(), ReconcileError> {
    for mounts in candidates.values() {
        let mut seen = HashSet::with_capacity(mounts.len());
        if mounts
            .iter()
            .any(|mount| mount.child_scope().is_defined() && !seen.insert(mount.child_scope()))
        {
            return Err(ReconcileError::DuplicateMount);
        }
    }
    Ok(())
}

/// Builds persistent host-node and child-root metadata candidates for all requests.
fn build_node_candidates(
    kernel: &Kernel,
    requests: &[TransferRequest],
) -> Result<(HashMap<NodeId, NodeMeta>, Vec<ScopeRootCandidate>), ReconcileError> {
    let mut nodes = HashMap::<NodeId, NodeMeta>::new();
    let mut roots = Vec::with_capacity(requests.len());
    for request in requests {
        if request.expected_source == request.destination {
            continue;
        }
        let source = kernel
            .nodes
            .get(request.expected_source)
            .ok_or(ReconcileError::InvalidTransfer)?;
        let mut cleared = source.clone();
        cleared.mounted_scope = None;
        nodes.insert(request.expected_source, cleared);
    }
    for request in requests {
        if request.expected_source == request.destination {
            continue;
        }
        let target = kernel
            .nodes
            .get(request.destination)
            .ok_or(ReconcileError::InvalidTransfer)?;
        let mut mounted = target.clone();
        mounted.mounted_scope = Some(request.child);
        nodes.insert(request.destination, mounted);
    }
    for request in requests {
        if request.expected_source == request.destination {
            continue;
        }
        let record = kernel
            .scopes
            .get(request.child)
            .ok_or(ReconcileError::StaleScope)?;
        let mut root = kernel
            .nodes
            .get(record.scope_root)
            .cloned()
            .ok_or(ReconcileError::StaleScope)?;
        root.parent = request.destination;
        roots.push(ScopeRootCandidate {
            child: request.child,
            root_id: record.scope_root,
            metadata: root,
        });
    }
    Ok((nodes, roots))
}

/// Publishes the fully checked node, scope-parent, mount declaration, and revision candidates.
fn publish_transfer(
    kernel: &mut Kernel,
    requests: &[TransferRequest],
    candidate: TransferCandidate,
) {
    for (node, metadata) in candidate.nodes {
        let _ = kernel.nodes.update(node, metadata);
    }
    for root in candidate.roots {
        let _ = kernel.nodes.update(root.root_id, root.metadata);
        if let Some(record) = kernel.scopes.get_mut(root.child) {
            record.parent_mount = requests
                .iter()
                .find(|request| request.child == root.child)
                .map_or(NodeId::INVALID, |request| request.destination);
        }
    }
    for (scope, mounts) in candidate.mounts {
        if let Some(record) = kernel.scopes.get(scope) {
            let base = record.committed.payloads.mounts();
            let removed = base
                .iter()
                .copied()
                .filter(|mount| !mounts.contains(mount))
                .collect();
            let added = mounts
                .iter()
                .copied()
                .filter(|mount| !base.contains(mount))
                .collect();
            kernel
                .mount_overrides
                .insert(scope, super::MountOverride { removed, added });
        }
    }
    kernel.mount_revision = candidate.next_revision;
}

/// Finds the explicit descriptor that currently backs a mount node.
fn validate_explicit_mount(
    kernel: &Kernel,
    node: NodeId,
    child: ScopeId,
) -> Result<(), ReconcileError> {
    let meta = kernel
        .nodes
        .get(node)
        .ok_or(ReconcileError::InvalidTransfer)?;
    let slot = descriptor_slot(kernel, node)?;
    let has_explicit = kernel.committed_mounts(meta.scope()).is_some_and(|mounts| {
        mounts.into_iter().any(|mount| {
            mount.slot_index() == slot
                && mount.child_scope() == child
                && mount.component_id().is_none()
        })
    });
    if has_explicit {
        return Ok(());
    }
    if kernel.committed_mounts(meta.scope()).is_some_and(|mounts| {
        mounts
            .into_iter()
            .any(|mount| mount.slot_index() == slot && mount.component_id().is_some())
    }) {
        return Err(ReconcileError::ComponentOwnedMount);
    }
    Err(ReconcileError::InvalidTransfer)
}

/// Checks that a target is a live root or a slot flagged as a possible mount host.
fn validate_mount_target(
    kernel: &Kernel,
    node: NodeId,
    meta: &NodeMeta,
) -> Result<(), ReconcileError> {
    let record = kernel
        .scopes
        .get(meta.scope())
        .ok_or(ReconcileError::InvalidTransfer)?;
    if node == record.scope_root {
        return Ok(());
    }
    let slots = kernel
        .slot_pool
        .get(record.active)
        .ok_or(ReconcileError::InvalidTransfer)?;
    let slot = slots
        .get(usize::from(meta.slot_index()))
        .ok_or(ReconcileError::InvalidTransfer)?;
    if slot.flags & SlotFlags::HAS_MOUNT == 0 {
        return Err(ReconcileError::InvalidTransfer);
    }
    Ok(())
}

/// Uses a sentinel slot index for a scope root, which is not stored in its active chunk.
fn descriptor_slot(kernel: &Kernel, node: NodeId) -> Result<u32, ReconcileError> {
    let meta = kernel
        .nodes
        .get(node)
        .ok_or(ReconcileError::InvalidTransfer)?;
    let record = kernel
        .scopes
        .get(meta.scope())
        .ok_or(ReconcileError::InvalidTransfer)?;
    Ok(if node == record.scope_root {
        Slot::NONE_INDEX
    } else {
        u32::from(meta.slot_index())
    })
}

/// Copies the currently effective declarations, including a prior atomic transfer overlay.
fn current_mounts(kernel: &Kernel, scope: ScopeId) -> Vec<MountDescriptor> {
    kernel.committed_mounts(scope).unwrap_or_default()
}

/// Rejects a destination in the moving scope's mounted descendants.
fn reject_ancestor_cycle(
    kernel: &Kernel,
    moving_scope: ScopeId,
    mut parent_scope: ScopeId,
) -> Result<(), ReconcileError> {
    for _ in 0..=crate::payload::MAX_TREE_DEPTH {
        if parent_scope == moving_scope {
            return Err(ReconcileError::AncestorCycle);
        }
        let record = kernel
            .scopes
            .get(parent_scope)
            .ok_or(ReconcileError::StaleScope)?;
        if !record.parent_mount.is_defined() {
            return Ok(());
        }
        let parent = kernel
            .nodes
            .get(record.parent_mount)
            .ok_or(ReconcileError::InvalidSlotTopology)?;
        parent_scope = parent.scope();
    }
    Err(ReconcileError::AncestorCycle)
}

/// Preserves the historical parent/key operation for callers without committed mount descriptors.
pub(super) fn transfer_scope(
    kernel: &mut Kernel,
    scope: ScopeId,
    new_parent: NodeId,
    local_key: LocalNodeKey,
) -> Result<(), ReconcileError> {
    let scope_record = kernel.scopes.get(scope).ok_or(ReconcileError::StaleScope)?;
    let parent_meta = kernel
        .nodes
        .get(new_parent)
        .ok_or(ReconcileError::InvalidSlotTopology)?;
    if !local_key.is_defined() {
        return Err(ReconcileError::InvalidSlotTopology);
    }
    reject_ancestor_cycle(kernel, scope, parent_meta.scope())?;
    let scope_root = scope_record.scope_root;
    let existing_parent = scope_record.parent_mount;
    for (node, meta) in kernel.nodes.iter() {
        if node == scope_root {
            continue;
        }
        if meta.parent() == new_parent && meta.local_key() == local_key {
            return Err(ReconcileError::DuplicateMount);
        }
        if meta.mounted_scope() == Some(scope) && node != existing_parent {
            return Err(ReconcileError::DuplicateMount);
        }
    }
    let next_revision = kernel
        .mount_revision
        .checked_add(1)
        .ok_or(ReconcileError::MountRevisionExhausted)?;
    let root_meta = kernel
        .nodes
        .get(scope_root)
        .cloned()
        .ok_or(ReconcileError::StaleScope)?;
    let moved_meta = NodeMeta {
        scope,
        parent: new_parent,
        local_key,
        slot_index: root_meta.slot_index(),
        kind: root_meta.kind(),
        mounted_scope: root_meta.mounted_scope(),
    };
    if !kernel.nodes.update(scope_root, moved_meta) {
        return Err(ReconcileError::StaleScope);
    }
    let record = kernel
        .scopes
        .get_mut(scope)
        .ok_or(ReconcileError::StaleScope)?;
    record.parent_mount = new_parent;
    kernel.mount_revision = next_revision;
    Ok(())
}

#[cfg(test)]
mod tests;
