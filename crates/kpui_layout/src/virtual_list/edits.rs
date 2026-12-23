// @author kongweiguang

//! Transactional row-edit batches and measured-height migration between rebuilt leaves.

use super::{VirtualIndex, VirtualIndexError, valid_height, validate_row_count};
use crate::virtual_list::tree::BlockTree;
use crate::{BlockSummary, RowChange, RowSource};
use kpui_types::Revision;

#[derive(Clone, Copy, Debug)]
struct RowMetric {
    height: f64,
    measured: bool,
}

impl VirtualIndex {
    /// Applies one contiguous revision batch after validating all source and edit coordinates.
    pub fn apply_changes(
        &mut self,
        base_rev: Revision,
        new_rev: Revision,
        changes: &[RowChange],
        source: &impl RowSource,
    ) -> Result<(), VirtualIndexError> {
        self.validate_change_batch(base_rev, new_rev, changes, source)?;
        let new_estimate = valid_height(source.estimated_height().0)
            .ok_or(VirtualIndexError::InvalidEstimatedHeight)?;
        let mut rows = self.snapshot_metrics();
        if new_estimate != self.estimated_height {
            for row in &mut rows {
                if !row.measured {
                    row.height = new_estimate;
                }
            }
        }
        self.apply_to_metrics(&mut rows, changes, source.row_count(), new_estimate)?;
        self.replace_metrics(&rows, new_estimate)?;
        self.synced_revision = new_rev;
        Ok(())
    }

    /// Validates revision identity, source shape, and every edit before changing the index.
    fn validate_change_batch(
        &self,
        base_rev: Revision,
        new_rev: Revision,
        changes: &[RowChange],
        source: &impl RowSource,
    ) -> Result<(), VirtualIndexError> {
        if base_rev != self.synced_revision {
            return Err(VirtualIndexError::RevisionGap {
                expected: self.synced_revision,
                actual: base_rev,
            });
        }
        if base_rev.0.checked_add(1) != Some(new_rev.0) {
            return Err(VirtualIndexError::RevisionNotAdvanced);
        }
        if source.revision() != new_rev {
            return Err(VirtualIndexError::SourceRevisionMismatch {
                expected: new_rev,
                actual: source.revision(),
            });
        }
        let target_count = source.row_count();
        validate_row_count(target_count)?;
        let mut len = self.row_count;
        for (change_index, change) in changes.iter().copied().enumerate() {
            let valid = match change {
                RowChange::Insert { at, count } => {
                    if at > len {
                        false
                    } else {
                        len = len.saturating_add(count);
                        len <= u64::from(u32::MAX)
                    }
                }
                RowChange::Remove { at, count } => {
                    let end = at.checked_add(count);
                    if end.is_some_and(|value| at <= len && value <= len) {
                        len -= count;
                        true
                    } else {
                        false
                    }
                }
                RowChange::Move { from, to, count } => {
                    let end = from.checked_add(count);
                    end.is_some_and(|value| value <= len && to <= len - count)
                }
                RowChange::Update { at, count } => at
                    .checked_add(count)
                    .is_some_and(|end| at <= len && end <= len),
                RowChange::Reset => {
                    len = target_count;
                    true
                }
            };
            if !valid {
                return Err(VirtualIndexError::ChangeOutOfBounds { change_index });
            }
        }
        if len != target_count {
            return Err(VirtualIndexError::SourceCountMismatch {
                expected: len,
                actual: target_count,
            });
        }
        Ok(())
    }

    /// Applies validated changes to transient row records, including post-removal move targets.
    fn apply_to_metrics(
        &self,
        rows: &mut Vec<RowMetric>,
        changes: &[RowChange],
        source_count: u64,
        estimate: f64,
    ) -> Result<(), VirtualIndexError> {
        for change in changes.iter().copied() {
            match change {
                RowChange::Insert { at, count } => {
                    let inserted = vec![
                        RowMetric {
                            height: estimate,
                            measured: false
                        };
                        count as usize
                    ];
                    rows.splice(at as usize..at as usize, inserted);
                }
                RowChange::Remove { at, count } => {
                    drop(rows.drain(at as usize..(at + count) as usize));
                }
                RowChange::Move { from, to, count } => {
                    let moved: Vec<_> =
                        rows.drain(from as usize..(from + count) as usize).collect();
                    rows.splice(to as usize..to as usize, moved);
                }
                RowChange::Update { at, count } => {
                    for row in &mut rows[at as usize..(at + count) as usize] {
                        *row = RowMetric {
                            height: estimate,
                            measured: false,
                        };
                    }
                }
                RowChange::Reset => {
                    rows.clear();
                    rows.resize(
                        source_count as usize,
                        RowMetric {
                            height: estimate,
                            measured: false,
                        },
                    );
                }
            }
        }
        Ok(())
    }

    /// Rebuilds packed leaves and restores up to 240 resident measurements in their new positions.
    fn replace_metrics(
        &mut self,
        rows: &[RowMetric],
        estimate: f64,
    ) -> Result<(), VirtualIndexError> {
        let mut blocks = BlockSummary::initial_for_rows(rows.len(), estimate)
            .map_err(|_| VirtualIndexError::InvalidEstimatedHeight)?;
        let mut cursor = 0usize;
        for block in &mut blocks {
            let end = cursor + usize::from(block.row_count);
            let slice = rows
                .get(cursor..end)
                .ok_or(VirtualIndexError::StructureCapacityExceeded)?;
            block.total_height = slice.iter().map(|row| row.height).sum();
            block.measured_count = slice.iter().filter(|row| row.measured).count() as u16;
            cursor = end;
        }
        let mut tree =
            BlockTree::from_blocks(&blocks).ok_or(VirtualIndexError::StructureCapacityExceeded)?;
        self.cache.clear();
        let mut block_start = 0usize;
        for block in &mut blocks {
            let count = usize::from(block.row_count);
            if block.measured_count > 0 {
                let owner =
                    u32::try_from(block_start).map_err(|_| VirtualIndexError::RowCountOverflow)?;
                let Some((page, evicted)) =
                    self.cache.acquire(owner, estimate as f32, self.width_epoch)
                else {
                    return Err(VirtualIndexError::AllOverridePagesPinned);
                };
                if evicted.is_some() {
                    return Err(VirtualIndexError::StructureCapacityExceeded);
                }
                for (offset, row) in rows[block_start..block_start + count].iter().enumerate() {
                    if row.measured
                        && self
                            .cache
                            .set_height(page, offset, row.height as f32)
                            .is_none()
                    {
                        return Err(VirtualIndexError::StructureCapacityExceeded);
                    }
                }
                block.override_page = page;
            }
            block_start += count;
        }
        let mut row_start = 0u64;
        for block in blocks.iter().copied() {
            if block.override_page != BlockSummary::NO_OVERRIDES
                && !tree.update_block(row_start, block)
            {
                return Err(VirtualIndexError::StructureCapacityExceeded);
            }
            row_start += u64::from(block.row_count);
        }
        self.tree = tree;
        self.row_count = rows.len() as u64;
        self.estimated_height = estimate;
        Ok(())
    }

    /// Snapshots resident measured heights and supplies the estimate for evicted rows.
    fn snapshot_metrics(&self) -> Vec<RowMetric> {
        let mut result = Vec::with_capacity(self.row_count as usize);
        for block in self.tree.collect_blocks() {
            for offset in 0..usize::from(block.row_count) {
                let measured = if block.override_page == BlockSummary::NO_OVERRIDES {
                    None
                } else {
                    self.cache
                        .peek_height(block.override_page, offset, self.width_epoch)
                };
                result.push(RowMetric {
                    height: measured.map_or(self.estimated_height, f64::from),
                    measured: measured.is_some(),
                });
            }
        }
        result
    }
}
