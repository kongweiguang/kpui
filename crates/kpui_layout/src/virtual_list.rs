// @author kongweiguang

//! Million-row dynamic B+Tree index, measured-height pages, and stable scroll anchors.

mod edits;
mod measurements;
mod override_cache;
mod storage;
mod tree;

#[cfg(test)]
mod tests;

use crate::virtual_list::override_cache::{MAX_OVERRIDE_PAGES, OverrideCache};
use crate::virtual_list::tree::BlockTree;
use crate::{BlockSummary, RowSource};
use core::fmt;
use core::mem::size_of;
use kpui_types::{DocPx, Revision, RowKey};
use std::ops::Range;

/// A persistent row anchor and its document/viewport coordinate relationship.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ScrollAnchor {
    row_index: u64,
    row_key: Option<RowKey>,
    offset_in_row: DocPx,
    viewport_scroll_top: DocPx,
}

impl ScrollAnchor {
    /// Creates an anchor from a stable row identity and its local scroll position.
    pub const fn new(
        row_index: u64,
        row_key: Option<RowKey>,
        offset_in_row: DocPx,
        viewport_scroll_top: DocPx,
    ) -> Self {
        Self {
            row_index,
            row_key,
            offset_in_row,
            viewport_scroll_top,
        }
    }

    /// Returns the current logical row index of the anchor.
    pub const fn row_index(&self) -> u64 {
        self.row_index
    }

    /// Returns the persistent key when the source supplies one.
    pub const fn row_key(&self) -> Option<RowKey> {
        self.row_key
    }

    /// Returns the document offset from the top of the anchored row.
    pub const fn offset_in_row(&self) -> DocPx {
        self.offset_in_row
    }

    /// Returns the absolute document coordinate at the viewport's top edge.
    pub const fn viewport_scroll_top(&self) -> DocPx {
        self.viewport_scroll_top
    }

    /// Applies a prefix-height change so the anchored row remains stationary on screen.
    pub(crate) fn compensate_prefix(&mut self, delta: f64) {
        self.viewport_scroll_top.0 += delta;
    }
}

/// Explicit index failures; splice validation errors carry the stable `KUI023` mapping.
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq)]
pub enum VirtualIndexError {
    InvalidEstimatedHeight,
    InvalidMeasuredHeight,
    RowOutOfBounds(u64),
    RowCountOverflow,
    StructureCapacityExceeded,
    RevisionGap {
        expected: Revision,
        actual: Revision,
    },
    RevisionNotAdvanced,
    ChangeOutOfBounds {
        change_index: usize,
    },
    SourceRevisionMismatch {
        expected: Revision,
        actual: Revision,
    },
    SourceCountMismatch {
        expected: u64,
        actual: u64,
    },
    AllOverridePagesPinned,
}

impl VirtualIndexError {
    /// Returns the diagnostic code associated with this structured failure.
    pub const fn diagnostic_code(&self) -> &'static str {
        match self {
            Self::RevisionGap { .. }
            | Self::RevisionNotAdvanced
            | Self::ChangeOutOfBounds { .. }
            | Self::SourceRevisionMismatch { .. }
            | Self::SourceCountMismatch { .. } => "KUI023",
            _ => "KUI002",
        }
    }
}

impl fmt::Display for VirtualIndexError {
    /// Keeps index failures useful at the caller boundary without adding a dependency.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidEstimatedHeight => write!(f, "estimated row height is invalid"),
            Self::InvalidMeasuredHeight => write!(f, "measured row height is invalid"),
            Self::RowOutOfBounds(row) => write!(f, "row {row} is outside the virtual index"),
            Self::RowCountOverflow => write!(f, "virtual row count exceeds the 32-bit tree domain"),
            Self::StructureCapacityExceeded => {
                write!(f, "virtual index structure capacity was exceeded")
            }
            Self::RevisionGap { expected, actual } => write!(
                f,
                "revision gap: expected {}, received {}",
                expected.0, actual.0
            ),
            Self::RevisionNotAdvanced => write!(f, "new revision must advance exactly once"),
            Self::ChangeOutOfBounds { change_index } => {
                write!(f, "row change {change_index} has an invalid range")
            }
            Self::SourceRevisionMismatch { expected, actual } => write!(
                f,
                "source revision mismatch: expected {}, received {}",
                expected.0, actual.0
            ),
            Self::SourceCountMismatch { expected, actual } => write!(
                f,
                "source row count mismatch: expected {expected}, received {actual}"
            ),
            Self::AllOverridePagesPinned => write!(f, "all measured-height pages are pinned"),
        }
    }
}

impl core::error::Error for VirtualIndexError {}

/// Exact live record and backing allocation counts for a `VirtualIndex`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct VirtualIndexStats {
    row_count: u64,
    block_count: usize,
    node_count: usize,
    slab_chunk_count: usize,
    dir_page_count: usize,
    leaf_summary_bytes: usize,
    occupied_summary_bytes: usize,
    allocated_heap_bytes: usize,
    override_page_count: usize,
    override_cache_bytes: usize,
}

impl VirtualIndexStats {
    /// Returns the number of indexed rows.
    pub const fn row_count(self) -> u64 {
        self.row_count
    }
    /// Returns the number of packed row-block summaries.
    pub const fn block_count(self) -> usize {
        self.block_count
    }
    /// Returns the number of live 512-byte tree nodes.
    pub const fn node_count(self) -> usize {
        self.node_count
    }
    /// Returns the number of 4,128-byte slab chunks.
    pub const fn slab_chunk_count(self) -> usize {
        self.slab_chunk_count
    }
    /// Returns the number of 512-byte directory pages.
    pub const fn dir_page_count(self) -> usize {
        self.dir_page_count
    }
    /// Returns the bytes occupied by leaf `BlockSummary` records.
    pub const fn leaf_summary_bytes(self) -> usize {
        self.leaf_summary_bytes
    }
    /// Returns the bytes occupied by all live leaf and branch records.
    pub const fn occupied_summary_bytes(self) -> usize {
        self.occupied_summary_bytes
    }
    /// Returns exact tree backing bytes, including slab pages and spine handles.
    pub const fn allocated_heap_bytes(self) -> usize {
        self.allocated_heap_bytes
    }
    /// Returns the number of active measured-height pages.
    pub const fn override_page_count(self) -> usize {
        self.override_page_count
    }
    /// Returns the fixed page and LRU-link backing bytes.
    pub const fn override_cache_bytes(self) -> usize {
        self.override_cache_bytes
    }
}

/// Dynamic row summaries plus a bounded cache for exact measured heights.
#[derive(Debug)]
pub struct VirtualIndex {
    tree: BlockTree,
    cache: OverrideCache,
    row_count: u64,
    estimated_height: f64,
    width_epoch: u32,
    synced_revision: Revision,
}

impl VirtualIndex {
    /// Creates a balanced index with the frozen row occupancy policy.
    pub fn new(total_rows: u64, estimated_height: DocPx) -> Result<Self, VirtualIndexError> {
        Self::with_revision(total_rows, estimated_height, Revision(0))
    }

    /// Creates an index and records the source revision used by the first splice batch.
    pub fn with_revision(
        total_rows: u64,
        estimated_height: DocPx,
        revision: Revision,
    ) -> Result<Self, VirtualIndexError> {
        validate_row_count(total_rows)?;
        let estimate =
            valid_height(estimated_height.0).ok_or(VirtualIndexError::InvalidEstimatedHeight)?;
        let blocks = BlockSummary::initial_for_rows(total_rows as usize, estimate)
            .map_err(|_| VirtualIndexError::InvalidEstimatedHeight)?;
        let tree =
            BlockTree::from_blocks(&blocks).ok_or(VirtualIndexError::StructureCapacityExceeded)?;
        Ok(Self {
            tree,
            cache: OverrideCache::default(),
            row_count: total_rows,
            estimated_height: estimate,
            width_epoch: 1,
            synced_revision: revision,
        })
    }

    /// Returns the number of logical rows.
    pub const fn row_count(&self) -> u64 {
        self.row_count
    }

    /// Returns the accumulated document height without narrowing to viewport pixels.
    pub fn total_height(&self) -> DocPx {
        DocPx(self.tree.total_height())
    }

    /// Returns the absolute document y coordinate at a row boundary.
    pub fn doc_y_of_row(&self, row_index: u64) -> Option<DocPx> {
        if row_index > self.row_count {
            return None;
        }
        if row_index == self.row_count {
            return Some(self.total_height());
        }
        let location = self.tree.find_block_by_row(row_index)?;
        let offset = usize::try_from(row_index - location.row_start).ok()?;
        let mut y = location.doc_y;
        for row in 0..offset {
            y += self.height_in_block(location.summary, row)?;
        }
        Some(DocPx(y))
    }

    /// Finds a row at a document offset and returns its row index plus local offset.
    pub fn row_at_offset(&self, offset: DocPx) -> Option<(u64, DocPx)> {
        if self.row_count == 0 || !offset.0.is_finite() || offset.0 < 0.0 {
            return None;
        }
        if self.tree.total_height() == 0.0 {
            return Some((0, DocPx(0.0)));
        }
        if offset.0 >= self.tree.total_height() {
            return None;
        }
        let (location, mut within) = self.tree.find_block_by_offset(offset.0)?;
        for row_offset in 0..usize::from(location.summary.row_count) {
            let height = self.height_in_block(location.summary, row_offset)?;
            if height > 0.0 && within < height {
                return Some((location.row_start + row_offset as u64, DocPx(within)));
            }
            within -= height;
        }
        None
    }

    /// Returns one row's measured or estimated logical height.
    pub fn row_height(&self, row_index: u64) -> Option<DocPx> {
        if row_index >= self.row_count {
            return None;
        }
        let location = self.tree.find_block_by_row(row_index)?;
        let offset = usize::try_from(row_index - location.row_start).ok()?;
        self.height_in_block(location.summary, offset).map(DocPx)
    }

    /// Pins pages covering a logical row interval until the next pin-set update.
    pub fn pin_visible_leaves(&mut self, rows: Range<u64>) -> usize {
        let start = rows.start.min(self.row_count);
        let end = rows.end.min(self.row_count).max(start);
        let mut pages = Vec::new();
        let mut row = start;
        while row < end {
            let Some(location) = self.tree.find_block_by_row(row) else {
                break;
            };
            if location.summary.override_page != BlockSummary::NO_OVERRIDES {
                pages.push(location.summary.override_page);
            }
            row = location.row_start + u64::from(location.summary.row_count);
        }
        pages.sort_unstable();
        pages.dedup();
        let count = pages.len();
        self.cache.pin_pages(pages);
        count
    }

    /// Advances the width epoch and invalidates all measured rows without scanning row payloads.
    pub fn on_width_changed(&mut self) -> Result<(), VirtualIndexError> {
        self.width_epoch = self.width_epoch.checked_add(1).unwrap_or(1);
        let mut blocks = self.tree.collect_blocks();
        for block in &mut blocks {
            block.total_height = f64::from(block.row_count) * self.estimated_height;
            block.measured_count = 0;
            block.override_page = BlockSummary::NO_OVERRIDES;
        }
        self.tree =
            BlockTree::from_blocks(&blocks).ok_or(VirtualIndexError::StructureCapacityExceeded)?;
        self.cache.clear();
        Ok(())
    }

    /// Rebuilds the index from a source after a rejected change batch.
    pub fn reset_from_source(&mut self, source: &impl RowSource) -> Result<(), VirtualIndexError> {
        let replacement = Self::with_revision(
            source.row_count(),
            source.estimated_height(),
            source.revision(),
        )?;
        *self = replacement;
        Ok(())
    }

    /// Returns exact occupied and allocated byte counts for the tree and fixed override pool.
    pub fn stats(&self) -> VirtualIndexStats {
        let blocks = self.tree.collect_blocks();
        let (node_count, slab_chunk_count, dir_page_count, allocated_heap_bytes) =
            self.tree.storage_stats();
        VirtualIndexStats {
            row_count: self.tree.row_count(),
            block_count: blocks.len(),
            node_count,
            slab_chunk_count,
            dir_page_count,
            leaf_summary_bytes: blocks.len() * size_of::<BlockSummary>(),
            occupied_summary_bytes: self.tree.occupied_summary_count() * size_of::<BlockSummary>(),
            allocated_heap_bytes,
            override_page_count: self.cache.active_pages(),
            override_cache_bytes: OverrideCache::allocated_bytes(),
        }
    }

    /// Returns block occupancies for focused balancing tests and diagnostics.
    pub fn block_row_counts(&self) -> Vec<u16> {
        self.tree
            .collect_blocks()
            .into_iter()
            .map(|block| block.row_count)
            .collect()
    }

    /// Returns the revision synchronized with the index.
    pub const fn synced_revision(&self) -> Revision {
        self.synced_revision
    }
}

/// Validates the finite non-negative row-height domain and f32 cache representability.
fn valid_height(value: f64) -> Option<f64> {
    (value.is_finite() && value >= 0.0 && value <= f64::from(f32::MAX)).then_some(value)
}

/// Rejects counts outside the 32-bit aggregate domain frozen by `BranchSummary`.
fn validate_row_count(count: u64) -> Result<(), VirtualIndexError> {
    if count <= u64::from(u32::MAX) {
        Ok(())
    } else {
        Err(VirtualIndexError::RowCountOverflow)
    }
}

const _: () = {
    assert!(MAX_OVERRIDE_PAGES == 240);
};
