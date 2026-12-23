// @author kongweiguang

//! Prefix, suffix, then hash matching for persistent sibling identities.

mod validate;

use super::super::{Kernel, ReconcileError};
use crate::driver::ComponentProps;
use crate::node_arena::NodeMeta;
use crate::payload::{MountDescriptor, ScopePayloadBank};
use crate::slot::{Slot, SlotKind};
use kpui_types::{LocalNodeKey, NodeId, ScopeId};
use std::collections::{HashMap, HashSet};
use validate::local_key;
pub(super) use validate::{CandidateLayout, validate_layout, validate_mount_uniqueness};

/// Borrowed data required to build a persistent identity map.
pub(super) struct PlanInput<'a> {
    pub(super) scope: ScopeId,
    pub(super) scope_root: NodeId,
    pub(super) slots: &'a [Slot],
    pub(super) old_slots: &'a [Slot],
    pub(super) old_ids: &'a [NodeId],
    pub(super) old_payloads: &'a ScopePayloadBank,
    pub(super) old_component_props: &'a [ComponentProps],
    pub(super) component_props: &'a [ComponentProps],
    pub(super) layout: &'a CandidateLayout,
    pub(super) payloads: &'a ScopePayloadBank,
}

/// Reconciliation result prepared before any committed state is replaced.
#[derive(Debug)]
pub(super) struct NodePlan {
    pub(super) nodes: Vec<NodeId>,
    pub(super) parent_slots: Vec<u16>,
    pub(super) inserted: Vec<NodeId>,
    pub(super) removed: Vec<NodeId>,
    pub(super) reordered: Vec<NodeId>,
    pub(super) updated: Vec<NodeId>,
    pub(super) props_changes: Vec<PropsChange>,
    pub(super) pending_mounts: Vec<PendingMount>,
    pub(super) hook_touched: Vec<NodeId>,
}

#[derive(Clone, Debug)]
pub(super) struct PropsChange {
    pub(super) node: NodeId,
    pub(super) old_slot: Slot,
    pub(super) new_slot: Slot,
    pub(super) old_props: ComponentProps,
    pub(super) new_props: ComponentProps,
}

#[derive(Clone, Debug)]
pub(super) struct PendingMount {
    pub(super) node: NodeId,
    pub(super) slot_index: usize,
    pub(super) mount: Option<MountDescriptor>,
    pub(super) props: Option<ComponentProps>,
}

/// Error and provisional node IDs retained so the caller can roll back allocations.
pub(super) struct PlanFailure {
    pub(super) error: ReconcileError,
    pub(super) created: Vec<NodeId>,
}

#[derive(Clone, Debug)]
struct OldNode {
    id: NodeId,
    meta: NodeMeta,
    slot: Slot,
    component_id: Option<u32>,
    component_props: Option<ComponentProps>,
}

struct PlanBuilder<'a> {
    input: PlanInput<'a>,
    old_groups: HashMap<NodeId, Vec<OldNode>>,
    mounts: HashMap<usize, MountDescriptor>,
    nodes: Vec<NodeId>,
    inserted: Vec<NodeId>,
    removed: Vec<NodeId>,
    reordered: Vec<NodeId>,
    updated: Vec<NodeId>,
    props_changes: Vec<PropsChange>,
    pending_mounts: Vec<PendingMount>,
    retained: HashSet<NodeId>,
    pending_parents: Vec<(NodeId, Option<usize>)>,
}

struct PendingNodeAllocation {
    parent: NodeId,
    local_key: LocalNodeKey,
    slot_index: usize,
    kind: SlotKind,
    mount: Option<MountDescriptor>,
    props: Option<ComponentProps>,
}

/// Matches persistent IDs per parent and allocates only unmatched or incompatible slot kinds.
pub(super) fn build_node_plan(
    kernel: &mut Kernel,
    input: PlanInput<'_>,
) -> Result<NodePlan, PlanFailure> {
    let old_groups = match collect_old_groups(kernel, &input) {
        Ok(groups) => groups,
        Err(error) => {
            return Err(PlanFailure {
                error,
                created: Vec::new(),
            });
        }
    };
    let mounts = input
        .payloads
        .mounts()
        .iter()
        .map(|mount| (mount.slot_index() as usize, *mount))
        .collect();
    let mut builder = PlanBuilder::new(input, old_groups, mounts);
    while let Some((parent, parent_slot)) = builder.pending_parents.pop() {
        if let Err(error) = builder.process_parent(kernel, parent, parent_slot) {
            return Err(PlanFailure {
                error,
                created: builder.inserted,
            });
        }
    }
    builder.finish(kernel)
}

impl<'a> PlanBuilder<'a> {
    /// Initializes output vectors and starts from the scope root's child list.
    fn new(
        input: PlanInput<'a>,
        old_groups: HashMap<NodeId, Vec<OldNode>>,
        mounts: HashMap<usize, MountDescriptor>,
    ) -> Self {
        let count = input.slots.len();
        Self {
            pending_parents: vec![(input.scope_root, None)],
            input,
            old_groups,
            mounts,
            nodes: vec![NodeId::INVALID; count],
            inserted: Vec::new(),
            removed: Vec::new(),
            reordered: Vec::new(),
            updated: Vec::new(),
            props_changes: Vec::new(),
            pending_mounts: Vec::new(),
            retained: HashSet::new(),
        }
    }

    /// Reconciles one parent's children and queues their descendants.
    fn process_parent(
        &mut self,
        kernel: &mut Kernel,
        parent: NodeId,
        parent_slot: Option<usize>,
    ) -> Result<(), ReconcileError> {
        let children = match parent_slot {
            Some(index) => self
                .input
                .layout
                .children
                .get(index)
                .ok_or(ReconcileError::InvalidSlotTopology)?,
            None => &self.input.layout.roots,
        };
        let old = self
            .old_groups
            .get(&parent)
            .map(Vec::as_slice)
            .unwrap_or(&[]);
        let matches = match_children(
            old,
            children,
            self.input.slots,
            &self.mounts,
            self.input.component_props,
        );
        for (position, slot_index) in children.iter().copied().enumerate() {
            let slot = *self
                .input
                .slots
                .get(slot_index)
                .ok_or(ReconcileError::InvalidSlotTopology)?;
            let local = local_key(slot);
            let kind = SlotKind::from_raw(slot.kind).ok_or(ReconcileError::InvalidSlotTopology)?;
            let mount = self.mounts.get(&slot_index).copied();
            let component_props = self
                .input
                .component_props
                .iter()
                .find(|props| props.slot_index as usize == slot_index)
                .cloned();
            let node = match matches.get(position).and_then(Option::as_ref) {
                Some(previous) => {
                    self.reuse_node(previous, slot, slot_index, kind, component_props)
                }
                None => self.allocate_node(
                    kernel,
                    PendingNodeAllocation {
                        parent,
                        local_key: local,
                        slot_index,
                        kind,
                        mount,
                        props: component_props,
                    },
                )?,
            };
            self.nodes[slot_index] = node;
            if !self.input.layout.children[slot_index].is_empty() {
                self.pending_parents.push((node, Some(slot_index)));
            }
        }
        Ok(())
    }

    /// Reuses a compatible node and records reorder, data, and component property changes.
    fn reuse_node(
        &mut self,
        old: &OldNode,
        slot: Slot,
        index: usize,
        kind: SlotKind,
        new_props: Option<ComponentProps>,
    ) -> NodeId {
        self.retained.insert(old.id);
        if old.meta.slot_index() as usize != index {
            self.reordered.push(old.id);
        }
        let props_changed = kind == SlotKind::Component
            && old.component_props.as_ref().is_some_and(|old_props| {
                new_props
                    .as_ref()
                    .is_some_and(|new_props| !old_props.equal_value(new_props))
            });
        if old.slot != slot || props_changed {
            self.updated.push(old.id);
        }
        if props_changed
            && let (Some(old_props), Some(new_props)) = (&old.component_props, new_props)
        {
            self.props_changes.push(PropsChange {
                node: old.id,
                old_slot: old.slot,
                new_slot: slot,
                old_props: old_props.clone(),
                new_props,
            });
        }
        old.id
    }

    /// Allocates a node for an unmatched slot and registers its pending mount hook.
    fn allocate_node(
        &mut self,
        kernel: &mut Kernel,
        allocation: PendingNodeAllocation,
    ) -> Result<NodeId, ReconcileError> {
        let PendingNodeAllocation {
            parent,
            local_key,
            slot_index,
            kind,
            mount,
            props,
        } = allocation;
        let meta = make_meta(self.input.scope, parent, local_key, slot_index, kind, mount)?;
        let parent_slot = u16::try_from(parent.index())
            .ok()
            .filter(|index| *index != u16::MAX)
            .ok_or(ReconcileError::InvalidSlotTopology)?;
        let node = kernel
            .nodes
            .allocate(self.input.scope.index(), meta.slot_index(), parent_slot)
            .map_err(|_| ReconcileError::NodeArenaExhausted)?;
        self.inserted.push(node);
        if kind == SlotKind::Component || mount.is_some() {
            self.pending_mounts.push(PendingMount {
                node,
                slot_index,
                mount,
                props,
            });
        }
        Ok(node)
    }

    /// Finalizes removals and builds metadata aligned with candidate slots.
    fn finish(mut self, kernel: &Kernel) -> Result<NodePlan, PlanFailure> {
        for old in self.input.old_ids.iter().copied() {
            if !self.retained.contains(&old) {
                self.removed.push(old);
            }
        }
        let parent_slots = match build_parent_slots(kernel, &self.input, &self.nodes) {
            Ok(parent_slots) => parent_slots,
            Err(error) => {
                return Err(PlanFailure {
                    error,
                    created: self.inserted,
                });
            }
        };
        Ok(NodePlan {
            nodes: self.nodes,
            parent_slots,
            inserted: self.inserted,
            removed: self.removed,
            reordered: self.reordered,
            updated: self.updated,
            props_changes: self.props_changes,
            pending_mounts: self.pending_mounts,
            hook_touched: Vec::new(),
        })
    }
}

/// Groups previous child identities by persistent parent in committed slot order.
fn collect_old_groups(
    kernel: &Kernel,
    input: &PlanInput<'_>,
) -> Result<HashMap<NodeId, Vec<OldNode>>, ReconcileError> {
    let mut groups: HashMap<NodeId, Vec<OldNode>> = HashMap::new();
    for (index, id) in input.old_ids.iter().copied().enumerate() {
        let meta = kernel
            .node(id)
            .map(|view| view.to_meta())
            .ok_or(ReconcileError::InvalidSlotTopology)?;
        let slot = *input
            .old_slots
            .get(index)
            .ok_or(ReconcileError::InvalidSlotTopology)?;
        groups.entry(meta.parent()).or_default().push(OldNode {
            id,
            meta: meta.clone(),
            slot,
            component_id: input
                .old_payloads
                .mounts()
                .iter()
                .find(|mount| mount.slot_index() as usize == index)
                .and_then(|mount| mount.component_id()),
            component_props: input
                .old_component_props
                .iter()
                .find(|props| props.slot_index as usize == index)
                .cloned(),
        });
    }
    Ok(groups)
}

/// Matches a common prefix and suffix directly, then indexes the reordered middle.
fn match_children(
    old: &[OldNode],
    new: &[usize],
    slots: &[Slot],
    mounts: &HashMap<usize, MountDescriptor>,
    component_props: &[ComponentProps],
) -> Vec<Option<OldNode>> {
    let mut matches = vec![None; new.len()];
    let mut prefix = 0;
    while prefix < old.len().min(new.len())
        && compatible(
            &old[prefix],
            new[prefix],
            slots[new[prefix]],
            mounts,
            component_props,
        )
    {
        matches[prefix] = Some(old[prefix].clone());
        prefix += 1;
    }
    let (mut old_end, mut new_end) = (old.len(), new.len());
    while old_end > prefix
        && new_end > prefix
        && compatible(
            &old[old_end - 1],
            new[new_end - 1],
            slots[new[new_end - 1]],
            mounts,
            component_props,
        )
    {
        old_end -= 1;
        new_end -= 1;
        matches[new_end] = Some(old[old_end].clone());
    }
    let mut middle = HashMap::with_capacity(old_end.saturating_sub(prefix));
    for (index, entry) in old[prefix..old_end].iter().enumerate() {
        middle.insert(entry.meta.local_key(), prefix + index);
    }
    for position in prefix..new_end {
        let slot = slots[new[position]];
        if let Some(old_index) = middle.get(&local_key(slot)).copied()
            && compatible(
                &old[old_index],
                new[position],
                slot,
                mounts,
                component_props,
            )
        {
            matches[position] = Some(old[old_index].clone());
        }
    }
    matches
}

/// Checks whether an old local identity keeps the same primitive kind.
fn compatible(
    old: &OldNode,
    new_index: usize,
    new: Slot,
    mounts: &HashMap<usize, MountDescriptor>,
    component_props: &[ComponentProps],
) -> bool {
    if old.meta.local_key() != local_key(new)
        || !SlotKind::from_raw(new.kind).is_some_and(|kind| old.meta.kind() == kind)
    {
        return false;
    }
    if SlotKind::from_raw(new.kind) != Some(SlotKind::Component) {
        return true;
    }
    let new_component_id = mounts
        .get(&new_index)
        .and_then(|mount| mount.component_id());
    let has_new_props = component_props
        .iter()
        .any(|props| props.slot_index as usize == new_index);
    old.component_id == new_component_id && old.component_props.is_some() && has_new_props
}

/// Stores compact physical parent indices aligned with candidate slots.
fn build_parent_slots(
    kernel: &Kernel,
    input: &PlanInput<'_>,
    nodes: &[NodeId],
) -> Result<Vec<u16>, ReconcileError> {
    let root = kernel
        .scopes
        .get(input.scope)
        .ok_or(ReconcileError::StaleScope)?
        .scope_root;
    let mut parent_slots = Vec::with_capacity(input.slots.len());
    for (index, _) in input.slots.iter().enumerate() {
        let parent_slot = match input
            .layout
            .parent_slots
            .get(index)
            .ok_or(ReconcileError::InvalidSlotTopology)?
        {
            Some(parent_index) => nodes
                .get(*parent_index)
                .ok_or(ReconcileError::InvalidSlotTopology)?
                .index(),
            None => root.index(),
        };
        let parent_slot =
            u16::try_from(parent_slot).map_err(|_| ReconcileError::InvalidSlotTopology)?;
        if parent_slot == u16::MAX {
            return Err(ReconcileError::InvalidSlotTopology);
        }
        parent_slots.push(parent_slot);
    }
    Ok(parent_slots)
}

/// Creates node metadata after checking the compact local slot index.
fn make_meta(
    scope: ScopeId,
    parent: NodeId,
    local_key: LocalNodeKey,
    index: usize,
    kind: SlotKind,
    mount: Option<MountDescriptor>,
) -> Result<NodeMeta, ReconcileError> {
    let slot_index = u16::try_from(index).map_err(|_| ReconcileError::InvalidSlotTopology)?;
    Ok(NodeMeta {
        scope,
        parent,
        local_key,
        slot_index,
        kind,
        mounted_scope: mount
            .map(MountDescriptor::child_scope)
            .filter(|scope| scope.is_defined()),
    })
}
