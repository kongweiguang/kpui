// @author kongweiguang

//! Canonical extraction from actual committed kernel and registry state.

use super::{CanonicalAction, CanonicalScope, LogicalRouteRegistration};
use crate::runtime::paths::canonical_slot_paths;
use kpui_kernel::{Kernel, Registry, Slot, SlotKind, SubscriptionKey};
use kpui_types::{NodeId, ScopeId};
use std::collections::{HashMap, HashSet};

/// Copies committed slots, payload bytes, route identities, and subscription edges by path.
pub(crate) fn capture_world(
    kernel: &Kernel,
    registry: &Registry,
    root_scope: ScopeId,
) -> Vec<CanonicalScope> {
    let live_scopes = kernel.committed_scopes().collect::<Vec<_>>();
    let mut paths = HashMap::new();
    let mut visiting = HashSet::new();
    for scope in &live_scopes {
        let _ = scope_path(kernel, *scope, root_scope, &mut paths, &mut visiting);
    }
    let mut scopes = live_scopes
        .into_iter()
        .map(|scope| capture_scope(kernel, registry, scope, paths.get(&scope)))
        .collect::<Vec<_>>();
    scopes.sort_by(|left, right| left.path.cmp(&right.path));
    scopes
}

/// Captures one scope while retaining committed preorder and dynamic payload content.
fn capture_scope(
    kernel: &Kernel,
    registry: &Registry,
    scope: ScopeId,
    path: Option<&String>,
) -> CanonicalScope {
    let scope_path = path.map_or_else(|| "root/unresolved-scope".to_owned(), Clone::clone);
    let slots = kernel.committed_scope_slots(scope).unwrap_or_default();
    let slot_paths = canonical_slot_paths(slots, &scope_path);
    let captured_slots = slots
        .iter()
        .enumerate()
        .map(|(index, slot)| capture_slot(kernel, scope, slots, &slot_paths, index, slot))
        .collect();
    let mut subscriptions = registry.scope_subscriptions(scope).collect::<Vec<_>>();
    subscriptions.sort_by_key(subscription_sort_key);
    CanonicalScope {
        path: scope_path,
        slots: captured_slots,
        subscriptions,
    }
}

/// Captures every committed field that can affect logical reconstruction equivalence.
fn capture_slot(
    kernel: &Kernel,
    scope: ScopeId,
    slots: &[Slot],
    paths: &[Option<String>],
    index: usize,
    slot: &Slot,
) -> super::CanonicalSlot {
    let path = paths
        .get(index)
        .and_then(Option::as_ref)
        .cloned()
        .unwrap_or_else(|| format!("root/unresolved-slot:{index:08x}"));
    let children = linked_paths(slots, paths, slot.first_child);
    let next_sibling = linked_path(paths, slot.next_sibling);
    let dynamic_payload = kernel
        .committed_payload_slice(scope, slot)
        .map(<[u8]>::to_vec);
    let text = kernel.committed_text(scope, slot).map(str::to_owned);
    let mut actions = Vec::new();
    let mut binding_index = 0usize;
    while let Some((_, route, payload)) =
        kernel.committed_action_binding(scope, index, binding_index)
    {
        actions.push(CanonicalAction {
            registration: LogicalRouteRegistration {
                ordinal: route.index(),
                generation: route.generation(),
            },
            payload,
        });
        binding_index = binding_index.saturating_add(1);
    }
    super::CanonicalSlot {
        path,
        kind: slot.kind,
        style: slot.style,
        flags: slot.flags,
        payload_value: (slot.kind != SlotKind::Text as u16).then_some(slot.payload),
        children,
        next_sibling,
        dynamic_payload,
        text,
        actions,
    }
}

/// Follows a sibling chain and returns the referenced logical paths in order.
fn linked_paths(slots: &[Slot], paths: &[Option<String>], first: u32) -> Vec<String> {
    let mut output = Vec::new();
    let mut index = first;
    let mut steps = 0usize;
    while index != Slot::NONE_INDEX && steps < slots.len() {
        if let Some(path) = linked_path(paths, index) {
            output.push(path);
        }
        let Some(slot) = slots.get(index as usize) else {
            break;
        };
        index = slot.next_sibling;
        steps += 1;
    }
    output
}

/// Resolves one optional physical index into its canonical path.
fn linked_path(paths: &[Option<String>], index: u32) -> Option<String> {
    if index == Slot::NONE_INDEX {
        return None;
    }
    paths.get(index as usize).and_then(Clone::clone)
}

/// Computes a logical scope mount path without exposing physical scope IDs.
fn scope_path(
    kernel: &Kernel,
    scope: ScopeId,
    root_scope: ScopeId,
    paths: &mut HashMap<ScopeId, String>,
    visiting: &mut HashSet<ScopeId>,
) -> String {
    if let Some(path) = paths.get(&scope) {
        return path.clone();
    }
    if !visiting.insert(scope) {
        return "root/cyclic-scope".to_owned();
    }
    let Some(record) = kernel.scope(scope) else {
        visiting.remove(&scope);
        return "root/stale-scope".to_owned();
    };
    let parent_node = record.parent_mount();
    let result = if scope == root_scope || !parent_node.is_defined() {
        if scope == root_scope {
            "root".to_owned()
        } else {
            format!("root/orphan:{:016x}", scope.raw())
        }
    } else {
        parent_scope_path(kernel, parent_node, root_scope, paths, visiting)
    };
    visiting.remove(&scope);
    paths.insert(scope, result.clone());
    result
}

/// Resolves a child scope through its persistent parent node and committed slot path.
fn parent_scope_path(
    kernel: &Kernel,
    parent_node: NodeId,
    root_scope: ScopeId,
    paths: &mut HashMap<ScopeId, String>,
    visiting: &mut HashSet<ScopeId>,
) -> String {
    let Some(meta) = kernel.node(parent_node) else {
        return "root/stale-mount".to_owned();
    };
    let parent_scope = meta.scope();
    let scope_path = scope_path(kernel, parent_scope, root_scope, paths, visiting);
    let Some(slots) = kernel.committed_scope_slots(parent_scope) else {
        return "root/stale-mount".to_owned();
    };
    let slot_paths = canonical_slot_paths(slots, &scope_path);
    let parent_path = slot_paths
        .get(usize::from(meta.slot_index()))
        .and_then(Option::as_ref)
        .cloned()
        .unwrap_or_else(|| format!("{scope_path}/unresolved-mount"));
    format!("{parent_path}/scope")
}

/// Produces stable subscription ordering independent of hash-map iteration order.
fn subscription_sort_key(key: &SubscriptionKey) -> (u32, u32, u32) {
    (key.domain_index, key.domain_generation.get(), key.topic.0)
}
