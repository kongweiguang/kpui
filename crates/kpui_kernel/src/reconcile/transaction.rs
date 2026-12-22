// @author kongweiguang

//! Candidate ownership validation, lifecycle hook rollback, and atomic chunk publication.

mod plan;

use super::{Kernel, ReconcileError, ReconcileHooks};
use crate::diff::{ChunkDiff, CommitDelta};
use crate::node_arena::NodeMap;
use crate::payload::{CommittedChunk, EmitError, ScopePayloadBank};
use crate::slot::{ChunkHandle, RegistryId, Slot};
use crate::writer::StagedChunk;
use kpui_types::{NodeId, ScopeId};
use plan::{CandidateLayout, NodePlan, PlanInput};

/// Validates, allocates, runs hooks, then atomically replaces one scope's committed chunk.
pub(super) fn commit_candidate(
    kernel: &mut Kernel,
    scope: ScopeId,
    candidate: StagedChunk,
    hooks: &mut impl ReconcileHooks,
) -> Result<CommitDelta, ReconcileError> {
    let state = CandidateState::prepare(kernel, scope, candidate)?;
    let handle = kernel
        .slot_pool
        .allocate(&state.slots)
        .map_err(candidate_error)?;
    let mut plan = match plan::build_node_plan(kernel, state.plan_input()) {
        Ok(plan) => plan,
        Err(failure) => {
            rollback_allocations(kernel, handle, &failure.created);
            return Err(failure.error);
        }
    };
    if let Err(error) = run_hooks(hooks, scope, &state.slots, &mut plan) {
        rollback_hooks(hooks, scope, &plan.hook_touched);
        rollback_allocations(kernel, handle, &plan.inserted);
        return Err(error);
    }
    publish_candidate(kernel, state, handle, plan, hooks)
}

struct CandidateState {
    scope: ScopeId,
    scope_root: NodeId,
    registry_id: Option<RegistryId>,
    old_generation: u32,
    old_ids: Vec<NodeId>,
    old_slots: Vec<Slot>,
    slots: Vec<Slot>,
    payloads: ScopePayloadBank,
    layout: CandidateLayout,
    diff: ChunkDiff,
}

impl CandidateState {
    /// Checks provenance, links, depth, duplicate keys, and mount uniqueness before allocation.
    fn prepare(
        kernel: &Kernel,
        scope: ScopeId,
        candidate: StagedChunk,
    ) -> Result<Self, ReconcileError> {
        let (slots, sites, payloads, candidate_registry) = candidate.into_parts();
        let record = kernel.scopes.get(scope).ok_or(ReconcileError::StaleScope)?;
        if candidate_registry.is_some() && record.registry_id != candidate_registry {
            return Err(ReconcileError::ForeignRegistryRoute {
                expected: record.registry_id,
                actual: candidate_registry,
            });
        }
        if !payloads.actions().is_empty() && candidate_registry != record.registry_id {
            return Err(ReconcileError::ForeignRegistryRoute {
                expected: record.registry_id,
                actual: candidate_registry,
            });
        }
        let layout = plan::validate_layout(&slots, &sites)?;
        plan::validate_mount_uniqueness(&payloads)?;
        let old_slots = kernel
            .slot_pool
            .get(record.active)
            .ok_or(ReconcileError::InvalidSlotTopology)?;
        let diff = ChunkDiff::between(old_slots, &record.committed.payloads, &slots, &payloads);
        Ok(Self {
            scope,
            scope_root: record.scope_root,
            registry_id: record.registry_id,
            old_generation: record.committed.generation,
            old_ids: record.node_map.as_slice().to_vec(),
            old_slots: old_slots.to_vec(),
            slots,
            payloads,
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
            layout: &self.layout,
            payloads: &self.payloads,
        }
    }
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
        hooks.on_props_changed(scope, change.node, change.old_slot, change.new_slot)?;
    }
    for mount in &plan.pending_mounts {
        let slot = slots
            .get(mount.slot_index)
            .copied()
            .ok_or(ReconcileError::InvalidSlotTopology)?;
        plan.hook_touched.push(mount.node);
        hooks.on_mount(scope, mount.node, slot, mount.mount)?;
    }
    Ok(())
}

/// Applies validated node metadata, swaps the committed chunk, and reclaims old storage.
fn publish_candidate(
    kernel: &mut Kernel,
    state: CandidateState,
    handle: ChunkHandle,
    plan: NodePlan,
    hooks: &mut impl ReconcileHooks,
) -> Result<CommitDelta, ReconcileError> {
    if plan
        .nodes
        .iter()
        .any(|node| kernel.nodes.get(*node).is_none())
    {
        rollback_hooks(hooks, state.scope, &plan.hook_touched);
        rollback_allocations(kernel, handle, &plan.inserted);
        return Err(ReconcileError::StaleScope);
    }
    let Some(record) = kernel.scopes.get_mut(state.scope) else {
        rollback_hooks(hooks, state.scope, &plan.hook_touched);
        rollback_allocations(kernel, handle, &plan.inserted);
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
    let _ = kernel.slot_pool.free(old.handle);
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
