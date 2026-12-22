// @author kongweiguang

//! Candidate ownership validation, lifecycle hook rollback, and atomic chunk publication.

mod plan;

use super::{Kernel, ReconcileError, ReconcileHooks};
use crate::diff::{ChunkDiff, CommitDelta};
use crate::driver::ComponentProps;
use crate::node_arena::NodeMap;
use crate::payload::{CommittedChunk, EmitError, ScopePayloadBank};
use crate::slot::{ChunkHandle, RegistryId, Slot};
use crate::writer::StagedChunk;
use kpui_types::{NodeId, ScopeId, SourceSite};
use plan::{CandidateLayout, NodePlan, PlanInput};

/// Reconciles a reusable candidate, bypassing node planning when only payloads change.
pub(super) fn commit_candidate_reusing(
    kernel: &mut Kernel,
    scope: ScopeId,
    candidate: &mut StagedChunk,
    hooks: &mut impl ReconcileHooks,
) -> Result<CommitDelta, ReconcileError> {
    let (active_handle, diff) = {
        let record = kernel.scopes.get(scope).ok_or(ReconcileError::StaleScope)?;
        validate_registry(candidate, record.registry_id)?;
        let active_handle = record.active;
        let old_slots = kernel
            .slot_pool
            .get(active_handle)
            .ok_or(ReconcileError::InvalidSlotTopology)?;
        let diff = ChunkDiff::between_components(
            old_slots,
            &record.committed.payloads,
            &record.committed.component_props,
            candidate.slots(),
            candidate.payloads(),
            candidate.component_props(),
        );
        (active_handle, diff)
    };
    if diff.is_identical() {
        candidate.clear_keep_capacity();
        return Ok(CommitDelta::empty(diff));
    }
    if !diff.slots_changed() && !diff.mounts_changed() && !diff.component_props_changed() {
        let new_handle = kernel
            .slot_pool
            .allocate(candidate.slots())
            .map_err(candidate_error)?;
        let old_handle = {
            let Some(record) = kernel.scopes.get_mut(scope) else {
                let _ = kernel.slot_pool.free(new_handle);
                return Err(ReconcileError::StaleScope);
            };
            core::mem::swap(&mut record.committed.payloads, candidate.payloads_mut());
            let old_handle = core::mem::replace(&mut record.committed.handle, new_handle);
            record.committed.generation = record.committed.generation.saturating_add(1);
            record.active = new_handle;
            old_handle
        };
        debug_assert_eq!(active_handle, old_handle);
        let _ = kernel.slot_pool.free(old_handle);
        candidate.clear_keep_capacity();
        return Ok(CommitDelta::empty(diff));
    }

    let state = CandidateState::prepare(kernel, scope, candidate)?;
    let handle = match kernel.slot_pool.allocate(&state.slots) {
        Ok(handle) => handle,
        Err(error) => {
            restore_candidate(candidate, state);
            return Err(candidate_error(error));
        }
    };
    let mut plan = match plan::build_node_plan(kernel, state.plan_input()) {
        Ok(plan) => plan,
        Err(failure) => {
            rollback_allocations(kernel, handle, &failure.created);
            restore_candidate(candidate, state);
            return Err(failure.error);
        }
    };
    if let Err(error) = run_hooks(hooks, scope, &state.slots, &mut plan) {
        rollback_hooks(hooks, scope, &plan.hook_touched);
        rollback_allocations(kernel, handle, &plan.inserted);
        restore_candidate(candidate, state);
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
    old_ids: Vec<NodeId>,
    old_payloads: ScopePayloadBank,
    old_component_props: Vec<ComponentProps>,
    old_slots: Vec<Slot>,
    slots: Vec<Slot>,
    sites: Vec<SourceSite>,
    payloads: ScopePayloadBank,
    component_props: Vec<ComponentProps>,
    layout: CandidateLayout,
    diff: ChunkDiff,
}

impl CandidateState {
    /// Validates the candidate before taking its buffers for structural planning.
    fn prepare(
        kernel: &Kernel,
        scope: ScopeId,
        candidate: &mut StagedChunk,
    ) -> Result<Self, ReconcileError> {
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
        Ok(Self {
            scope,
            scope_root,
            registry_id,
            candidate_registry_id,
            old_generation,
            old_ids,
            old_payloads,
            old_component_props,
            old_slots,
            slots,
            sites,
            payloads,
            component_props,
            layout,
            diff,
        })
    }

    /// Builds the borrowed input bundle consumed by node identity planning.
    fn plan_input(&self) -> PlanInput<'_> {
        PlanInput {
            scope: self.scope,
            scope_root: self.scope_root,
            slots: &self.slots,
            old_slots: &self.old_slots,
            old_ids: &self.old_ids,
            old_payloads: &self.old_payloads,
            old_component_props: &self.old_component_props,
            component_props: &self.component_props,
            layout: &self.layout,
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
fn restore_candidate(candidate: &mut StagedChunk, mut state: CandidateState) {
    candidate.replace_parts(
        core::mem::take(&mut state.slots),
        core::mem::take(&mut state.sites),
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

/// Applies validated node metadata, swaps the committed chunk, and reclaims old storage.
fn publish_candidate(
    kernel: &mut Kernel,
    mut state: CandidateState,
    handle: ChunkHandle,
    plan: NodePlan,
    hooks: &mut impl ReconcileHooks,
    candidate: &mut StagedChunk,
) -> Result<CommitDelta, ReconcileError> {
    if plan
        .nodes
        .iter()
        .any(|node| kernel.nodes.get(*node).is_none())
    {
        rollback_hooks(hooks, state.scope, &plan.hook_touched);
        rollback_allocations(kernel, handle, &plan.inserted);
        restore_candidate(candidate, state);
        return Err(ReconcileError::StaleScope);
    }
    let Some(record) = kernel.scopes.get_mut(state.scope) else {
        rollback_hooks(hooks, state.scope, &plan.hook_touched);
        rollback_allocations(kernel, handle, &plan.inserted);
        restore_candidate(candidate, state);
        return Err(ReconcileError::StaleScope);
    };
    for (node, meta) in plan.nodes.iter().zip(plan.metas) {
        let _ = kernel.nodes.update(*node, meta);
    }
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
    record.node_map = NodeMap::new(plan.nodes);
    for node in plan.removed.iter().rev().copied() {
        if let Some(slot) = state
            .old_ids
            .iter()
            .position(|old_node| *old_node == node)
            .and_then(|index| state.old_slots.get(index))
        {
            hooks.on_unmount(state.scope, node, *slot);
        }
        let _ = kernel.nodes.free(node);
    }
    let old_handle = old.handle;
    let old_payloads = old.payloads;
    let old_component_props = old.component_props;
    let _ = kernel.slot_pool.free(old_handle);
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

fn candidate_error(error: EmitError) -> ReconcileError {
    ReconcileError::Emit(error)
}
