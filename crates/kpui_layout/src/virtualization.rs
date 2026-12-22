// @author kongweiguang

//! Million-row variable-height virtual list `61 KiB` compact initial leaf summary `BlockSummary`, `RowSource` data-source contract, and post-removal coordinate delta edits `RowChange`.

use crate::LayoutError;
use kpui_types::{DocPx, Revision, RowKey};

/// Sparse leaf-block summary for million-row variable-height virtual lists (up to 256 rows per block, strictly 16 bytes).
///
/// Design constraint: 1,000,000 rows need only `3,907` initial compact leaf blocks
/// (`62,512 Bytes <= 62 KiB`); unvisited blocks keep `override_page == NO_OVERRIDES` with zero
/// extra heap allocation.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BlockSummary {
    pub total_height: f64,
    pub row_count: u16,
    pub measured_count: u16,
    pub override_page: u32,
}

impl BlockSummary {
    /// Minimum row occupancy for non-root sparse leaf blocks (satisfies the `B+Tree` half-full invariant `128..=256`).
    pub const MIN_ROWS_PER_BLOCK: usize = 128;
    /// Maximum row capacity of a single sparse block.
    pub const ROWS_PER_BLOCK: usize = 256;
    /// Sentinel index indicating no measured-height override page is allocated.
    pub const NO_OVERRIDES: u32 = u32::MAX;

    /// Creates an initial summary where every row uses the estimated height (caller must validate finiteness).
    #[inline]
    #[must_use]
    pub const fn unmeasured(row_count: u16, estimated_row_height: f64) -> Self {
        Self {
            total_height: (row_count as f64) * estimated_row_height,
            row_count,
            measured_count: 0,
            override_page: Self::NO_OVERRIDES,
        }
    }

    /// Builds the initial compact leaf-summary array for `total_rows` satisfying the `B+Tree` minimum leaf occupancy (`128..=256` rows per leaf for multi-leaf trees).
    ///
    /// Design rationale (fixes `P1-01`): when `total_rows > 256` and the trailing remainder `rem`
    /// falls in `1..128` (e.g., `257` rows, or `1,000,000` rows with `rem = 64`), splitting out
    /// `[256, rem]` violates the `128` minimum occupancy floor on the last leaf. Splitting the final
    /// `256 + rem` rows evenly as `[(256 + rem).div_ceil(2), (256 + rem) / 2]` keeps the total leaf
    /// count unchanged (`3,907` blocks = `62,512 B` for 1M rows) while guaranteeing every leaf holds
    /// `128..=256` rows.
    pub fn initial_for_rows(
        total_rows: usize,
        estimated_row_height: f64,
    ) -> Result<Vec<Self>, LayoutError> {
        if !estimated_row_height.is_finite() || estimated_row_height < 0.0 {
            return Err(LayoutError::InvalidEstimatedHeight);
        }
        if total_rows == 0 {
            return Ok(Vec::new());
        }
        if total_rows <= Self::ROWS_PER_BLOCK {
            return Ok(vec![Self::unmeasured(
                total_rows as u16,
                estimated_row_height,
            )]);
        }
        let block_count = total_rows.div_ceil(Self::ROWS_PER_BLOCK);
        let mut blocks = Vec::with_capacity(block_count);
        let full_blocks = total_rows / Self::ROWS_PER_BLOCK;
        let rem = total_rows % Self::ROWS_PER_BLOCK;

        if rem == 0 {
            for _ in 0..full_blocks {
                blocks.push(Self::unmeasured(
                    Self::ROWS_PER_BLOCK as u16,
                    estimated_row_height,
                ));
            }
        } else if rem >= Self::MIN_ROWS_PER_BLOCK {
            for _ in 0..full_blocks {
                blocks.push(Self::unmeasured(
                    Self::ROWS_PER_BLOCK as u16,
                    estimated_row_height,
                ));
            }
            blocks.push(Self::unmeasured(rem as u16, estimated_row_height));
        } else {
            for _ in 0..(full_blocks - 1) {
                blocks.push(Self::unmeasured(
                    Self::ROWS_PER_BLOCK as u16,
                    estimated_row_height,
                ));
            }
            let tail = Self::ROWS_PER_BLOCK + rem;
            let a = tail.div_ceil(2);
            let b = tail / 2;
            blocks.push(Self::unmeasured(a as u16, estimated_row_height));
            blocks.push(Self::unmeasured(b as u16, estimated_row_height));
        }
        Ok(blocks)
    }
}

/// Data-model helper trait for million-row virtual collections (provides stable non-zero `RowKey` and bidirectional index lookup).
pub trait RowSource {
    /// Monotonic revision of the data source.
    fn revision(&self) -> Revision;
    /// Current logical count of visible rows.
    fn row_count(&self) -> u64;
    /// Looks up the persistent domain `RowKey` at logical row `index`.
    fn key_at(&self, index: u64) -> Option<RowKey>;
    /// Reverse-maps a persistent `RowKey` to its current logical row index (used for anchor stability across reorders).
    fn index_of(&self, key: RowKey) -> Option<u64>;
    /// Default estimated logical height for unmeasured rows.
    fn estimated_height(&self) -> DocPx;
}

/// Structured incremental edit notification for virtual collections (drives `B+Tree` block split, merge, and measured-height migration).
#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RowChange {
    /// Inserts `count` rows at row index `at`.
    Insert { at: u64, count: u64 },
    /// Removes `count` rows starting at row index `at`.
    Remove { at: u64, count: u64 },
    /// Detaches `[from, from + count)` and reinserts it at the **post-removal** target coordinate `to` (`0 <= to <= row_count - count`).
    Move { from: u64, to: u64, count: u64 },
    /// Content in `[at, at + count)` changed; re-measure row heights when visible.
    Update { at: u64, count: u64 },
    /// Filter change or full reset; advance revision and rebuild estimated blocks.
    Reset,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn million_row_and_257_row_initial_summaries_respect_128_min_occupancy_within_62_kib() {
        assert_eq!(
            BlockSummary::initial_for_rows(100, -1.0),
            Err(LayoutError::InvalidEstimatedHeight)
        );
        assert_eq!(
            BlockSummary::initial_for_rows(100, f64::NAN),
            Err(LayoutError::InvalidEstimatedHeight)
        );

        let two_five_seven = BlockSummary::initial_for_rows(257, 24.0).unwrap();
        assert_eq!(
            two_five_seven
                .iter()
                .map(|b| b.row_count)
                .collect::<Vec<_>>(),
            vec![129, 128]
        );

        let blocks = BlockSummary::initial_for_rows(1_000_000, 24.0).unwrap();
        let bytes = blocks.len() * size_of::<BlockSummary>();
        assert_eq!(blocks.len(), 3907);
        assert_eq!(blocks[3905].row_count, 160);
        assert_eq!(blocks[3906].row_count, 160);
        assert!(
            blocks
                .iter()
                .all(|b| (128..=256).contains(&usize::from(b.row_count)))
        );
        assert!(bytes <= 63 * 1024);
    }
}
