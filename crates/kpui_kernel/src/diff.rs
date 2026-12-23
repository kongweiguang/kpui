// @author kongweiguang

//! Exact content-aware chunk comparison and immutable reconciliation summaries.

use crate::driver::ComponentProps;
use crate::payload::ScopePayloadBank;
use crate::slot::Slot;
use kpui_types::NodeId;

/// Change classification for one candidate against its currently committed contents.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ChunkDiff {
    slots_changed: bool,
    payload_changed: bool,
    mounts_changed: bool,
    bindings_changed: bool,
    resources_changed: bool,
    component_props_changed: bool,
}

impl ChunkDiff {
    /// Compares slot bytes and every scope-private payload category.
    #[must_use]
    pub fn between(
        old_slots: &[Slot],
        old_payloads: &ScopePayloadBank,
        new_slots: &[Slot],
        new_payloads: &ScopePayloadBank,
    ) -> Self {
        let slots_changed = old_slots != new_slots;
        let payload_changed = !old_payloads.content_eq(new_payloads);
        let mounts_changed = old_payloads.mounts() != new_payloads.mounts();
        let bindings_changed = old_payloads.actions() != new_payloads.actions()
            || old_payloads.props() != new_payloads.props();
        let resources_changed = !old_payloads.resource_revisions_eq(new_payloads);
        Self {
            slots_changed,
            payload_changed,
            mounts_changed,
            bindings_changed,
            resources_changed,
            component_props_changed: false,
        }
    }

    /// Compares regular payloads and typed component props through their erased driver equality functions.
    pub(crate) fn between_components(
        old_slots: &[Slot],
        old_payloads: &ScopePayloadBank,
        old_component_props: &[ComponentProps],
        new_slots: &[Slot],
        new_payloads: &ScopePayloadBank,
        new_component_props: &[ComponentProps],
    ) -> Self {
        let mut diff = Self::between(old_slots, old_payloads, new_slots, new_payloads);
        diff.component_props_changed = old_component_props.len() != new_component_props.len()
            || old_component_props
                .iter()
                .zip(new_component_props)
                .any(|(old, new)| old.slot_index != new.slot_index || !old.equal_value(new));
        diff
    }

    /// Reports whether slot records changed.
    #[must_use]
    pub const fn slots_changed(self) -> bool {
        self.slots_changed
    }

    /// Reports whether any payload category changed.
    #[must_use]
    pub const fn payload_changed(self) -> bool {
        self.payload_changed
    }

    /// Reports whether child scope descriptors changed.
    #[must_use]
    pub const fn mounts_changed(self) -> bool {
        self.mounts_changed
    }

    /// Reports whether action or property bindings changed.
    #[must_use]
    pub const fn bindings_changed(self) -> bool {
        self.bindings_changed
    }

    /// Reports whether external resource revisions changed.
    #[must_use]
    pub const fn resources_changed(self) -> bool {
        self.resources_changed
    }

    /// Reports whether any typed component property value changed.
    #[must_use]
    pub const fn component_props_changed(self) -> bool {
        self.component_props_changed
    }

    /// Reports exact identity across slots and all payload categories.
    #[must_use]
    pub const fn is_identical(self) -> bool {
        !self.slots_changed
            && !self.payload_changed
            && !self.mounts_changed
            && !self.bindings_changed
            && !self.resources_changed
            && !self.component_props_changed
    }
}

/// Persistent-node changes published by a successful reconciliation.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CommitDelta {
    inserted: Vec<NodeId>,
    removed: Vec<NodeId>,
    reordered: Vec<NodeId>,
    updated: Vec<NodeId>,
    diff: ChunkDiff,
}

impl CommitDelta {
    /// Creates an empty change summary without allocating heap storage.
    #[must_use]
    pub const fn empty(diff: ChunkDiff) -> Self {
        Self {
            inserted: Vec::new(),
            removed: Vec::new(),
            reordered: Vec::new(),
            updated: Vec::new(),
            diff,
        }
    }

    /// Creates a commit summary for a completed candidate publication.
    pub(crate) fn new(
        inserted: Vec<NodeId>,
        removed: Vec<NodeId>,
        reordered: Vec<NodeId>,
        updated: Vec<NodeId>,
        diff: ChunkDiff,
    ) -> Self {
        Self {
            inserted,
            removed,
            reordered,
            updated,
            diff,
        }
    }

    /// Returns newly allocated persistent node identities.
    #[must_use]
    pub fn inserted(&self) -> &[NodeId] {
        &self.inserted
    }

    /// Returns identities removed from the previous committed chunk.
    #[must_use]
    pub fn removed(&self) -> &[NodeId] {
        &self.removed
    }

    /// Returns identities whose local slot position changed.
    #[must_use]
    pub fn reordered(&self) -> &[NodeId] {
        &self.reordered
    }

    /// Returns identities whose slot data changed while identity was retained.
    #[must_use]
    pub fn updated(&self) -> &[NodeId] {
        &self.updated
    }

    /// Returns the exact chunk content comparison used for this commit.
    #[must_use]
    pub const fn diff(&self) -> ChunkDiff {
        self.diff
    }
}
