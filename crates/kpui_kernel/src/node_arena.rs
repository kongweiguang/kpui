// @author kongweiguang

//! No-ABA node and scope arenas with parent-local identity metadata.

use crate::payload::CommittedChunk;
use crate::slot::{ChunkHandle, RegistryId, SlotKind};
use core::num::NonZeroU32;
use kpui_types::{LocalNodeKey, NodeId, ScopeId, next_generation};

/// Allocation failure when an arena exhausts its 32-bit physical index space.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ArenaExhausted;

#[derive(Debug)]
struct NodeSlot {
    generation: u32,
    permanently_retired: bool,
    value: Option<NodeMeta>,
}

/// Persistent node identity metadata used to reconcile sibling reorder and mounts.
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

/// Generational arena for retained node identities.
#[derive(Debug, Default)]
pub struct NodeArena {
    slots: Vec<NodeSlot>,
    free: Vec<u32>,
    live: usize,
}

impl NodeArena {
    /// Creates an empty node arena.
    #[must_use]
    pub const fn new() -> Self {
        Self {
            slots: Vec::new(),
            free: Vec::new(),
            live: 0,
        }
    }

    /// Allocates a node identity with its complete current reconciliation metadata.
    pub fn allocate(&mut self, meta: NodeMeta) -> Result<NodeId, ArenaExhausted> {
        if let Some(index) = self.free.pop() {
            let slot = self.slots.get_mut(index as usize).ok_or(ArenaExhausted)?;
            if slot.permanently_retired || slot.value.is_some() {
                return Err(ArenaExhausted);
            }
            let generation = NonZeroU32::new(slot.generation).ok_or(ArenaExhausted)?;
            slot.value = Some(meta);
            self.live += 1;
            return Ok(NodeId::new(index, generation));
        }
        let index = u32::try_from(self.slots.len()).map_err(|_| ArenaExhausted)?;
        self.slots.push(NodeSlot {
            generation: 1,
            permanently_retired: false,
            value: Some(meta),
        });
        self.live += 1;
        Ok(NodeId::new(index, NonZeroU32::MIN))
    }

    /// Returns node metadata only for a live matching generation.
    #[must_use]
    pub fn get(&self, id: NodeId) -> Option<&NodeMeta> {
        let slot = self.slots.get(id.index() as usize)?;
        (id.is_defined() && slot.generation == id.generation())
            .then_some(slot.value.as_ref())
            .flatten()
    }

    /// Replaces metadata on a live node without changing its identity generation.
    pub fn update(&mut self, id: NodeId, meta: NodeMeta) -> bool {
        let Some(slot) = self.slots.get_mut(id.index() as usize) else {
            return false;
        };
        if !id.is_defined() || slot.generation != id.generation() || slot.value.is_none() {
            return false;
        }
        slot.value = Some(meta);
        true
    }

    /// Frees a live node and retires its physical slot at generation exhaustion.
    pub fn free(&mut self, id: NodeId) -> bool {
        let Some(slot) = self.slots.get_mut(id.index() as usize) else {
            return false;
        };
        if !id.is_defined() || slot.generation != id.generation() || slot.value.take().is_none() {
            return false;
        }
        self.live = self.live.saturating_sub(1);
        if let Some(next) = next_generation(slot.generation) {
            slot.generation = next;
            self.free.push(id.index());
        } else {
            slot.permanently_retired = true;
        }
        true
    }

    /// Returns live node identities and metadata for ownership checks across mounts.
    pub(crate) fn iter(&self) -> impl Iterator<Item = (NodeId, &NodeMeta)> {
        self.slots.iter().enumerate().filter_map(|(index, slot)| {
            let raw_index = u32::try_from(index).ok()?;
            let generation = NonZeroU32::new(slot.generation)?;
            let meta = slot.value.as_ref()?;
            Some((NodeId::new(raw_index, generation), meta))
        })
    }

    /// Returns the number of live node slots.
    #[must_use]
    pub const fn live_count(&self) -> usize {
        self.live
    }

    /// Returns the number of physical node slots, including retired entries.
    #[must_use]
    pub fn physical_slots(&self) -> usize {
        self.slots.len()
    }

    #[cfg(test)]
    pub(crate) fn force_generation(&mut self, id: NodeId, generation: u32) {
        if let Some(slot) = self.slots.get_mut(id.index() as usize) {
            slot.generation = generation;
        }
    }
}

/// Compact node identity array aligned with the active slot chunk.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct NodeMap {
    nodes: Vec<NodeId>,
}

impl NodeMap {
    /// Creates a node map with the supplied slot-to-node mapping.
    pub(crate) fn new(nodes: Vec<NodeId>) -> Self {
        Self { nodes }
    }

    /// Returns the ordered node identities.
    pub(crate) fn as_slice(&self) -> &[NodeId] {
        &self.nodes
    }
}

/// Persistent metadata for one mounted scope.
#[derive(Clone, Debug)]
pub struct ScopeRecord {
    pub(crate) scope_root: NodeId,
    pub(crate) parent_mount: NodeId,
    pub(crate) active: ChunkHandle,
    pub(crate) committed: CommittedChunk,
    pub(crate) node_map: NodeMap,
    pub(crate) registry_id: Option<RegistryId>,
}

impl ScopeRecord {
    /// Creates an empty scope record before its root node is allocated.
    pub(crate) const fn empty(registry_id: Option<RegistryId>) -> Self {
        Self {
            scope_root: NodeId::INVALID,
            parent_mount: NodeId::INVALID,
            active: ChunkHandle::EMPTY,
            committed: CommittedChunk::empty(registry_id),
            node_map: NodeMap { nodes: Vec::new() },
            registry_id,
        }
    }

    /// Returns the persistent root node of this scope.
    #[must_use]
    pub const fn scope_root(&self) -> NodeId {
        self.scope_root
    }

    /// Returns the current parent mount node.
    #[must_use]
    pub const fn parent_mount(&self) -> NodeId {
        self.parent_mount
    }

    /// Returns the immutable committed payload owner.
    #[must_use]
    pub const fn committed(&self) -> &CommittedChunk {
        &self.committed
    }

    /// Returns the registry that owns routes committed by this scope.
    #[must_use]
    pub const fn registry_id(&self) -> Option<RegistryId> {
        self.registry_id
    }
}

#[derive(Debug)]
struct ScopeSlot {
    generation: u32,
    permanently_retired: bool,
    value: Option<ScopeRecord>,
}

/// Generational arena for mounted scopes and their committed chunks.
#[derive(Debug, Default)]
pub struct ScopeArena {
    slots: Vec<ScopeSlot>,
    free: Vec<u32>,
    live: usize,
}

impl ScopeArena {
    /// Creates an empty scope arena.
    #[must_use]
    pub const fn new() -> Self {
        Self {
            slots: Vec::new(),
            free: Vec::new(),
            live: 0,
        }
    }

    /// Allocates a scope record and returns its persistent identity.
    pub fn allocate(&mut self, record: ScopeRecord) -> Result<ScopeId, ArenaExhausted> {
        if let Some(index) = self.free.pop() {
            let slot = self.slots.get_mut(index as usize).ok_or(ArenaExhausted)?;
            if slot.permanently_retired || slot.value.is_some() {
                return Err(ArenaExhausted);
            }
            let generation = NonZeroU32::new(slot.generation).ok_or(ArenaExhausted)?;
            slot.value = Some(record);
            self.live += 1;
            return Ok(ScopeId::new(index, generation));
        }
        let index = u32::try_from(self.slots.len()).map_err(|_| ArenaExhausted)?;
        self.slots.push(ScopeSlot {
            generation: 1,
            permanently_retired: false,
            value: Some(record),
        });
        self.live += 1;
        Ok(ScopeId::new(index, NonZeroU32::MIN))
    }

    /// Returns a scope record only for a live matching generation.
    #[must_use]
    pub fn get(&self, id: ScopeId) -> Option<&ScopeRecord> {
        let slot = self.slots.get(id.index() as usize)?;
        (id.is_defined() && slot.generation == id.generation())
            .then_some(slot.value.as_ref())
            .flatten()
    }

    /// Iterates live scope handles without allocating or visiting retired records.
    pub(crate) fn iter(&self) -> impl Iterator<Item = ScopeId> + '_ {
        self.slots.iter().enumerate().filter_map(|(index, slot)| {
            let raw_index = u32::try_from(index).ok()?;
            let generation = NonZeroU32::new(slot.generation)?;
            slot.value.as_ref()?;
            Some(ScopeId::new(raw_index, generation))
        })
    }

    /// Returns mutable scope metadata only for a live matching generation.
    pub(crate) fn get_mut(&mut self, id: ScopeId) -> Option<&mut ScopeRecord> {
        let slot = self.slots.get_mut(id.index() as usize)?;
        if !id.is_defined() || slot.generation != id.generation() {
            return None;
        }
        slot.value.as_mut()
    }

    /// Frees a scope record and permanently retires an exhausted physical slot.
    pub fn free(&mut self, id: ScopeId) -> Option<ScopeRecord> {
        let slot = self.slots.get_mut(id.index() as usize)?;
        if !id.is_defined() || slot.generation != id.generation() {
            return None;
        }
        let record = slot.value.take()?;
        self.live = self.live.saturating_sub(1);
        if let Some(next) = next_generation(slot.generation) {
            slot.generation = next;
            self.free.push(id.index());
        } else {
            slot.permanently_retired = true;
        }
        Some(record)
    }

    /// Returns the number of live scopes.
    #[must_use]
    pub const fn live_count(&self) -> usize {
        self.live
    }

    /// Returns the number of physical scope slots, including retired entries.
    #[must_use]
    pub fn physical_slots(&self) -> usize {
        self.slots.len()
    }

    #[cfg(test)]
    pub(crate) fn force_generation(&mut self, id: ScopeId, generation: u32) {
        if let Some(slot) = self.slots.get_mut(id.index() as usize) {
            slot.generation = generation;
        }
    }
}
