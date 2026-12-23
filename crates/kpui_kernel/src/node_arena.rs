// @author kongweiguang

//! No-ABA node and scope arenas with parent-local identity metadata.

pub use crate::node_locator::{NodeLocator, NodeMeta, NodeView};
use crate::payload::CommittedChunk;
use crate::slot::{ChunkHandle, RegistryId};
use core::num::NonZeroU32;
use kpui_types::{LocalNodeKey, NodeId, ScopeId, next_generation};

/// Allocation failure when an arena exhausts its 32-bit physical index space.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ArenaExhausted;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
enum NodeSlotState {
    Free,
    Live,
    PermanentlyRetired,
}

#[derive(Debug)]
struct NodeSlot {
    locator: NodeLocator,
    state: NodeSlotState,
}

/// Generational arena for compact retained node locators.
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

    /// Allocates a compact locator and keeps the root marker distinct from every child.
    pub fn allocate(
        &mut self,
        scope_index: u32,
        slot_index: u16,
        parent_slot: u16,
    ) -> Result<NodeId, ArenaExhausted> {
        let is_root = slot_index == u16::MAX;
        if is_root != (parent_slot == u16::MAX) {
            return Err(ArenaExhausted);
        }
        if let Some(index) = self.free.pop() {
            let slot = self.slots.get_mut(index as usize).ok_or(ArenaExhausted)?;
            if slot.state != NodeSlotState::Free {
                return Err(ArenaExhausted);
            }
            let generation = NonZeroU32::new(slot.locator.generation()).ok_or(ArenaExhausted)?;
            slot.locator = NodeLocator::new(generation.get(), scope_index, slot_index, parent_slot);
            slot.state = NodeSlotState::Live;
            self.live += 1;
            return Ok(NodeId::new(index, generation));
        }
        let index = u32::try_from(self.slots.len()).map_err(|_| ArenaExhausted)?;
        if index >= u32::from(u16::MAX) {
            return Err(ArenaExhausted);
        }
        self.slots.push(NodeSlot {
            locator: NodeLocator::new(1, scope_index, slot_index, parent_slot),
            state: NodeSlotState::Live,
        });
        self.live += 1;
        Ok(NodeId::new(index, NonZeroU32::MIN))
    }

    /// Returns the locator only for a live identity with the exact current generation.
    #[must_use]
    pub fn get(&self, id: NodeId) -> Option<&NodeLocator> {
        let slot = self.slots.get(id.index() as usize)?;
        (id.is_defined()
            && slot.state == NodeSlotState::Live
            && slot.locator.generation() == id.generation())
        .then_some(&slot.locator)
    }

    /// Replaces locator coordinates without changing the node's identity generation.
    pub fn update(&mut self, id: NodeId, locator: NodeLocator) -> bool {
        let Some(slot) = self.slots.get_mut(id.index() as usize) else {
            return false;
        };
        if !id.is_defined()
            || slot.state != NodeSlotState::Live
            || slot.locator.generation() != id.generation()
            || locator.generation() != id.generation()
            || (locator.slot_index() == u16::MAX) != (locator.parent_slot() == u16::MAX)
        {
            return false;
        }
        slot.locator = locator;
        true
    }

    /// Resolves a live parent locator by its compact physical slot index.
    #[must_use]
    pub(crate) fn id_at(&self, index: u16) -> Option<NodeId> {
        if index == u16::MAX {
            return None;
        }
        let slot = self.slots.get(usize::from(index))?;
        if slot.state != NodeSlotState::Live {
            return None;
        }
        Some(NodeId::new(
            u32::from(index),
            NonZeroU32::new(slot.locator.generation())?,
        ))
    }

    /// Frees a live node and permanently retires its physical slot at generation exhaustion.
    pub fn free(&mut self, id: NodeId) -> bool {
        let Some(slot) = self.slots.get_mut(id.index() as usize) else {
            return false;
        };
        if !id.is_defined()
            || slot.state != NodeSlotState::Live
            || slot.locator.generation() != id.generation()
        {
            return false;
        }
        self.live = self.live.saturating_sub(1);
        if let Some(next) = next_generation(slot.locator.generation()) {
            slot.locator = NodeLocator::new(
                next,
                slot.locator.scope_index(),
                slot.locator.slot_index(),
                slot.locator.parent_slot(),
            );
            slot.state = NodeSlotState::Free;
            self.free.push(id.index());
        } else {
            slot.state = NodeSlotState::PermanentlyRetired;
        }
        true
    }

    /// Returns live node identities and locators for ownership checks across mounts.
    pub(crate) fn iter(&self) -> impl Iterator<Item = (NodeId, &NodeLocator)> {
        self.slots.iter().enumerate().filter_map(|(index, slot)| {
            if slot.state != NodeSlotState::Live {
                return None;
            }
            let raw_index = u32::try_from(index).ok()?;
            let generation = NonZeroU32::new(slot.locator.generation())?;
            Some((NodeId::new(raw_index, generation), &slot.locator))
        })
    }

    /// Returns the number of live node locators.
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
            slot.locator = NodeLocator::new(
                generation,
                slot.locator.scope_index(),
                slot.locator.slot_index(),
                slot.locator.parent_slot(),
            );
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
    pub(crate) mount_key: LocalNodeKey,
    pub(crate) active: ChunkHandle,
    pub(crate) committed: CommittedChunk,
    pub(crate) node_map: NodeMap,
    pub(crate) registry_id: Option<RegistryId>,
    pub(crate) live_locator_count: usize,
}

impl ScopeRecord {
    /// Creates an empty scope record before its root node is allocated.
    pub(crate) fn empty(registry_id: Option<RegistryId>) -> Self {
        Self {
            scope_root: NodeId::INVALID,
            parent_mount: NodeId::INVALID,
            mount_key: LocalNodeKey::default(),
            active: ChunkHandle::EMPTY,
            committed: CommittedChunk::empty(registry_id),
            node_map: NodeMap { nodes: Vec::new() },
            registry_id,
            live_locator_count: 0,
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

    pub(crate) fn id_at(&self, index: u32) -> Option<ScopeId> {
        let slot = self.slots.get(index as usize)?;
        slot.value.as_ref()?;
        Some(ScopeId::new(index, NonZeroU32::new(slot.generation)?))
    }

    /// Frees a scope only after every node locator that refers to it has been retired.
    pub fn free(&mut self, id: ScopeId) -> Option<ScopeRecord> {
        let slot = self.slots.get_mut(id.index() as usize)?;
        if !id.is_defined() || slot.generation != id.generation() {
            return None;
        }
        if slot.value.as_ref()?.live_locator_count != 0 {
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
