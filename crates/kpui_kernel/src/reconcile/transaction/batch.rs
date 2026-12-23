// @author kongweiguang

//! Multi-scope journal admission and rollback before any candidate chunk is published.

use super::{
    CandidateState, Kernel, ReconcileError, ReconcileHooks, candidate_error, map_journal_error,
    plan, publish_candidate, restore_candidate, rollback_allocations, rollback_hooks, run_hooks,
    validate_registry,
};
use crate::diff::{ChunkDiff, CommitDelta};
use crate::slot::{ChunkHandle, Slot};
use crate::transaction_journal::TransactionJournal;
use crate::writer::StagedChunk;
use core::mem::size_of;
use kpui_types::ScopeId;
use std::collections::HashSet;

struct PendingCommit {
    candidate_index: usize,
    state: CandidateState,
    handle: ChunkHandle,
    plan: plan::NodePlan,
}

enum CandidateStage {
    Reused(CommitDelta),
    Changed(Box<PendingCommit>),
}

/// Validates and stages every candidate before publishing any scope in the batch.
pub(crate) fn commit_candidates_reusing(
    kernel: &mut Kernel,
    candidates: &mut [(ScopeId, StagedChunk)],
    hooks: &mut impl ReconcileHooks,
    journal: &mut TransactionJournal,
) -> Result<Vec<CommitDelta>, ReconcileError> {
    let mut seen = HashSet::with_capacity(candidates.len());
    if candidates.iter().any(|(scope, _)| !seen.insert(*scope)) {
        return Err(ReconcileError::DuplicateTransactionScope);
    }
    for (scope, candidate) in candidates.iter_mut() {
        let record = kernel
            .scopes
            .get(*scope)
            .ok_or(ReconcileError::StaleScope)?;
        validate_registry(candidate, record.registry_id)?;
        plan::validate_layout(candidate.slots(), candidate.sites())?;
        plan::validate_mount_uniqueness(candidate.payloads())?;
        candidate.discard_sites();
    }
    let mark = journal.mark();
    let mut pending = Vec::with_capacity(candidates.len());
    let mut unchanged = Vec::new();
    let mut results = empty_results(candidates.len());

    for (candidate_index, result_slot) in results.iter_mut().enumerate() {
        match stage_candidate(kernel, candidates, candidate_index, hooks, journal) {
            Ok(CandidateStage::Reused(delta)) => {
                unchanged.push(candidate_index);
                *result_slot = Some(delta);
            }
            Ok(CandidateStage::Changed(item)) => pending.push(*item),
            Err(error) => {
                rollback_pending(kernel, candidates, hooks, &mut pending);
                journal.rollback_to(mark);
                return Err(error);
            }
        }
    }
    if let Some(error) = pending
        .iter()
        .find_map(|item| validate_publication(kernel, &item.state, &item.plan).err())
    {
        rollback_pending(kernel, candidates, hooks, &mut pending);
        journal.rollback_to(mark);
        return Err(error);
    }

    for item in pending.drain(..) {
        let index = item.candidate_index;
        let delta = publish_candidate(
            kernel,
            item.state,
            item.handle,
            item.plan,
            hooks,
            &mut candidates[index].1,
        )?;
        results[index] = Some(delta);
    }
    for candidate_index in unchanged {
        candidates[candidate_index].1.clear_keep_capacity();
    }
    Ok(results.into_iter().flatten().collect())
}

/// Allocates and validates one candidate while retaining ownership for batch rollback.
fn stage_candidate(
    kernel: &mut Kernel,
    candidates: &mut [(ScopeId, StagedChunk)],
    candidate_index: usize,
    hooks: &mut impl ReconcileHooks,
    journal: &mut TransactionJournal,
) -> Result<CandidateStage, ReconcileError> {
    let scope = candidates[candidate_index].0;
    let candidate = &candidates[candidate_index].1;
    let details = candidate_details(kernel, scope, candidate)?;
    if details.diff.is_identical() {
        journal
            .record_reused_scope(scope, details.generation)
            .map_err(map_journal_error)?;
        return Ok(CandidateStage::Reused(CommitDelta::empty(details.diff)));
    }
    let candidate_bytes = details
        .candidate_bytes
        .saturating_add(details.rollback_bytes);
    journal
        .record_candidate_scope(scope, details.generation, candidate_bytes)
        .map_err(map_journal_error)?;
    let (mut state, layout) =
        CandidateState::prepare(kernel, scope, &mut candidates[candidate_index].1)?;
    let handle = match kernel.slot_pool.allocate(&state.slots) {
        Ok(handle) => handle,
        Err(error) => {
            restore_candidate(kernel, &mut candidates[candidate_index].1, None, state);
            return Err(candidate_error(error));
        }
    };
    let mut node_plan = match plan::build_node_plan(kernel, state.plan_input(&layout)) {
        Ok(node_plan) => node_plan,
        Err(failure) => {
            restore_candidate(
                kernel,
                &mut candidates[candidate_index].1,
                Some(handle),
                state,
            );
            rollback_allocations(kernel, handle, &failure.created);
            return Err(failure.error);
        }
    };
    drop(layout);
    if state.diff.payload_changed() && !state.diff.slots_changed() {
        node_plan.updated.extend(node_plan.nodes.iter().copied());
    }
    if let Err(error) = run_hooks(hooks, scope, &state.slots, &mut node_plan) {
        rollback_hooks(hooks, scope, &node_plan.hook_touched);
        restore_candidate(
            kernel,
            &mut candidates[candidate_index].1,
            Some(handle),
            state,
        );
        rollback_allocations(kernel, handle, &node_plan.inserted);
        return Err(error);
    }
    state.release_staged_buffers();
    Ok(CandidateStage::Changed(Box::new(PendingCommit {
        candidate_index,
        state,
        handle,
        plan: node_plan,
    })))
}

/// Creates an output vector with one empty slot per input candidate.
fn empty_results(count: usize) -> Vec<Option<CommitDelta>> {
    core::iter::repeat_with(|| None).take(count).collect()
}

struct CandidateDetails {
    diff: ChunkDiff,
    generation: u32,
    candidate_bytes: usize,
    rollback_bytes: usize,
}

/// Computes exact slot and payload lengths before journal admission or arena mutation.
fn candidate_details(
    kernel: &Kernel,
    scope: ScopeId,
    candidate: &StagedChunk,
) -> Result<CandidateDetails, ReconcileError> {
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
    Ok(CandidateDetails {
        diff,
        generation: record.committed.generation,
        candidate_bytes: candidate
            .slots()
            .len()
            .saturating_mul(size_of::<Slot>())
            .saturating_add(candidate.payloads().byte_len()),
        rollback_bytes: old_slots
            .len()
            .saturating_mul(size_of::<Slot>())
            .saturating_add(record.committed.payloads.byte_len()),
    })
}

/// Rejects stale nodes, invalid parent indices, and locator-count underflow before publication.
fn validate_publication(
    kernel: &Kernel,
    state: &CandidateState,
    node_plan: &plan::NodePlan,
) -> Result<(), ReconcileError> {
    let record = kernel
        .scopes
        .get(state.scope)
        .ok_or(ReconcileError::StaleScope)?;
    record
        .live_locator_count
        .checked_add(node_plan.inserted.len())
        .and_then(|count| count.checked_sub(node_plan.removed.len()))
        .ok_or(ReconcileError::InvalidSlotTopology)?;
    if node_plan.nodes.len() != state.slot_count
        || node_plan.parent_slots.len() != node_plan.nodes.len()
        || node_plan.parent_slots.contains(&u16::MAX)
        || node_plan
            .nodes
            .iter()
            .any(|node| kernel.nodes.get(*node).is_none())
    {
        return Err(ReconcileError::InvalidSlotTopology);
    }
    Ok(())
}

/// Reverses all staged lifecycle hooks, arena reservations, and candidate ownership in reverse order.
fn rollback_pending(
    kernel: &mut Kernel,
    candidates: &mut [(ScopeId, StagedChunk)],
    hooks: &mut impl ReconcileHooks,
    pending: &mut Vec<PendingCommit>,
) {
    while let Some(item) = pending.pop() {
        let scope = item.state.scope;
        rollback_hooks(hooks, scope, &item.plan.hook_touched);
        restore_candidate(
            kernel,
            &mut candidates[item.candidate_index].1,
            Some(item.handle),
            item.state,
        );
        rollback_allocations(kernel, item.handle, &item.plan.inserted);
    }
}
