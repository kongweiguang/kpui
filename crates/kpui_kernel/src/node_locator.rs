// @author kongweiguang

//! Compact node locators and checked read-only views over committed node metadata.

use crate::slot::SlotKind;
use core::mem::size_of;
use kpui_types::{LocalNodeKey, NodeId, ScopeId};

/// Compact generational locator into a scope slot and its persistent parent.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct NodeLocator {
    generation: u32,
    scope_index: u32,
    slot_index: u16,
    parent_slot: u16,
}

const _: () = assert!(size_of::<NodeLocator>() == 12);

impl NodeLocator {
    /// Creates a compact locator for one live node and its committed parent slot.
    pub(crate) const fn new(
        generation: u32,
        scope_index: u32,
        slot_index: u16,
        parent_slot: u16,
    ) -> Self {
        Self {
            generation,
            scope_index,
            slot_index,
            parent_slot,
        }
    }

    /// Returns the node slot generation used to reject stale identities.
    #[must_use]
    pub const fn generation(self) -> u32 {
        self.generation
    }

    /// Returns the physical scope arena index that owns this node.
    #[must_use]
    pub const fn scope_index(self) -> u32 {
        self.scope_index
    }

    /// Returns the node's committed local slot index, or the root sentinel.
    #[must_use]
    pub const fn slot_index(self) -> u16 {
        self.slot_index
    }

    /// Returns the parent node arena index; `u16::MAX` uniquely marks a scope root.
    #[must_use]
    pub const fn parent_slot(self) -> u16 {
        self.parent_slot
    }

    /// Reports whether this locator is the unique root record for its scope.
    #[must_use]
    pub const fn is_scope_root(self) -> bool {
        self.parent_slot == u16::MAX
    }
}

/// Checked, short-lived view over a live node locator and its committed metadata.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct NodeView<'a> {
    id: NodeId,
    locator: &'a NodeLocator,
    scope: ScopeId,
    parent: NodeId,
    local_key: LocalNodeKey,
    kind: SlotKind,
    mounted_scope: Option<ScopeId>,
}

impl<'a> NodeView<'a> {
    /// Creates a view after the kernel has checked arena generations and chunk membership.
    pub(crate) const fn new(
        id: NodeId,
        locator: &'a NodeLocator,
        scope: ScopeId,
        parent: NodeId,
        local_key: LocalNodeKey,
        kind: SlotKind,
        mounted_scope: Option<ScopeId>,
    ) -> Self {
        Self {
            id,
            locator,
            scope,
            parent,
            local_key,
            kind,
            mounted_scope,
        }
    }

    /// Returns the validated persistent identity.
    #[must_use]
    pub const fn id(self) -> NodeId {
        self.id
    }

    /// Returns the validated compact locator.
    #[must_use]
    pub const fn locator(self) -> &'a NodeLocator {
        self.locator
    }

    /// Returns the live owning scope handle, including its generation.
    #[must_use]
    pub const fn scope(self) -> ScopeId {
        self.scope
    }

    /// Returns the live parent identity or the current external mount parent for a root.
    #[must_use]
    pub const fn parent(self) -> NodeId {
        self.parent
    }

    /// Returns the checked namespaced sibling identity.
    #[must_use]
    pub const fn local_key(self) -> LocalNodeKey {
        self.local_key
    }

    /// Returns the checked committed slot kind.
    #[must_use]
    pub const fn kind(self) -> SlotKind {
        self.kind
    }

    /// Returns the live mounted child scope, if one is committed at this node.
    #[must_use]
    pub const fn mounted_scope(self) -> Option<ScopeId> {
        self.mounted_scope
    }

    /// Returns this node's committed slot index, or `u16::MAX` for a scope root.
    #[must_use]
    pub const fn slot_index(self) -> u16 {
        self.locator.slot_index
    }

    /// Builds transient reconciliation metadata without adding a persistent arena copy.
    pub(crate) const fn to_meta(self) -> NodeMeta {
        NodeMeta {
            scope: self.scope,
            parent: self.parent,
            local_key: self.local_key,
            slot_index: self.locator.slot_index,
            kind: self.kind,
            mounted_scope: self.mounted_scope,
        }
    }
}

/// Transient metadata used while building a reconciliation plan.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NodeMeta {
    pub(crate) scope: ScopeId,
    pub(crate) parent: NodeId,
    pub(crate) local_key: LocalNodeKey,
    pub(crate) slot_index: u16,
    pub(crate) kind: SlotKind,
    pub(crate) mounted_scope: Option<ScopeId>,
}

impl NodeMeta {
    /// Returns the scope that owns this node.
    #[must_use]
    pub const fn scope(&self) -> ScopeId {
        self.scope
    }

    /// Returns the persistent parent identity.
    #[must_use]
    pub const fn parent(&self) -> NodeId {
        self.parent
    }

    /// Returns the namespaced local identity key.
    #[must_use]
    pub const fn local_key(&self) -> LocalNodeKey {
        self.local_key
    }

    /// Returns the current slot index in the committed scope chunk.
    #[must_use]
    pub const fn slot_index(&self) -> u16 {
        self.slot_index
    }

    /// Returns the committed slot kind.
    #[must_use]
    pub const fn kind(&self) -> SlotKind {
        self.kind
    }

    /// Returns the attached child scope, if any.
    #[must_use]
    pub const fn mounted_scope(&self) -> Option<ScopeId> {
        self.mounted_scope
    }
}
