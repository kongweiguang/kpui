// @author kongweiguang

//! Measured-height updates, LRU eviction accounting, and scroll-anchor compensation.

use super::{ScrollAnchor, VirtualIndex, VirtualIndexError, valid_height};
use crate::BlockSummary;
use kpui_types::DocPx;

impl VirtualIndex {
    /// Writes a measured height and lets non-visible LRU pages be reclaimed.
    pub fn set_measured_height(
        &mut self,
        row_index: u64,
        height: DocPx,
    ) -> Result<(), VirtualIndexError> {
        self.set_measured_height_inner(row_index, height, None)
    }

    /// Writes a measured height while compensating the viewport for changes before its anchor.
    pub fn set_measured_height_with_anchor(
        &mut self,
        row_index: u64,
        height: DocPx,
        anchor: &mut ScrollAnchor,
    ) -> Result<(), VirtualIndexError> {
        self.set_measured_height_inner(row_index, height, Some(anchor))
    }

    /// Reads one measured value or falls back to the index-wide estimated row height.
    pub(super) fn height_in_block(&self, block: BlockSummary, offset: usize) -> Option<f64> {
        if offset >= usize::from(block.row_count) {
            return None;
        }
        if block.override_page == BlockSummary::NO_OVERRIDES {
            return Some(self.estimated_height);
        }
        Some(
            self.cache
                .peek_height(block.override_page, offset, self.width_epoch)
                .map_or(self.estimated_height, f64::from),
        )
    }

    /// Applies one measurement and performs atomic summary, LRU, and anchor accounting.
    fn set_measured_height_inner(
        &mut self,
        row_index: u64,
        height: DocPx,
        mut anchor: Option<&mut ScrollAnchor>,
    ) -> Result<(), VirtualIndexError> {
        let measured =
            valid_height(height.0).ok_or(VirtualIndexError::InvalidMeasuredHeight)? as f32;
        if row_index >= self.row_count {
            return Err(VirtualIndexError::RowOutOfBounds(row_index));
        }
        let mut location = self
            .tree
            .find_block_by_row(row_index)
            .ok_or(VirtualIndexError::RowOutOfBounds(row_index))?;
        let row_offset = (row_index - location.row_start) as usize;
        let old_height = self
            .height_in_block(location.summary, row_offset)
            .ok_or(VirtualIndexError::RowOutOfBounds(row_index))?;
        let mut page_id = location.summary.override_page;
        if page_id == BlockSummary::NO_OVERRIDES {
            let owner = u32::try_from(location.row_start)
                .map_err(|_| VirtualIndexError::RowCountOverflow)?;
            let base = self.estimated_height as f32;
            let Some((allocated, evicted)) = self.cache.acquire(owner, base, self.width_epoch)
            else {
                return Err(VirtualIndexError::AllOverridePagesPinned);
            };
            if let Some(evicted_owner) = evicted {
                self.apply_eviction(evicted_owner, &mut anchor)?;
            }
            page_id = allocated;
            location.summary.override_page = page_id;
        }
        let Some(previous) = self.cache.set_height(page_id, row_offset, measured) else {
            return Err(VirtualIndexError::StructureCapacityExceeded);
        };
        let old_page_height = previous.map_or(self.estimated_height, f64::from);
        let delta = f64::from(measured) - old_page_height;
        location.summary.total_height += delta;
        location.summary.measured_count = self
            .cache
            .measured_count(page_id)
            .ok_or(VirtualIndexError::StructureCapacityExceeded)?;
        if !self.tree.update_block(location.row_start, location.summary) {
            return Err(VirtualIndexError::StructureCapacityExceeded);
        }
        if let Some(value) = anchor
            && row_index < value.row_index
        {
            value.compensate_prefix(f64::from(measured) - old_height);
        }
        Ok(())
    }

    /// Resets an evicted block and propagates its height delta before reusing its page.
    fn apply_eviction(
        &mut self,
        owner: u32,
        anchor: &mut Option<&mut ScrollAnchor>,
    ) -> Result<(), VirtualIndexError> {
        let location = self
            .tree
            .find_block_by_row(u64::from(owner))
            .ok_or(VirtualIndexError::StructureCapacityExceeded)?;
        if location.row_start != u64::from(owner) {
            return Err(VirtualIndexError::StructureCapacityExceeded);
        }
        let old_total = location.summary.total_height;
        let new_total = f64::from(location.summary.row_count) * self.estimated_height;
        let delta = new_total - old_total;
        let mut summary = location.summary;
        summary.total_height = new_total;
        summary.measured_count = 0;
        summary.override_page = BlockSummary::NO_OVERRIDES;
        if !self.tree.update_block(location.row_start, summary) {
            return Err(VirtualIndexError::StructureCapacityExceeded);
        }
        let block_end = location.row_start + u64::from(summary.row_count);
        if let Some(value) = anchor.as_mut()
            && block_end <= value.row_index
        {
            value.compensate_prefix(delta);
        }
        Ok(())
    }
}
