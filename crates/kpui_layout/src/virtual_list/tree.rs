// @author kongweiguang

//! Balanced inline-directory construction, prefix navigation, and ancestor summary updates.

use super::storage::{BranchSummary, ParentBackref, SlabPool};
use crate::BlockSummary;

const NODE_CAPACITY: usize = 32;
const MIN_NODE_ENTRIES: usize = 16;
const LEAF_TAG: u32 = 1 << 31;
const PHYS_MASK: u32 = !LEAF_TAG;

/// Row and document prefix coordinates for one packed leaf summary.
#[derive(Clone, Copy, Debug)]
pub(crate) struct BlockLocation {
    pub(crate) node_phys: u32,
    pub(crate) slot: usize,
    pub(crate) row_start: u64,
    pub(crate) doc_y: f64,
    pub(crate) summary: BlockSummary,
}

#[derive(Clone, Copy, Debug)]
struct ChildRef {
    phys: u32,
    is_leaf: bool,
    total_height: f64,
    total_rows: u32,
}

/// Dynamic B+Tree whose leaf entries are existing `BlockSummary` values.
#[derive(Debug, Default)]
pub(crate) struct BlockTree {
    pool: SlabPool,
}

impl BlockTree {
    /// Builds a height-balanced tree with legal 16..=32 occupancy outside root nodes.
    pub(crate) fn from_blocks(blocks: &[BlockSummary]) -> Option<Self> {
        let mut tree = Self::default();
        if blocks.is_empty() {
            return Some(tree);
        }
        let mut children = Vec::new();
        let mut block_offset = 0usize;
        for group_size in balanced_groups(blocks.len()) {
            let phys = tree.pool.alloc_node()?;
            let end = block_offset.checked_add(group_size)?;
            let mut total_height = 0.0;
            let mut total_rows = 0u32;
            let node = tree.pool.node_mut(phys)?;
            for (slot, block) in blocks[block_offset..end].iter().copied().enumerate() {
                if !node.set_block(slot, block) {
                    return None;
                }
                total_height += block.total_height;
                total_rows = total_rows.checked_add(u32::from(block.row_count))?;
            }
            block_offset = end;
            children.push(ChildRef {
                phys,
                is_leaf: true,
                total_height,
                total_rows,
            });
        }
        while children.len() > NODE_CAPACITY {
            children = tree.make_internal_level(&children)?;
        }
        if children.len() == 1 {
            let root = children[0];
            if !tree.pool.set_root(root.phys, root.is_leaf) {
                return None;
            }
        } else {
            let root_phys = tree.pool.alloc_node()?;
            let root = tree.write_internal(root_phys, &children)?;
            if !tree.pool.set_root(root.phys, false) {
                return None;
            }
        }
        Some(tree)
    }

    /// Returns total rows summarized by the root.
    pub(crate) fn row_count(&self) -> u64 {
        self.pool
            .root()
            .and_then(|(phys, is_leaf)| self.node_summary(phys, is_leaf))
            .map_or(0, |summary| u64::from(summary.total_rows))
    }

    /// Returns total document height summarized by the root.
    pub(crate) fn total_height(&self) -> f64 {
        self.pool
            .root()
            .and_then(|(phys, is_leaf)| self.node_summary(phys, is_leaf))
            .map_or(0.0, |summary| summary.total_height)
    }

    /// Locates a row and returns the containing block plus its absolute prefix height.
    pub(crate) fn find_block_by_row(&self, row_index: u64) -> Option<BlockLocation> {
        let (mut phys, mut is_leaf) = self.pool.root()?;
        let mut row_start = 0u64;
        let mut doc_y = 0.0;
        loop {
            let node = self.pool.node(phys)?;
            if is_leaf {
                for slot in 0..node.entry_count(true) {
                    let summary = node.block(slot)?;
                    let end = row_start + u64::from(summary.row_count);
                    if row_index < end {
                        return Some(BlockLocation {
                            node_phys: phys,
                            slot,
                            row_start,
                            doc_y,
                            summary,
                        });
                    }
                    row_start = end;
                    doc_y += summary.total_height;
                }
                return None;
            }
            let mut selected = None;
            for slot in 0..node.entry_count(false) {
                let summary = node.branch(slot)?;
                let end = row_start + u64::from(summary.total_rows);
                if row_index < end {
                    selected = Some((slot, summary));
                    break;
                }
                row_start = end;
                doc_y += summary.total_height;
            }
            let (_, summary) = selected?;
            is_leaf = summary.child_node & LEAF_TAG != 0;
            phys = summary.child_node & PHYS_MASK;
        }
    }

    /// Locates the block containing an absolute document offset.
    pub(crate) fn find_block_by_offset(&self, offset: f64) -> Option<(BlockLocation, f64)> {
        let (mut phys, mut is_leaf) = self.pool.root()?;
        let mut row_start = 0u64;
        let mut doc_y = 0.0;
        let mut remaining = offset;
        loop {
            let node = self.pool.node(phys)?;
            if is_leaf {
                for slot in 0..node.entry_count(true) {
                    let summary = node.block(slot)?;
                    if remaining < summary.total_height {
                        return Some((
                            BlockLocation {
                                node_phys: phys,
                                slot,
                                row_start,
                                doc_y,
                                summary,
                            },
                            remaining,
                        ));
                    }
                    remaining -= summary.total_height;
                    doc_y += summary.total_height;
                    row_start += u64::from(summary.row_count);
                }
                return None;
            }
            let mut selected = None;
            for slot in 0..node.entry_count(false) {
                let summary = node.branch(slot)?;
                if remaining < summary.total_height {
                    selected = Some(summary);
                    break;
                }
                remaining -= summary.total_height;
                doc_y += summary.total_height;
                row_start += u64::from(summary.total_rows);
            }
            let summary = selected?;
            is_leaf = summary.child_node & LEAF_TAG != 0;
            phys = summary.child_node & PHYS_MASK;
        }
    }

    /// Updates a block summary and propagates height and row deltas through its ancestors.
    pub(crate) fn update_block(&mut self, row_start: u64, value: BlockSummary) -> bool {
        let Some(location) = self.find_block_by_row(row_start) else {
            return false;
        };
        if location.row_start != row_start {
            return false;
        }
        let height_delta = value.total_height - location.summary.total_height;
        let row_delta = i64::from(value.row_count) - i64::from(location.summary.row_count);
        let Some(leaf) = self.pool.node_mut(location.node_phys) else {
            return false;
        };
        if !leaf.set_block(location.slot, value) {
            return false;
        }
        let mut child_phys = location.node_phys;
        loop {
            let Some(backref) = self.pool.backref(child_phys) else {
                return false;
            };
            if backref.is_root() {
                return true;
            }
            let parent_phys = backref.parent_phys();
            let slot = backref.child_slot();
            let Some(parent) = self.pool.node_mut(parent_phys) else {
                return false;
            };
            let Some(mut branch) = parent.branch(slot) else {
                return false;
            };
            branch.total_height += height_delta;
            if row_delta.is_negative() {
                branch.total_rows -= row_delta.unsigned_abs() as u32;
            } else {
                branch.total_rows += row_delta as u32;
            }
            if !parent.set_branch(slot, branch) {
                return false;
            }
            child_phys = parent_phys;
        }
    }

    /// Copies packed block summaries in logical row order for a splice or width reset.
    pub(crate) fn collect_blocks(&self) -> Vec<BlockSummary> {
        let mut blocks = Vec::new();
        if let Some((root, is_leaf)) = self.pool.root() {
            self.collect_from(root, is_leaf, &mut blocks);
        }
        blocks
    }

    /// Returns the number of non-empty summary records for exact budget reporting.
    pub(crate) fn occupied_summary_count(&self) -> usize {
        let mut count = 0;
        if let Some((root, is_leaf)) = self.pool.root() {
            self.count_summaries(root, is_leaf, &mut count);
        }
        count
    }

    /// Returns the live node and allocated slab shape for exact budget reporting.
    pub(crate) fn storage_stats(&self) -> (usize, usize, usize, usize) {
        (
            self.pool.len(),
            self.pool.chunk_count(),
            self.pool.dir_page_count(),
            self.pool.allocated_bytes(),
        )
    }

    /// Builds one internal level and writes all child reverse edges.
    fn make_internal_level(&mut self, children: &[ChildRef]) -> Option<Vec<ChildRef>> {
        let mut result = Vec::new();
        let mut offset = 0usize;
        for group_size in balanced_groups(children.len()) {
            let phys = self.pool.alloc_node()?;
            let end = offset.checked_add(group_size)?;
            result.push(self.write_internal(phys, &children[offset..end])?);
            offset = end;
        }
        Some(result)
    }

    /// Writes one internal node and returns its aggregate summary.
    fn write_internal(&mut self, phys: u32, children: &[ChildRef]) -> Option<ChildRef> {
        let mut total_height = 0.0;
        let mut total_rows = 0u32;
        {
            let node = self.pool.node_mut(phys)?;
            for (slot, child) in children.iter().copied().enumerate() {
                let child_node = child.phys | if child.is_leaf { LEAF_TAG } else { 0 };
                if !node.set_branch(
                    slot,
                    BranchSummary {
                        total_height: child.total_height,
                        total_rows: child.total_rows,
                        child_node,
                    },
                ) {
                    return None;
                }
                total_height += child.total_height;
                total_rows = total_rows.checked_add(child.total_rows)?;
            }
        }
        for (slot, child) in children.iter().copied().enumerate() {
            if !self
                .pool
                .set_backref(child.phys, ParentBackref::new(phys, slot as u8))
            {
                return None;
            }
        }
        Some(ChildRef {
            phys,
            is_leaf: false,
            total_height,
            total_rows,
        })
    }

    /// Returns a summary for either a leaf directory or an internal node.
    fn node_summary(&self, phys: u32, is_leaf: bool) -> Option<BranchSummary> {
        let node = self.pool.node(phys)?;
        let count = node.entry_count(is_leaf);
        let mut result = BranchSummary::default();
        for slot in 0..count {
            if is_leaf {
                let block = node.block(slot)?;
                result.total_height += block.total_height;
                result.total_rows += u32::from(block.row_count);
            } else {
                let branch = node.branch(slot)?;
                result.total_height += branch.total_height;
                result.total_rows += branch.total_rows;
            }
        }
        Some(result)
    }

    /// Appends all leaf summaries below a node in logical order.
    fn collect_from(&self, phys: u32, is_leaf: bool, out: &mut Vec<BlockSummary>) {
        let Some(node) = self.pool.node(phys) else {
            return;
        };
        let count = node.entry_count(is_leaf);
        if is_leaf {
            for slot in 0..count {
                if let Some(block) = node.block(slot) {
                    out.push(block);
                }
            }
        } else {
            for slot in 0..count {
                if let Some(branch) = node.branch(slot) {
                    self.collect_from(
                        branch.child_node & PHYS_MASK,
                        branch.child_node & LEAF_TAG != 0,
                        out,
                    );
                }
            }
        }
    }

    /// Counts leaf and branch summary records, including the records at every tree level.
    fn count_summaries(&self, phys: u32, is_leaf: bool, out: &mut usize) {
        let Some(node) = self.pool.node(phys) else {
            return;
        };
        let count = node.entry_count(is_leaf);
        *out += count;
        if !is_leaf {
            for slot in 0..count {
                if let Some(branch) = node.branch(slot) {
                    self.count_summaries(
                        branch.child_node & PHYS_MASK,
                        branch.child_node & LEAF_TAG != 0,
                        out,
                    );
                }
            }
        }
    }
}

/// Splits an entry count into balanced groups that satisfy the non-root occupancy floor.
fn balanced_groups(total: usize) -> Vec<usize> {
    if total == 0 {
        return Vec::new();
    }
    if total <= NODE_CAPACITY {
        return vec![total];
    }
    let group_count = total.div_ceil(NODE_CAPACITY);
    let small = total / group_count;
    if small < MIN_NODE_ENTRIES {
        return Vec::new();
    }
    let larger_count = total % group_count;
    let mut result = Vec::with_capacity(group_count);
    for group in 0..group_count {
        result.push(small + usize::from(group < larger_count));
    }
    result
}
