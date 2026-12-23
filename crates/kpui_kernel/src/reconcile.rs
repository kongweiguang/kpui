// @author kongweiguang

//! Transactional scope reconciliation over persistent node identities and pooled slot chunks.

mod mounts;
mod node_view;
pub(crate) mod sibling_map;
mod transaction;
mod transfer;
pub use transfer::TransferRequest;

use crate::driver::ComponentProps;
use crate::node_arena::{ArenaExhausted, NodeArena, ScopeArena, ScopeRecord};
use crate::page_pool::SlotPagePool;
use crate::payload::{EmitError, MountDescriptor};
use crate::slot::{PropBinding, RegistryId, Slot};
pub use crate::writer::{SlotWriter, StagedChunk};
use kpui_types::{LocalNodeKey, NodeId, ScopeId};
use std::collections::HashMap;

/// Failure while validating or atomically publishing a candidate chunk.
#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReconcileError {
    /// Candidate emission failed structural or capacity validation.
    Emit(EmitError),
    /// The scope handle is stale or was not created by this kernel.
    StaleScope,
    /// The candidate route provenance does not match the scope owner.
    ForeignRegistryRoute {
        expected: Option<RegistryId>,
        actual: Option<RegistryId>,
    },
    /// The node identity arena cannot allocate another physical slot.
    NodeArenaExhausted,
    /// A slot kind or tree link is invalid.
    InvalidSlotTopology,
    /// A lifecycle hook rejected the candidate.
    HookRejected,
    /// A scope already has a different mount point with the requested local key.
    DuplicateMount,
    /// A transfer would create a scope attachment cycle.
    AncestorCycle,
    /// The request was based on an older committed mount revision.
    StaleMountRevision { expected: u64, current: u64 },
    /// The mount revision can no longer advance without wrapping.
    MountRevisionExhausted,
    /// A batch supplied more than one candidate for the same scope.
    DuplicateTransactionScope,
    /// The bounded cross-scope transaction journal rejected a candidate before publication.
    JournalBudgetExhausted {
        used_bytes: usize,
        requested_bytes: usize,
        budget_bytes: usize,
    },
    /// The request does not match one unique committed explicit mount.
    InvalidTransfer,
    /// A destination is occupied by a mount outside this atomic transfer batch.
    MountDestinationOccupied,
    /// Component-owned child scopes cannot be transferred as explicit mounts.
    ComponentOwnedMount,
}

impl From<EmitError> for ReconcileError {
    fn from(error: EmitError) -> Self {
        Self::Emit(error)
    }
}

/// Lifecycle boundary for component and mounted-scope side effects.
pub trait ReconcileHooks {
    /// Stages a mount after its node identity has been allocated.
    fn on_mount(
        &mut self,
        scope: ScopeId,
        node: NodeId,
        slot: Slot,
        mount: Option<MountDescriptor>,
    ) -> Result<(), ReconcileError> {
        let _ = (scope, node, slot, mount);
        Ok(())
    }

    /// Stages a typed component mount when the candidate includes erased props.
    fn on_component_mount(
        &mut self,
        scope: ScopeId,
        node: NodeId,
        slot: Slot,
        mount: Option<MountDescriptor>,
        props: Option<&ComponentProps>,
    ) -> Result<(), ReconcileError> {
        let _ = props;
        self.on_mount(scope, node, slot, mount)
    }

    /// Stages property changes for a retained component node.
    fn on_props_changed(
        &mut self,
        scope: ScopeId,
        node: NodeId,
        old_slot: Slot,
        new_slot: Slot,
    ) -> Result<(), ReconcileError> {
        let _ = (scope, node, old_slot, new_slot);
        Ok(())
    }

    /// Stages erased typed props through the component driver lifecycle.
    fn on_component_props_changed(
        &mut self,
        scope: ScopeId,
        node: NodeId,
        old_slot: Slot,
        new_slot: Slot,
        old_props: &ComponentProps,
        new_props: &ComponentProps,
    ) -> Result<(), ReconcileError> {
        let _ = (old_props, new_props);
        self.on_props_changed(scope, node, old_slot, new_slot)
    }

    /// Releases a removed component or child scope after successful publication.
    fn on_unmount(&mut self, scope: ScopeId, node: NodeId, old_slot: Slot) {
        let _ = (scope, node, old_slot);
    }

    /// Reverses pending hook work after a candidate fails.
    fn on_rollback(&mut self, scope: ScopeId, node: NodeId) {
        let _ = (scope, node);
    }

    /// Finalizes staged state and effects after the candidate becomes committed.
    fn on_commit(&mut self, scope: ScopeId) {
        let _ = scope;
    }
}

#[derive(Debug, Default)]
struct NoopHooks;

impl ReconcileHooks for NoopHooks {}

/// Retained kernel state for slot chunks, node identities, mounted scopes, and reusable reconciliation scratch.
#[derive(Debug, Default)]
pub struct Kernel {
    pub(crate) slot_pool: SlotPagePool,
    pub(crate) nodes: NodeArena,
    pub(crate) scopes: ScopeArena,
    mount_revision: u64,
    mount_overrides: HashMap<ScopeId, MountOverride>,
}

#[derive(Clone, Debug, Default)]
struct MountOverride {
    removed: Vec<MountDescriptor>,
    added: Vec<MountDescriptor>,
}

impl Kernel {
    /// Creates an empty reconciliation kernel.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Creates an unbound mounted scope with a persistent root node.
    pub fn create_scope(&mut self) -> Result<ScopeId, ReconcileError> {
        self.create_scope_for_registry(None)
    }

    /// Creates a scope whose committed routes must belong to `registry_id`.
    pub fn create_scope_for_registry(
        &mut self,
        registry_id: Option<RegistryId>,
    ) -> Result<ScopeId, ReconcileError> {
        let scope = self
            .scopes
            .allocate(ScopeRecord::empty(registry_id))
            .map_err(map_arena_error)?;
        let root = match self.nodes.allocate(scope.index(), u16::MAX, u16::MAX) {
            Ok(root) => root,
            Err(_) => {
                let _ = self.scopes.free(scope);
                return Err(ReconcileError::NodeArenaExhausted);
            }
        };
        if let Some(record) = self.scopes.get_mut(scope) {
            record.scope_root = root;
            record.live_locator_count = 1;
        }
        Ok(scope)
    }

    /// Reconciles a complete candidate using no-op lifecycle hooks.
    pub fn reconcile(
        &mut self,
        scope: ScopeId,
        mut candidate: StagedChunk,
    ) -> Result<crate::diff::CommitDelta, ReconcileError> {
        self.reconcile_reusing_with_hooks(scope, &mut candidate, &mut NoopHooks)
    }

    /// Reconciles a reusable candidate using no-op lifecycle hooks.
    pub fn reconcile_reusing(
        &mut self,
        scope: ScopeId,
        candidate: &mut StagedChunk,
    ) -> Result<crate::diff::CommitDelta, ReconcileError> {
        self.reconcile_reusing_with_hooks(scope, candidate, &mut NoopHooks)
    }

    /// Reconciles and publishes a candidate after all lifecycle hooks accept it.
    pub fn reconcile_with_hooks(
        &mut self,
        scope: ScopeId,
        mut candidate: StagedChunk,
        hooks: &mut impl ReconcileHooks,
    ) -> Result<crate::diff::CommitDelta, ReconcileError> {
        self.reconcile_reusing_with_hooks(scope, &mut candidate, hooks)
    }

    /// Reconciles a reusable candidate after all lifecycle hooks accept it.
    pub fn reconcile_reusing_with_hooks(
        &mut self,
        scope: ScopeId,
        candidate: &mut StagedChunk,
        hooks: &mut impl ReconcileHooks,
    ) -> Result<crate::diff::CommitDelta, ReconcileError> {
        let mut journal = crate::transaction_journal::TransactionJournal::new();
        transaction::commit_candidate_reusing(self, scope, candidate, hooks, &mut journal)
    }

    /// Reconciles multiple scope candidates under one bounded logical publication journal.
    pub fn reconcile_batch_reusing_with_journal(
        &mut self,
        candidates: &mut [(ScopeId, StagedChunk)],
        journal: &mut crate::transaction_journal::TransactionJournal,
    ) -> Result<Vec<crate::diff::CommitDelta>, ReconcileError> {
        transaction::commit_candidates_reusing(self, candidates, &mut NoopHooks, journal)
    }

    /// Reconciles multiple scope candidates with component lifecycle hooks in one journal.
    pub fn reconcile_batch_reusing_with_hooks(
        &mut self,
        candidates: &mut [(ScopeId, StagedChunk)],
        hooks: &mut impl ReconcileHooks,
        journal: &mut crate::transaction_journal::TransactionJournal,
    ) -> Result<Vec<crate::diff::CommitDelta>, ReconcileError> {
        transaction::commit_candidates_reusing(self, candidates, hooks, journal)
    }

    /// Atomically transfers a mounted scope to a new parent node while preserving its identity.
    pub fn transfer_scope(
        &mut self,
        scope: ScopeId,
        new_parent: NodeId,
        local_key: LocalNodeKey,
    ) -> Result<(), ReconcileError> {
        transfer::transfer_scope(self, scope, new_parent, local_key)
    }

    /// Atomically transfers one explicit mounted scope at the current mount revision.
    pub fn transfer_mounted_scope(
        &mut self,
        request: TransferRequest,
    ) -> Result<(), ReconcileError> {
        transfer::transfer_mounted_scopes(self, &[request])
    }

    /// Atomically applies a group of transfers, including two-panel swaps.
    pub fn transfer_mounted_scopes(
        &mut self,
        requests: &[TransferRequest],
    ) -> Result<(), ReconcileError> {
        transfer::transfer_mounted_scopes(self, requests)
    }

    /// Unmounts a scope and reclaims its committed slot block and all persistent nodes.
    pub fn unmount_scope(&mut self, scope: ScopeId) -> Result<(), ReconcileError> {
        self.unmount_scope_with_hooks(scope, &mut NoopHooks)
    }

    /// Unmounts a scope while reporting removed nodes to lifecycle hooks.
    pub fn unmount_scope_with_hooks(
        &mut self,
        scope: ScopeId,
        hooks: &mut impl ReconcileHooks,
    ) -> Result<(), ReconcileError> {
        let record = self.scopes.get(scope).ok_or(ReconcileError::StaleScope)?;
        let expected_locators = record.node_map.as_slice().len().saturating_add(1);
        if record.live_locator_count != expected_locators {
            return Err(ReconcileError::InvalidSlotTopology);
        }
        let root = record.scope_root;
        let active = record.active;
        let ids = record.node_map.as_slice();
        let slots = self
            .slot_pool
            .get(active)
            .ok_or(ReconcileError::InvalidSlotTopology)?;
        if ids.len() != slots.len()
            || ids.iter().any(|node| self.nodes.get(*node).is_none())
            || self.nodes.get(root).is_none()
        {
            return Err(ReconcileError::InvalidSlotTopology);
        }
        for (index, node) in ids.iter().copied().enumerate() {
            if let Some(slot) = slots.get(index) {
                hooks.on_unmount(scope, node, *slot);
            }
            let _ = self.nodes.free(node);
        }
        let _ = self.nodes.free(root);
        if let Some(record) = self.scopes.get_mut(scope) {
            record.live_locator_count = 0;
        }
        let record = self.scopes.free(scope).ok_or(ReconcileError::StaleScope)?;
        let _ = self.slot_pool.free(record.active);
        Ok(())
    }

    /// Returns the current committed scope record for a live handle.
    #[must_use]
    pub fn scope(&self, id: ScopeId) -> Option<&ScopeRecord> {
        self.scopes.get(id)
    }

    /// Returns the actual committed slot slice for a live scope.
    #[must_use]
    pub fn committed_scope_slots(&self, scope: ScopeId) -> Option<&[Slot]> {
        let record = self.scopes.get(scope)?;
        self.slot_pool.get(record.committed.handle)
    }

    /// Returns the live node identity for one committed slot in declaration order.
    #[must_use]
    pub fn committed_scope_node_id(&self, scope: ScopeId, slot_index: usize) -> Option<NodeId> {
        let record = self.scopes.get(scope)?;
        let node = *record.node_map.as_slice().get(slot_index)?;
        self.nodes.get(node).map(|_| node)
    }

    /// Returns property bindings committed with one scope's slot chunk.
    #[must_use]
    pub fn committed_scope_prop_bindings(&self, scope: ScopeId) -> Option<&[PropBinding]> {
        self.scopes
            .get(scope)
            .map(|record| record.committed.payloads.props())
    }

    /// Returns dynamic payload bytes addressed by a committed text slot.
    #[must_use]
    pub fn committed_payload_slice(&self, scope: ScopeId, slot: &Slot) -> Option<&[u8]> {
        if slot.kind != crate::slot::SlotKind::Text as u16 {
            return None;
        }
        self.scopes
            .get(scope)?
            .committed
            .payloads
            .payload_bytes(slot.payload)
    }

    /// Returns committed UTF-8 text for a text slot, including static descriptors.
    #[must_use]
    pub fn committed_text(&self, scope: ScopeId, slot: &Slot) -> Option<&str> {
        if slot.kind != crate::slot::SlotKind::Text as u16 {
            return None;
        }
        self.scopes
            .get(scope)?
            .committed
            .payloads
            .get_text(slot.payload)
    }

    /// Returns the committed chunk generation as a scope revision.
    #[must_use]
    pub fn committed_scope_revision(&self, scope: ScopeId) -> Option<kpui_types::Revision> {
        self.scopes
            .get(scope)
            .map(|record| kpui_types::Revision(u64::from(record.committed.generation)))
    }

    /// Returns route and registry identities for a committed slot's action bindings.
    ///
    /// The slot must come from this scope's committed slot slice. A valid unbound slot returns an empty iterator.
    #[must_use]
    pub fn committed_binding_routes(
        &self,
        scope: ScopeId,
        slot: &Slot,
    ) -> Option<impl Iterator<Item = (kpui_types::RouteId, RegistryId)> + '_> {
        let record = self.scopes.get(scope)?;
        let actions = record.committed.payloads.actions();
        let bindings = if slot.binding == Slot::NONE_INDEX {
            actions.get(0..0)?
        } else {
            let start = (slot.binding & 0xffff) as usize;
            let count = (slot.binding >> 16) as usize;
            let end = start.checked_add(count)?;
            actions.get(start..end)?
        };
        let registry_id = record.committed.registry_id;
        if !bindings.is_empty() && registry_id.is_none() {
            return None;
        }
        Some(
            bindings
                .iter()
                .filter_map(move |binding| registry_id.map(|owner| (binding.route, owner))),
        )
    }

    /// Returns one committed action descriptor without exposing its private ABI record.
    pub fn committed_action_binding(
        &self,
        scope: ScopeId,
        slot_index: usize,
        binding_index: usize,
    ) -> Option<(Option<RegistryId>, kpui_types::RouteId, u64)> {
        let record = self.scopes.get(scope)?;
        let slot = self.committed_scope_slots(scope)?.get(slot_index)?;
        if slot.binding == Slot::NONE_INDEX {
            return None;
        }
        let start = (slot.binding & 0xffff) as usize;
        let count = (slot.binding >> 16) as usize;
        if binding_index >= count {
            return None;
        }
        let end = start.checked_add(count)?;
        let bindings = record.committed.payloads.actions().get(start..end)?;
        let action = bindings.get(binding_index)?;
        Some((record.registry_id, action.route, action.payload))
    }

    /// Iterates every live scope handle without allocating.
    pub fn committed_scopes(&self) -> impl Iterator<Item = ScopeId> + '_ {
        self.scopes.iter()
    }

    /// Checks whether a node handle resolves to a live arena entry.
    #[must_use]
    pub fn is_node_alive(&self, id: NodeId) -> bool {
        self.nodes.get(id).is_some() && self.node(id).is_some()
    }

    /// Checks whether a scope handle resolves to a live arena entry.
    #[must_use]
    pub fn is_scope_alive(&self, id: ScopeId) -> bool {
        self.scopes.get(id).is_some()
    }

    /// Returns the number of retained regular pages.
    #[must_use]
    pub fn regular_page_count(&self) -> usize {
        self.slot_pool.regular_page_count()
    }

    /// Returns the number of retained oversize blocks.
    #[must_use]
    pub fn oversize_block_count(&self) -> usize {
        self.slot_pool.oversize_block_count()
    }

    /// Returns the number of currently live physical slot blocks.
    #[must_use]
    pub fn live_slot_block_count(&self) -> usize {
        self.slot_pool.live_blocks()
    }

    /// Returns the number of currently live slot records.
    #[must_use]
    pub fn live_slot_count(&self) -> usize {
        self.slot_pool.live_slots()
    }

    /// Returns the number of live node arena entries.
    #[must_use]
    pub const fn live_node_count(&self) -> usize {
        self.nodes.live_count()
    }

    /// Returns the scope arena live-entry count.
    #[must_use]
    pub const fn live_scope_count(&self) -> usize {
        self.scopes.live_count()
    }
}

fn map_arena_error(_: ArenaExhausted) -> ReconcileError {
    ReconcileError::NodeArenaExhausted
}

#[cfg(test)]
mod tests;
