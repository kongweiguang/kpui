// @author kongweiguang

//! Candidate slot graph, depth, duplicate-key, and mount validation.

use super::super::super::ReconcileError;
use crate::payload::{EmitError, ScopePayloadBank};
use crate::slot::{Slot, SlotKind};
use kpui_types::{LocalNodeKey, SourceSite};
use std::collections::{HashMap, HashSet};

/// Parent and child indexes derived from flat linked slot records.
#[derive(Debug)]
pub(in crate::reconcile::transaction) struct CandidateLayout {
    pub(super) roots: Vec<usize>,
    pub(super) children: Vec<Vec<usize>>,
    pub(super) parent_slots: Vec<Option<usize>>,
}

/// Validates slot links, maximum depth, primitive kinds, and sibling uniqueness.
pub(in crate::reconcile::transaction) fn validate_layout(
    slots: &[Slot],
    sites: &[SourceSite],
) -> Result<CandidateLayout, ReconcileError> {
    if slots.len() > crate::slot::MAX_SLOTS_PER_SCOPE {
        return Err(EmitError::SlotCapacityExceeded {
            limit: crate::slot::MAX_SLOTS_PER_SCOPE,
            site: SourceSite::synthetic("reconcile", 0, 0),
        }
        .into());
    }
    let mut layout = CandidateLayout {
        roots: Vec::new(),
        children: vec![Vec::new(); slots.len()],
        parent_slots: vec![None; slots.len()],
    };
    if slots.is_empty() {
        return Ok(layout);
    }
    layout.roots = read_chain(slots, 0)?;
    check_sibling_keys(slots, sites, Slot::NONE_INDEX, &layout.roots)?;
    let mut visited = vec![false; slots.len()];
    let mut pending = Vec::with_capacity(crate::payload::MAX_TREE_DEPTH * 4);
    for root in layout.roots.iter().rev().copied() {
        pending.push((root, None, 1usize));
    }
    while let Some((index, parent, depth)) = pending.pop() {
        if visited[index] {
            return Err(ReconcileError::InvalidSlotTopology);
        }
        visited[index] = true;
        layout.parent_slots[index] = parent;
        validate_slot(slots[index], sites, index, depth)?;
        let first_child = slots[index].first_child;
        if first_child == Slot::NONE_INDEX {
            continue;
        }
        let children = read_chain(slots, first_child as usize)?;
        check_sibling_keys(slots, sites, index as u32, &children)?;
        layout.children[index] = children;
        for child in layout.children[index].iter().rev().copied() {
            pending.push((child, Some(index), depth + 1));
        }
    }
    if visited.iter().any(|was_seen| !was_seen) {
        return Err(ReconcileError::InvalidSlotTopology);
    }
    Ok(layout)
}

/// Rejects duplicate child-scope attachments in one candidate.
pub(in crate::reconcile::transaction) fn validate_mount_uniqueness(
    payloads: &ScopePayloadBank,
) -> Result<(), ReconcileError> {
    let mut scopes = HashSet::with_capacity(payloads.mounts().len());
    for mount in payloads.mounts() {
        if mount.child_scope().is_defined() && !scopes.insert(mount.child_scope()) {
            return Err(ReconcileError::DuplicateMount);
        }
    }
    Ok(())
}

/// Converts a slot's ABI flags into its namespaced local key.
pub(super) fn local_key(slot: Slot) -> LocalNodeKey {
    LocalNodeKey {
        key: slot.key,
        is_row_keyed: slot.flags & crate::slot::SlotFlags::ROW_KEYED != 0,
    }
}

/// Validates the key, kind, and depth of one reachable slot.
fn validate_slot(
    slot: Slot,
    sites: &[SourceSite],
    index: usize,
    depth: usize,
) -> Result<(), ReconcileError> {
    if depth > crate::payload::MAX_TREE_DEPTH {
        return Err(EmitError::MaxDepthExceeded {
            limit: crate::payload::MAX_TREE_DEPTH,
            site: site_at(sites, index),
        }
        .into());
    }
    if SlotKind::from_raw(slot.kind).is_none() || !slot.key.is_defined() {
        return Err(ReconcileError::InvalidSlotTopology);
    }
    Ok(())
}

/// Reads one sibling chain and rejects out-of-range links and cycles.
fn read_chain(slots: &[Slot], start: usize) -> Result<Vec<usize>, ReconcileError> {
    if start >= slots.len() {
        return Err(ReconcileError::InvalidSlotTopology);
    }
    let mut chain = Vec::new();
    let mut seen = HashSet::new();
    let mut index = start;
    loop {
        if index >= slots.len() || !seen.insert(index) {
            return Err(ReconcileError::InvalidSlotTopology);
        }
        chain.push(index);
        let next = slots[index].next_sibling;
        if next == Slot::NONE_INDEX {
            return Ok(chain);
        }
        index = next as usize;
    }
}

/// Rejects duplicate namespaced keys and reports both source locations.
fn check_sibling_keys(
    slots: &[Slot],
    sites: &[SourceSite],
    parent_slot: u32,
    children: &[usize],
) -> Result<(), ReconcileError> {
    let mut first_sites = HashMap::with_capacity(children.len());
    for index in children.iter().copied() {
        let slot = *slots
            .get(index)
            .ok_or(ReconcileError::InvalidSlotTopology)?;
        let key = local_key(slot);
        if let Some(first_site) = first_sites.get(&key).copied() {
            return Err(EmitError::DuplicateSiblingKey {
                parent_slot,
                key: slot.key,
                local_key: key,
                first_site,
                duplicate_site: site_at(sites, index),
            }
            .into());
        }
        first_sites.insert(key, site_at(sites, index));
    }
    Ok(())
}

/// Returns an aligned source site or a stable synthetic location for internal candidates.
fn site_at(sites: &[SourceSite], index: usize) -> SourceSite {
    sites
        .get(index)
        .copied()
        .unwrap_or_else(|| SourceSite::synthetic("reconcile", 0, 0))
}
