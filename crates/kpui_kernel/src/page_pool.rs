// @author kongweiguang

//! Generational regular slot pages and contiguous oversize chunk reuse.

use crate::payload::EmitError;
use crate::slot::{ChunkHandle, MAX_SLOTS_PER_SCOPE, REGULAR_PAGE_SLOTS, Slot, SlotKind};
use kpui_types::{NodeKey, SourceSite, StyleId, next_generation};

const REGULAR_CLASS_COUNT: usize = 10;
const OVERSIZE_CLASS_COUNT: usize = 5;

#[derive(Clone, Copy, Debug)]
struct BlockAddress {
    page: u32,
    block: u16,
}

#[derive(Debug)]
struct RegularBlock {
    generation: u32,
    live: bool,
    retired: bool,
}

#[derive(Debug)]
struct RegularPage {
    class: u8,
    slots: Box<[Slot]>,
    blocks: Vec<RegularBlock>,
}

/// Contiguous allocation arena for chunks larger than one 64 KiB page.
#[derive(Debug, Default)]
pub(crate) struct OversizeArena {
    blocks: Vec<OversizeBlock>,
    free: [Vec<u32>; OVERSIZE_CLASS_COUNT],
    live_blocks: usize,
    live_slots: usize,
}

#[derive(Debug)]
struct OversizeBlock {
    generation: u32,
    capacity: usize,
    len: usize,
    slots: Box<[Slot]>,
    live: bool,
    retired: bool,
}

impl OversizeArena {
    /// Creates an empty contiguous block arena.
    #[must_use]
    pub(crate) fn new() -> Self {
        Self {
            blocks: Vec::new(),
            free: core::array::from_fn(|_| Vec::new()),
            live_blocks: 0,
            live_slots: 0,
        }
    }

    /// Returns the number of physical blocks retained for reuse.
    #[must_use]
    pub(crate) fn block_count(&self) -> usize {
        self.blocks.len()
    }

    /// Allocates or reuses one contiguous oversize block and copies its live slots.
    fn allocate(&mut self, slots: &[Slot]) -> Result<ChunkHandle, EmitError> {
        let capacity = slots.len().next_power_of_two();
        let class = oversize_class(capacity);
        let index = if let Some(index) = self.free[class].pop() {
            index
        } else {
            let index = u32::try_from(self.blocks.len()).map_err(|_| capacity_error())?;
            let empty = Slot::new(NodeKey::INVALID, SlotKind::Container, StyleId::DEFAULT);
            let storage = vec![empty; capacity].into_boxed_slice();
            self.blocks.push(OversizeBlock {
                generation: 1,
                capacity,
                len: 0,
                slots: storage,
                live: false,
                retired: false,
            });
            index
        };
        let block = self
            .blocks
            .get_mut(index as usize)
            .ok_or_else(capacity_error)?;
        if block.live || block.retired || block.capacity != capacity {
            return Err(capacity_error());
        }
        block.slots[..slots.len()].copy_from_slice(slots);
        block.len = slots.len();
        block.live = true;
        self.live_blocks += 1;
        self.live_slots += slots.len();
        Ok(ChunkHandle {
            pool_index: index,
            pool_generation: block.generation,
            offset: 0,
            len: slots.len() as u16,
            cap_class: ChunkHandle::CAP_CLASS_OVERSIZE,
            storage_kind: ChunkHandle::STORAGE_OVERSIZE_BLOCK,
            reserved: 0,
        })
    }

    /// Returns a chunk slice only while its allocation generation remains live.
    fn get(&self, handle: ChunkHandle) -> Option<&[Slot]> {
        if handle.storage_kind != ChunkHandle::STORAGE_OVERSIZE_BLOCK
            || handle.cap_class != ChunkHandle::CAP_CLASS_OVERSIZE
            || handle.offset != 0
        {
            return None;
        }
        let block = self.blocks.get(handle.pool_index as usize)?;
        if !block.live
            || block.generation != handle.pool_generation
            || block.len != handle.len as usize
        {
            return None;
        }
        block.slots.get(..block.len)
    }

    /// Reclaims a live oversize block and permanently retires exhausted generations.
    fn free(&mut self, handle: ChunkHandle) -> bool {
        let Some(block) = self.blocks.get_mut(handle.pool_index as usize) else {
            return false;
        };
        if handle.storage_kind != ChunkHandle::STORAGE_OVERSIZE_BLOCK
            || handle.cap_class != ChunkHandle::CAP_CLASS_OVERSIZE
            || handle.pool_generation != block.generation
            || handle.len as usize != block.len
            || !block.live
        {
            return false;
        }
        block.live = false;
        self.live_blocks = self.live_blocks.saturating_sub(1);
        self.live_slots = self.live_slots.saturating_sub(block.len);
        block.len = 0;
        if let Some(next) = next_generation(block.generation) {
            block.generation = next;
            self.free[oversize_class(block.capacity)].push(handle.pool_index);
        } else {
            block.retired = true;
        }
        true
    }

    #[cfg(test)]
    pub(crate) fn force_generation(&mut self, handle: ChunkHandle, generation: u32) {
        if let Some(block) = self.blocks.get_mut(handle.pool_index as usize) {
            block.generation = generation;
        }
    }
}

/// Reusable physical storage for regular and oversize slot chunks.
#[derive(Debug)]
pub(crate) struct SlotPagePool {
    pages: Vec<RegularPage>,
    regular_free: [Vec<BlockAddress>; REGULAR_CLASS_COUNT],
    oversize: OversizeArena,
    live_blocks: usize,
    live_slots: usize,
}

impl Default for SlotPagePool {
    fn default() -> Self {
        Self::new()
    }
}

impl SlotPagePool {
    /// Creates an empty page pool with ten independent regular size-class free lists.
    #[must_use]
    pub(crate) fn new() -> Self {
        Self {
            pages: Vec::new(),
            regular_free: core::array::from_fn(|_| Vec::new()),
            oversize: OversizeArena::new(),
            live_blocks: 0,
            live_slots: 0,
        }
    }

    /// Allocates a real physical block and copies the candidate slots into it.
    pub(crate) fn allocate(&mut self, slots: &[Slot]) -> Result<ChunkHandle, EmitError> {
        if slots.len() > MAX_SLOTS_PER_SCOPE {
            return Err(capacity_error());
        }
        if slots.is_empty() {
            return Ok(ChunkHandle::EMPTY);
        }
        if slots.len() > REGULAR_PAGE_SLOTS {
            let handle = self.oversize.allocate(slots)?;
            self.live_blocks += 1;
            self.live_slots += slots.len();
            return Ok(handle);
        }
        let class = regular_class(slots.len());
        if self.regular_free[class].is_empty() {
            self.add_regular_page(class)?;
        }
        let address = self.regular_free[class].pop().ok_or_else(capacity_error)?;
        let page = self
            .pages
            .get_mut(address.page as usize)
            .ok_or_else(capacity_error)?;
        let block = page
            .blocks
            .get_mut(address.block as usize)
            .ok_or_else(capacity_error)?;
        if block.live || block.retired {
            return Err(capacity_error());
        }
        let capacity = class_capacity(class);
        let start = address.block as usize * capacity;
        page.slots[start..start + slots.len()].copy_from_slice(slots);
        block.live = true;
        self.live_blocks += 1;
        self.live_slots += slots.len();
        Ok(ChunkHandle {
            pool_index: address.page,
            pool_generation: block.generation,
            offset: start as u16,
            len: slots.len() as u16,
            cap_class: class as u8,
            storage_kind: ChunkHandle::STORAGE_REGULAR_PAGE,
            reserved: 0,
        })
    }

    /// Resolves an allocation after validating class, range, and block generation.
    #[must_use]
    pub(crate) fn get(&self, handle: ChunkHandle) -> Option<&[Slot]> {
        match handle.storage_kind {
            ChunkHandle::STORAGE_EMPTY if handle == ChunkHandle::EMPTY => Some(&[]),
            ChunkHandle::STORAGE_REGULAR_PAGE => {
                let class = usize::from(handle.cap_class);
                if class >= REGULAR_CLASS_COUNT
                    || handle.cap_class == ChunkHandle::CAP_CLASS_OVERSIZE
                {
                    return None;
                }
                let capacity = class_capacity(class);
                let start = usize::from(handle.offset);
                if start % capacity != 0 || start + usize::from(handle.len) > REGULAR_PAGE_SLOTS {
                    return None;
                }
                let page = self.pages.get(handle.pool_index as usize)?;
                if page.class as usize != class {
                    return None;
                }
                let block_index = start / capacity;
                let block = page.blocks.get(block_index)?;
                if !block.live || block.generation != handle.pool_generation {
                    return None;
                }
                page.slots.get(start..start + usize::from(handle.len))
            }
            ChunkHandle::STORAGE_OVERSIZE_BLOCK => self.oversize.get(handle),
            _ => None,
        }
    }

    /// Frees a chunk exactly once and recycles its physical block in constant time.
    pub(crate) fn free(&mut self, handle: ChunkHandle) -> bool {
        if handle == ChunkHandle::EMPTY {
            return true;
        }
        if handle.storage_kind == ChunkHandle::STORAGE_OVERSIZE_BLOCK {
            if !self.oversize.free(handle) {
                return false;
            }
            self.live_blocks = self.live_blocks.saturating_sub(1);
            self.live_slots = self.live_slots.saturating_sub(handle.len as usize);
            return true;
        }
        if handle.storage_kind != ChunkHandle::STORAGE_REGULAR_PAGE {
            return false;
        }
        let class = usize::from(handle.cap_class);
        if class >= REGULAR_CLASS_COUNT {
            return false;
        }
        let capacity = class_capacity(class);
        let start = usize::from(handle.offset);
        if start % capacity != 0 || start >= REGULAR_PAGE_SLOTS {
            return false;
        }
        let block_index = start / capacity;
        let Some(page) = self.pages.get_mut(handle.pool_index as usize) else {
            return false;
        };
        if page.class as usize != class {
            return false;
        }
        let Some(block) = page.blocks.get_mut(block_index) else {
            return false;
        };
        if !block.live || block.generation != handle.pool_generation {
            return false;
        }
        block.live = false;
        self.live_blocks = self.live_blocks.saturating_sub(1);
        self.live_slots = self.live_slots.saturating_sub(handle.len as usize);
        if let Some(next) = next_generation(block.generation) {
            block.generation = next;
            self.regular_free[class].push(BlockAddress {
                page: handle.pool_index,
                block: block_index as u16,
            });
        } else {
            block.retired = true;
        }
        true
    }

    /// Returns the number of committed 64 KiB regular pages.
    #[must_use]
    pub(crate) fn regular_page_count(&self) -> usize {
        self.pages.len()
    }

    /// Returns the number of retained oversize blocks.
    #[must_use]
    pub(crate) fn oversize_block_count(&self) -> usize {
        self.oversize.block_count()
    }

    /// Returns the total number of live regular and oversize blocks.
    #[must_use]
    pub(crate) fn live_blocks(&self) -> usize {
        self.live_blocks
    }

    /// Returns the total number of live slots across all allocations.
    #[must_use]
    pub(crate) fn live_slots(&self) -> usize {
        self.live_slots
    }

    /// Adds one physical page dedicated to a regular size class and initializes its free list.
    fn add_regular_page(&mut self, class: usize) -> Result<(), EmitError> {
        let page_index = u32::try_from(self.pages.len()).map_err(|_| capacity_error())?;
        let empty = Slot::new(NodeKey::INVALID, SlotKind::Container, StyleId::DEFAULT);
        let storage = vec![empty; REGULAR_PAGE_SLOTS].into_boxed_slice();
        let capacity = class_capacity(class);
        let block_count = REGULAR_PAGE_SLOTS / capacity;
        let blocks = (0..block_count)
            .map(|_| RegularBlock {
                generation: 1,
                live: false,
                retired: false,
            })
            .collect();
        self.pages.push(RegularPage {
            class: class as u8,
            slots: storage,
            blocks,
        });
        for block in 0..block_count {
            self.regular_free[class].push(BlockAddress {
                page: page_index,
                block: block as u16,
            });
        }
        Ok(())
    }

    #[cfg(test)]
    pub(crate) fn force_generation(&mut self, handle: ChunkHandle, generation: u32) {
        if handle.storage_kind == ChunkHandle::STORAGE_REGULAR_PAGE {
            let class = usize::from(handle.cap_class);
            let capacity = class_capacity(class);
            let block_index = usize::from(handle.offset) / capacity;
            if let Some(block) = self
                .pages
                .get_mut(handle.pool_index as usize)
                .and_then(|page| page.blocks.get_mut(block_index))
            {
                block.generation = generation;
            }
        } else {
            self.oversize.force_generation(handle, generation);
        }
    }
}

fn regular_class(len: usize) -> usize {
    let rounded = len.max(4).next_power_of_two();
    rounded.trailing_zeros() as usize - 2
}

fn class_capacity(class: usize) -> usize {
    4usize << class
}

fn oversize_class(capacity: usize) -> usize {
    capacity.trailing_zeros() as usize - 12
}

fn capacity_error() -> EmitError {
    EmitError::SlotCapacityExceeded {
        limit: MAX_SLOTS_PER_SCOPE,
        site: SourceSite::synthetic("page_pool", 0, 0),
    }
}
