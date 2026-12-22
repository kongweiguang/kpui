// @author kongweiguang

//! Atomic mounted-scope transfer with sibling uniqueness and ancestor-cycle checks.

use super::{Kernel, ReconcileError};
use kpui_types::{LocalNodeKey, NodeId, ScopeId};

/// Moves a scope root beneath a live node while preserving all scope and node identities.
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
    let root_meta = kernel
        .nodes
        .get(scope_root)
        .cloned()
        .ok_or(ReconcileError::StaleScope)?;
    let moved_meta = crate::node_arena::NodeMeta {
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
    Ok(())
}

/// Walks host-scope links upward and rejects a destination inside the moving subtree.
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
