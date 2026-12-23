// @author kongweiguang

//! Safe fixed-size records and exact slab directory storage for the virtual index.

use crate::BlockSummary;
use core::mem::{align_of, size_of};

const NODE_CAPACITY: usize = 32;
const NODES_PER_CHUNK: usize = 8;
const CHUNKS_PER_DIR_PAGE: usize = 64;
const PARENT_PHYS_MASK: u32 = (1 << 27) - 1;
#[allow(
    dead_code,
    reason = "Incremental merge and split paths use this tail-compaction primitive; focused tests lock its edge repair."
)]
const CHILD_PHYS_MASK: u32 = (1 << 31) - 1;
const NO_CHILD: u32 = u32::MAX;

/// Internal branch record; its high child bit distinguishes leaf directories from branches.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct BranchSummary {
    pub(crate) total_height: f64,
    pub(crate) total_rows: u32,
    pub(crate) child_node: u32,
}

/// Four-byte reverse edge into a parent node and child slot.
#[repr(transparent)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct ParentBackref(u32);

impl ParentBackref {
    pub(crate) const ROOT: Self = Self(u32::MAX);

    /// Packs a parent physical index and its child slot into the fixed 27/5-bit layout.
    pub(crate) const fn new(parent_phys: u32, child_slot: u8) -> Self {
        Self((((child_slot as u32) & 0x1f) << 27) | (parent_phys & PARENT_PHYS_MASK))
    }

    /// Returns whether this reverse edge names the root node.
    pub(crate) const fn is_root(self) -> bool {
        self.0 == u32::MAX
    }

    /// Returns the parent physical node index.
    pub(crate) const fn parent_phys(self) -> u32 {
        self.0 & PARENT_PHYS_MASK
    }

    /// Returns the child slot in the parent node.
    pub(crate) const fn child_slot(self) -> usize {
        (self.0 >> 27) as usize
    }
}

/// Sixteen-byte safe payload used for both leaf and branch entries.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct RawEntry {
    total_height: f64,
    a: u32,
    b: u32,
}

impl RawEntry {
    /// Encodes a public leaf summary without a tag byte or padding.
    const fn from_block(value: BlockSummary) -> Self {
        Self {
            total_height: value.total_height,
            a: (value.row_count as u32) | ((value.measured_count as u32) << 16),
            b: value.override_page,
        }
    }

    /// Decodes a leaf summary from its bit-preserving packed fields.
    const fn as_block(self) -> BlockSummary {
        BlockSummary {
            total_height: self.total_height,
            row_count: self.a as u16,
            measured_count: (self.a >> 16) as u16,
            override_page: self.b,
        }
    }

    /// Encodes a branch summary with the leaf-directory tag in bit 31.
    const fn from_branch(value: BranchSummary) -> Self {
        Self {
            total_height: value.total_height,
            a: value.total_rows,
            b: value.child_node,
        }
    }

    /// Decodes a branch summary without changing any stored bits.
    const fn as_branch(self) -> BranchSummary {
        BranchSummary {
            total_height: self.total_height,
            total_rows: self.a,
            child_node: self.b,
        }
    }
}

/// Exactly 512 bytes of union-free entries; the parent edge identifies the active entry kind.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub(crate) struct Node512([RawEntry; NODE_CAPACITY]);

impl Default for Node512 {
    /// Creates an empty node whose sentinel fields terminate both safe entry scans.
    fn default() -> Self {
        Self(
            [RawEntry {
                total_height: 0.0,
                a: 0,
                b: NO_CHILD,
            }; NODE_CAPACITY],
        )
    }
}

impl Node512 {
    /// Returns the number of populated leaf or branch entries.
    pub(crate) fn entry_count(&self, is_leaf: bool) -> usize {
        self.0
            .iter()
            .take_while(|entry| {
                if is_leaf {
                    entry.a as u16 != 0
                } else {
                    entry.b != NO_CHILD
                }
            })
            .count()
    }

    /// Reads a block summary from a leaf directory node.
    pub(crate) fn block(&self, slot: usize) -> Option<BlockSummary> {
        self.0.get(slot).map(|entry| entry.as_block())
    }

    /// Writes a block summary into a leaf directory node.
    pub(crate) fn set_block(&mut self, slot: usize, value: BlockSummary) -> bool {
        let Some(entry) = self.0.get_mut(slot) else {
            return false;
        };
        *entry = RawEntry::from_block(value);
        true
    }

    /// Reads a child summary from an internal node.
    pub(crate) fn branch(&self, slot: usize) -> Option<BranchSummary> {
        self.0.get(slot).map(|entry| entry.as_branch())
    }

    /// Writes a child summary into an internal node.
    pub(crate) fn set_branch(&mut self, slot: usize, value: BranchSummary) -> bool {
        let Some(entry) = self.0.get_mut(slot) else {
            return false;
        };
        *entry = RawEntry::from_branch(value);
        true
    }

    /// Changes only the low 31 physical-index bits while preserving the child-kind tag.
    #[allow(
        dead_code,
        reason = "Incremental node deletion repairs the moved node's incoming edge through this helper."
    )]
    pub(crate) fn set_child_phys(&mut self, slot: usize, phys: u32) -> bool {
        let Some(entry) = self.0.get_mut(slot) else {
            return false;
        };
        entry.b = (entry.b & !CHILD_PHYS_MASK) | (phys & CHILD_PHYS_MASK);
        true
    }
}

/// Eight nodes and eight reverse edges in the exact 4,128-byte slab allocation.
#[repr(C, align(8))]
#[derive(Debug)]
struct SlabChunk {
    nodes: [Node512; NODES_PER_CHUNK],
    backrefs: [ParentBackref; NODES_PER_CHUNK],
}

impl SlabChunk {
    /// Initializes an empty chunk with every slot marked as a root until assigned.
    fn new() -> Self {
        Self {
            nodes: [Node512::default(); NODES_PER_CHUNK],
            backrefs: [ParentBackref::ROOT; NODES_PER_CHUNK],
        }
    }
}

type SlabDirPage = Box<[Option<Box<SlabChunk>>; CHUNKS_PER_DIR_PAGE]>;

/// Dense safe node pool with exact directory and spine lengths.
#[derive(Debug, Default)]
pub(crate) struct SlabPool {
    len: usize,
    spine: Box<[SlabDirPage]>,
    root_phys: Option<u32>,
    root_is_leaf: bool,
}

impl SlabPool {
    /// Allocates the next dense node slot, adding only the required chunk and directory page.
    pub(crate) fn alloc_node(&mut self) -> Option<u32> {
        let phys = u32::try_from(self.len).ok()?;
        if phys > PARENT_PHYS_MASK {
            return None;
        }
        let chunk_index = self.len / NODES_PER_CHUNK;
        let page_index = chunk_index / CHUNKS_PER_DIR_PAGE;
        let slot_in_page = chunk_index % CHUNKS_PER_DIR_PAGE;
        if page_index >= self.spine.len() {
            self.resize_spine(page_index + 1);
        }
        let page = self.spine.get_mut(page_index)?;
        let chunk_slot = page.get_mut(slot_in_page)?;
        if chunk_slot.is_none() {
            *chunk_slot = Some(Box::new(SlabChunk::new()));
        }
        self.len += 1;
        self.node_mut(phys).map(|node| *node = Node512::default())?;
        self.backref_mut(phys)
            .map(|backref| *backref = ParentBackref::ROOT)?;
        Some(phys)
    }

    /// Returns the current node count.
    pub(crate) const fn len(&self) -> usize {
        self.len
    }

    /// Returns a node by dense physical index.
    pub(crate) fn node(&self, phys: u32) -> Option<&Node512> {
        let index = usize::try_from(phys).ok()?;
        if index >= self.len {
            return None;
        }
        let chunk = index / NODES_PER_CHUNK;
        let page = chunk / CHUNKS_PER_DIR_PAGE;
        let in_page = chunk % CHUNKS_PER_DIR_PAGE;
        let in_chunk = index % NODES_PER_CHUNK;
        self.spine
            .get(page)?
            .get(in_page)?
            .as_ref()?
            .nodes
            .get(in_chunk)
    }

    /// Returns a mutable node by dense physical index.
    pub(crate) fn node_mut(&mut self, phys: u32) -> Option<&mut Node512> {
        let index = usize::try_from(phys).ok()?;
        if index >= self.len {
            return None;
        }
        let chunk = index / NODES_PER_CHUNK;
        let page = chunk / CHUNKS_PER_DIR_PAGE;
        let in_page = chunk % CHUNKS_PER_DIR_PAGE;
        let in_chunk = index % NODES_PER_CHUNK;
        self.spine
            .get_mut(page)?
            .get_mut(in_page)?
            .as_mut()?
            .nodes
            .get_mut(in_chunk)
    }

    /// Returns the reverse parent edge for a node.
    pub(crate) fn backref(&self, phys: u32) -> Option<ParentBackref> {
        let index = usize::try_from(phys).ok()?;
        if index >= self.len {
            return None;
        }
        let chunk = index / NODES_PER_CHUNK;
        let page = chunk / CHUNKS_PER_DIR_PAGE;
        let in_page = chunk % CHUNKS_PER_DIR_PAGE;
        let in_chunk = index % NODES_PER_CHUNK;
        self.spine
            .get(page)?
            .get(in_page)?
            .as_ref()?
            .backrefs
            .get(in_chunk)
            .copied()
    }

    /// Replaces a node's reverse parent edge.
    pub(crate) fn set_backref(&mut self, phys: u32, value: ParentBackref) -> bool {
        let Some(backref) = self.backref_mut(phys) else {
            return false;
        };
        *backref = value;
        true
    }

    /// Installs the root identity and marks its child kind for safe node decoding.
    pub(crate) fn set_root(&mut self, phys: u32, is_leaf: bool) -> bool {
        if usize::try_from(phys).map_or(true, |index| index >= self.len) {
            return false;
        }
        self.root_phys = Some(phys);
        self.root_is_leaf = is_leaf;
        self.set_backref(phys, ParentBackref::ROOT)
    }

    /// Returns the root physical index and its node kind.
    pub(crate) const fn root(&self) -> Option<(u32, bool)> {
        match self.root_phys {
            Some(phys) => Some((phys, self.root_is_leaf)),
            None => None,
        }
    }

    /// Compacts one detached node and repairs the moved node's incoming and outgoing edges.
    #[allow(
        dead_code,
        reason = "Incremental merge and split paths use four-step tail compaction; invariant tests exercise the root-move case."
    )]
    pub(crate) fn swap_compact(&mut self, dead_phys: u32) -> bool {
        let Some(dead) = usize::try_from(dead_phys).ok() else {
            return false;
        };
        if dead >= self.len || self.len == 0 {
            return false;
        }
        let last = self.len - 1;
        if dead == last {
            if self.root_phys == Some(dead_phys) {
                self.root_phys = None;
            }
        } else {
            let last_phys = last as u32;
            let Some(moved_backref) = self.backref(last_phys) else {
                return false;
            };
            let Some(moved_is_leaf) = self.kind_for(last_phys, moved_backref) else {
                return false;
            };
            let Some(moved_node) = self.node(last_phys).copied() else {
                return false;
            };
            let Some(target) = self.node_mut(dead_phys) else {
                return false;
            };
            *target = moved_node;
            if !self.set_backref(dead_phys, moved_backref) {
                return false;
            }
            if moved_backref.is_root() {
                self.root_phys = Some(dead_phys);
                self.root_is_leaf = moved_is_leaf;
            } else {
                let parent_phys = moved_backref.parent_phys();
                let child_slot = moved_backref.child_slot();
                let Some(parent) = self.node_mut(parent_phys) else {
                    return false;
                };
                if !parent.set_child_phys(child_slot, dead_phys) {
                    return false;
                }
            }
            if !moved_is_leaf {
                let Some(node) = self.node(dead_phys) else {
                    return false;
                };
                let child_count = node.entry_count(false);
                let children: Vec<u32> = (0..child_count)
                    .filter_map(|slot| {
                        node.branch(slot)
                            .map(|entry| entry.child_node & CHILD_PHYS_MASK)
                    })
                    .collect();
                for (slot, child_phys) in children.into_iter().enumerate() {
                    if !self.set_backref(child_phys, ParentBackref::new(dead_phys, slot as u8)) {
                        return false;
                    }
                }
            }
        }
        self.len -= 1;
        if self.len.is_multiple_of(NODES_PER_CHUNK) {
            self.drop_trailing_chunk();
        }
        let chunk_count = self.len.div_ceil(NODES_PER_CHUNK);
        if chunk_count.is_multiple_of(CHUNKS_PER_DIR_PAGE) {
            let page_count = chunk_count.div_ceil(CHUNKS_PER_DIR_PAGE);
            self.resize_spine(page_count);
        }
        true
    }

    /// Counts allocated chunk, directory-page, and spine backing bytes exactly.
    pub(crate) fn allocated_bytes(&self) -> usize {
        self.len.div_ceil(NODES_PER_CHUNK) * size_of::<SlabChunk>()
            + self.spine.len()
                * (size_of::<[Option<Box<SlabChunk>>; CHUNKS_PER_DIR_PAGE]>()
                    + size_of::<SlabDirPage>())
    }

    /// Returns the number of allocated slab chunks.
    pub(crate) fn chunk_count(&self) -> usize {
        self.len.div_ceil(NODES_PER_CHUNK)
    }

    /// Returns the number of allocated directory pages.
    pub(crate) fn dir_page_count(&self) -> usize {
        self.spine.len()
    }

    /// Returns a mutable reverse-edge slot by physical index.
    fn backref_mut(&mut self, phys: u32) -> Option<&mut ParentBackref> {
        let index = usize::try_from(phys).ok()?;
        if index >= self.len {
            return None;
        }
        let chunk = index / NODES_PER_CHUNK;
        let page = chunk / CHUNKS_PER_DIR_PAGE;
        let in_page = chunk % CHUNKS_PER_DIR_PAGE;
        let in_chunk = index % NODES_PER_CHUNK;
        self.spine
            .get_mut(page)?
            .get_mut(in_page)?
            .as_mut()?
            .backrefs
            .get_mut(in_chunk)
    }

    /// Resolves a node kind from the reverse edge that names it.
    #[allow(
        dead_code,
        reason = "Tail compaction resolves the moved node kind through its incoming edge."
    )]
    fn kind_for(&self, phys: u32, backref: ParentBackref) -> Option<bool> {
        if backref.is_root() {
            return (self.root_phys == Some(phys)).then_some(self.root_is_leaf);
        }
        let parent = self.node(backref.parent_phys())?;
        let branch = parent.branch(backref.child_slot())?;
        Some(branch.child_node & (1 << 31) != 0)
    }

    /// Rebuilds an exactly sized spine while preserving existing directory pages.
    fn resize_spine(&mut self, new_len: usize) {
        let old = core::mem::replace(&mut self.spine, Box::new([]));
        let mut pages = Vec::with_capacity(new_len);
        for (index, page) in old.into_iter().enumerate() {
            if index < new_len {
                pages.push(page);
            }
        }
        while pages.len() < new_len {
            pages.push(Box::new(std::array::from_fn(|_| None)));
        }
        self.spine = pages.into_boxed_slice();
    }

    /// Drops the unused final chunk after the live node count crosses an eight-node boundary.
    #[allow(
        dead_code,
        reason = "Tail compaction deterministically releases the final slab chunk at an eight-node boundary."
    )]
    fn drop_trailing_chunk(&mut self) {
        let chunk = self.len.div_ceil(NODES_PER_CHUNK);
        let page = chunk / CHUNKS_PER_DIR_PAGE;
        let in_page = chunk % CHUNKS_PER_DIR_PAGE;
        if let Some(slot) = self
            .spine
            .get_mut(page)
            .and_then(|entry| entry.get_mut(in_page))
        {
            let _ = slot.take();
        }
    }
}

const _: () = {
    assert!(size_of::<BranchSummary>() == 16);
    assert!(size_of::<ParentBackref>() == 4);
    assert!(size_of::<RawEntry>() == 16);
    assert!(size_of::<Node512>() == 512);
    assert!(align_of::<Node512>() == 8);
    assert!(size_of::<SlabChunk>() == 4_128);
    assert!(align_of::<SlabChunk>() == 8);
    assert!(size_of::<SlabDirPage>() == 8);
};
