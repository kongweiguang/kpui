// @author kongweiguang

//! Candidate ownership validation, lifecycle hook rollback, and atomic chunk publication.

mod batch;
mod plan;

pub(super) use batch::commit_candidates_reusing;

use super::{Kernel, ReconcileError, ReconcileHooks};
use crate::diff::{ChunkDiff, CommitDelta};
use crate::driver::ComponentProps;
use crate::node_arena::NodeMap;
use crate::payload::{CommittedChunk, EmitError, ScopePayloadBank};
use crate::slot::{ChunkHandle, RegistryId, Slot};
use crate::transaction_journal::TransactionJournal;
use crate::writer::StagedChunk;
use core::mem::size_of;
use kpui_types::{NodeId, ScopeId, SourceSite};
use plan::{CandidateLayout, NodePlan, PlanInput};

/// Reconciles a reusable candidate under a bounded transaction journal.
pub(super) fn commit_candidate_reusing(
    kernel: &mut Kernel,
    scope: ScopeId,
    candidate: &mut StagedChunk,
    hooks: &mut impl ReconcileHooks,
    journal: &mut TransactionJournal,
) -> Result<CommitDelta, ReconcileError> {
    let (diff, committed_generation, rollback_bytes) = {
        let record = kernel.scopes.get(scope).ok_or(ReconcileError::StaleScope)?;
        validate_registry(candidate, record.registry_id)?;
        let old_slots = kernel
            .slot_pool
            .get(record.active)
            .ok_or(ReconcileError::InvalidSlotTopology)?;
        let diff = ChunkDiff::between_components(
            old_slots,
            &record.committed.payloads,
            &record.committed.component_props,
            candidate.slots(),
            candidate.payloads(),
            candidate.component_props(),
        );
        let old_bytes = old_slots
            .len()
            .saturating_mul(size_of::<Slot>())
            .saturating_add(record.committed.payloads.byte_len());
        (diff, record.committed.generation, old_bytes)
    };
    if diff.is_identical() {
        journal
            .record_reused_scope(scope, committed_generation)
            .map_err(map_journal_error)?;
        candidate.clear_keep_capacity();
        return Ok(CommitDelta::empty(diff));
    }
    let candidate_bytes = candidate
        .slots()
        .len()
        .saturating_mul(size_of::<Slot>())
        .saturating_add(candidate.payloads().byte_len())
        .saturating_add(rollback_bytes);
    journal
        .record_candidate_scope(scope, committed_generation, candidate_bytes)
        .map_err(map_journal_error)?;
    if !diff.slots_changed() && !diff.mounts_changed() && !diff.component_props_changed() {
        let record = kernel
            .scopes
            .get_mut(scope)
            .ok_or(ReconcileError::StaleScope)?;
        candidate.swap_payloads(&mut record.committed.payloads);
        record.committed.generation = record.committed.generation.saturating_add(1);
        candidate.clear_keep_capacity();
        return Ok(CommitDelta::empty(diff));
    }
    let (state, layout) = CandidateState::prepare(kernel, scope, candidate)?;
    let handle = match kernel.slot_pool.allocate(&state.slots) {
        Ok(handle) => handle,
        Err(error) => {
            restore_candidate(kernel, candidate, None, state);
            return Err(candidate_error(error));
        }
    };
    let mut plan = match plan::build_node_plan(kernel, state.plan_input(&layout)) {
        Ok(plan) => plan,
        Err(failure) => {
            restore_candidate(kernel, candidate, Some(handle), state);
            rollback_allocations(kernel, handle, &failure.created);
            return Err(failure.error);
        }
    };
    drop(layout);
    if state.diff.payload_changed() && !state.diff.slots_changed() {
        plan.updated.extend(plan.nodes.iter().copied());
    }
    if let Err(error) = run_hooks(hooks, scope, &state.slots, &mut plan) {
        rollback_hooks(hooks, scope, &plan.hook_touched);
        restore_candidate(kernel, candidate, Some(handle), state);
        rollback_allocations(kernel, handle, &plan.inserted);
        return Err(error);
    }
    publish_candidate(kernel, state, handle, plan, hooks, candidate)
}

struct CandidateState {
    scope: ScopeId,
    scope_root: NodeId,
    registry_id: Option<RegistryId>,
    candidate_registry_id: Option<RegistryId>,
    old_generation: u32,
    slot_count: usize,
    old_ids: Vec<NodeId>,
    old_payloads: ScopePayloadBank,
    old_component_props: Vec<ComponentProps>,
    old_slots: Vec<Slot>,
    slots: Vec<Slot>,
    sites: Vec<SourceSite>,
    payloads: ScopePayloadBank,
    component_props: Vec<ComponentProps>,
    diff: ChunkDiff,
}

impl CandidateState {
    /// Validates the candidate before taking its buffers for structural planning.
    fn prepare(
        kernel: &Kernel,
        scope: ScopeId,
        candidate: &mut StagedChunk,
    ) -> Result<(Self, CandidateLayout), ReconcileError> {
        let record = kernel.scopes.get(scope).ok_or(ReconcileError::StaleScope)?;
        validate_registry(candidate, record.registry_id)?;
        let layout = plan::validate_layout(candidate.slots(), candidate.sites())?;
        plan::validate_mount_uniqueness(candidate.payloads())?;
        let old_slots = kernel
            .slot_pool
            .get(record.active)
            .ok_or(ReconcileError::InvalidSlotTopology)?;
        let diff = ChunkDiff::between_components(
            old_slots,
            &record.committed.payloads,
            &record.committed.component_props,
            candidate.slots(),
            candidate.payloads(),
            candidate.component_props(),
        );
        let scope_root = record.scope_root;
        let registry_id = record.registry_id;
        let old_generation = record.committed.generation;
        let old_ids = record.node_map.as_slice().to_vec();
        let old_payloads = record.committed.payloads.clone();
        let old_component_props = record.committed.component_props.clone();
        let old_slots = old_slots.to_vec();
        let (slots, sites, payloads, component_props, candidate_registry_id) =
            candidate.take_parts();
        let slot_count = slots.len();
        Ok((
            Self {
                scope,
                scope_root,
                registry_id,
                candidate_registry_id,
                old_generation,
                slot_count,
                old_ids,
                old_payloads,
                old_component_props,
                old_slots,
                slots,
                sites,
                payloads,
                component_props,
                diff,
            },
            layout,
        ))
    }

    /// Releases buffers used only during node planning after lifecycle hooks accept the candidate.
    pub(super) fn release_staged_buffers(&mut self) {
        self.slots = Vec::new();
        self.sites = Vec::new();
        self.old_ids = Vec::new();
        self.old_slots = Vec::new();
        self.old_payloads = ScopePayloadBank::default();
        self.old_component_props = Vec::new();
    }

    /// Builds the borrowed input bundle consumed by node identity planning.
    fn plan_input<'a>(&'a self, layout: &'a CandidateLayout) -> PlanInput<'a> {
        PlanInput {
            scope: self.scope,
            scope_root: self.scope_root,
            slots: &self.slots,
            old_slots: &self.old_slots,
            old_ids: &self.old_ids,
            old_payloads: &self.old_payloads,
            old_component_props: &self.old_component_props,
            component_props: &self.component_props,
            layout,
            payloads: &self.payloads,
        }
    }
}

/// Checks registry ownership before comparing or publishing candidate contents.
fn validate_registry(
    candidate: &StagedChunk,
    expected: Option<RegistryId>,
) -> Result<(), ReconcileError> {
    let actual = candidate.registry_id();
    if actual.is_some() && expected != actual {
        return Err(ReconcileError::ForeignRegistryRoute { expected, actual });
    }
    if !candidate.actions().is_empty() && actual != expected {
        return Err(ReconcileError::ForeignRegistryRoute { expected, actual });
    }
    Ok(())
}

/// Returns candidate buffers to their reusable owner after a failed structural commit.
fn restore_candidate(
    kernel: &Kernel,
    candidate: &mut StagedChunk,
    handle: Option<ChunkHandle>,
    mut state: CandidateState,
) {
    let slots = if state.slots.len() == state.slot_count {
        core::mem::take(&mut state.slots)
    } else {
        handle
            .and_then(|handle| kernel.slot_pool.get(handle))
            .map_or_else(Vec::new, <[Slot]>::to_vec)
    };
    candidate.replace_parts(
        slots,
        Vec::new(),
        core::mem::take(&mut state.payloads),
        core::mem::take(&mut state.component_props),
        state.candidate_registry_id,
    );
}

/// Runs retained component hooks before publication and records reverse rollback order.
fn run_hooks(
    hooks: &mut impl ReconcileHooks,
    scope: ScopeId,
    slots: &[Slot],
    plan: &mut NodePlan,
) -> Result<(), ReconcileError> {
    for change in &plan.props_changes {
        plan.hook_touched.push(change.node);
        hooks.on_component_props_changed(
            scope,
            change.node,
            change.old_slot,
            change.new_slot,
            &change.old_props,
            &change.new_props,
        )?;
    }
    for mount in &plan.pending_mounts {
        let slot = slots
            .get(mount.slot_index)
            .copied()
            .ok_or(ReconcileError::InvalidSlotTopology)?;
        let props = mount.props.as_ref();
        plan.hook_touched.push(mount.node);
        hooks.on_component_mount(scope, mount.node, slot, mount.mount, props)?;
    }
    Ok(())
}

/// Applies validated node locators, swaps the committed chunk, and reclaims old storage.
fn publish_candidate(
    kernel: &mut Kernel,
    mut state: CandidateState,
    handle: ChunkHandle,
    plan: NodePlan,
    hooks: &mut impl ReconcileHooks,
    candidate: &mut StagedChunk,
) -> Result<CommitDelta, ReconcileError> {
    let locator_count = match validate_candidate_publication(kernel, &state, &plan) {
        Ok(count) => count,
        Err(error) => {
            return abort_candidate(kernel, state, handle, &plan, hooks, candidate, error);
        }
    };
    let Some(old_handle) = kernel.scopes.get(state.scope).map(|record| record.active) else {
        return abort_candidate(
            kernel,
            state,
            handle,
            &plan,
            hooks,
            candidate,
            ReconcileError::StaleScope,
        );
    };
    publish_node_locators(kernel, state.scope, &plan.nodes, &plan.parent_slots);
    let Some(record) = kernel.scopes.get_mut(state.scope) else {
        return abort_candidate(
            kernel,
            state,
            handle,
            &plan,
            hooks,
            candidate,
            ReconcileError::StaleScope,
        );
    };
    record.live_locator_count = locator_count;
    let next_generation = state.old_generation.saturating_add(1);
    let old = core::mem::replace(
        &mut record.committed,
        CommittedChunk {
            handle,
            payloads: state.payloads,
            component_props: state.component_props,
            registry_id: state.registry_id,
            generation: next_generation,
        },
    );
    record.active = handle;
    let old_node_map = core::mem::replace(&mut record.node_map, NodeMap::new(plan.nodes));
    let old_slots = kernel
        .slot_pool
        .get(old_handle)
        .map_or(&[][..], |slots| slots);
    notify_unmounted_nodes(hooks, state.scope, &old_node_map, old_slots, &plan.removed);
    for node in plan.removed.iter().rev().copied() {
        let _ = kernel.nodes.free(node);
    }
    let old_payloads = old.payloads;
    let old_component_props = old.component_props;
    let _ = kernel.slot_pool.free(old.handle);
    candidate.replace_parts(
        core::mem::take(&mut state.slots),
        core::mem::take(&mut state.sites),
        old_payloads,
        old_component_props,
        state.candidate_registry_id,
    );
    candidate.clear_keep_capacity();
    hooks.on_commit(state.scope);
    Ok(CommitDelta::new(
        plan.inserted,
        plan.removed,
        plan.reordered,
        plan.updated,
        state.diff,
    ))
}

/// Publishes compact locators after node identities and parent indexes pass validation.
fn publish_node_locators(kernel: &mut Kernel, scope: ScopeId, nodes: &[NodeId], parents: &[u16]) {
    for (index, (node, parent_slot)) in nodes.iter().zip(parents.iter().copied()).enumerate() {
        let locator = crate::node_arena::NodeLocator::new(
            node.generation(),
            scope.index(),
            index as u16,
            parent_slot,
        );
        let _ = kernel.nodes.update(*node, locator);
    }
}

/// Calls unmount hooks while the prior node map and committed slot block remain available.
fn notify_unmounted_nodes(
    hooks: &mut impl ReconcileHooks,
    scope: ScopeId,
    old_node_map: &NodeMap,
    old_slots: &[Slot],
    removed: &[NodeId],
) {
    for node in removed.iter().rev().copied() {
        if let Some(slot) = old_node_map
            .as_slice()
            .iter()
            .position(|old_node| *old_node == node)
            .and_then(|index| old_slots.get(index))
        {
            hooks.on_unmount(scope, node, *slot);
        }
    }
}

/// Checks every publication invariant before the scope record or locator table changes.
fn validate_candidate_publication(
    kernel: &Kernel,
    state: &CandidateState,
    plan: &NodePlan,
) -> Result<usize, ReconcileError> {
    let record = kernel
        .scopes
        .get(state.scope)
        .ok_or(ReconcileError::StaleScope)?;
    let locator_count = record
        .live_locator_count
        .checked_add(plan.inserted.len())
        .and_then(|count| count.checked_sub(plan.removed.len()))
        .ok_or(ReconcileError::InvalidSlotTopology)?;
    if kernel.slot_pool.get(record.active).is_none()
        || plan.nodes.len() != state.slot_count
        || plan.parent_slots.len() != plan.nodes.len()
        || plan.parent_slots.contains(&u16::MAX)
        || plan
            .nodes
            .iter()
            .any(|node| kernel.nodes.get(*node).is_none())
    {
        return Err(ReconcileError::InvalidSlotTopology);
    }
    Ok(locator_count)
}

/// Reverses hook work and restores candidate slots before releasing their provisional block.
fn abort_candidate(
    kernel: &mut Kernel,
    state: CandidateState,
    handle: ChunkHandle,
    plan: &NodePlan,
    hooks: &mut impl ReconcileHooks,
    candidate: &mut StagedChunk,
    error: ReconcileError,
) -> Result<CommitDelta, ReconcileError> {
    rollback_hooks(hooks, state.scope, &plan.hook_touched);
    restore_candidate(kernel, candidate, Some(handle), state);
    rollback_allocations(kernel, handle, &plan.inserted);
    Err(error)
}

/// Reverses hook work and releases every provisional arena allocation.
fn rollback_hooks(hooks: &mut impl ReconcileHooks, scope: ScopeId, nodes: &[NodeId]) {
    for node in nodes.iter().rev().copied() {
        hooks.on_rollback(scope, node);
    }
}

/// Reclaims a failed candidate's slot block and newly allocated node identities.
fn rollback_allocations(kernel: &mut Kernel, handle: ChunkHandle, nodes: &[NodeId]) {
    for node in nodes.iter().rev().copied() {
        let _ = kernel.nodes.free(node);
    }
    let _ = kernel.slot_pool.free(handle);
}

fn map_journal_error(error: crate::transaction_journal::JournalBudgetExhausted) -> ReconcileError {
    ReconcileError::JournalBudgetExhausted {
        used_bytes: error.used_bytes,
        requested_bytes: error.requested_bytes,
        budget_bytes: error.budget_bytes,
    }
}

fn candidate_error(error: EmitError) -> ReconcileError {
    ReconcileError::Emit(error)
}
