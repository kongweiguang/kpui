// @author kongweiguang

//! Data-table construction, sorting transactions, resizing, and bounded viewport queries.

use std::collections::{HashMap, HashSet};

use kpui_layout::{RowChange, RowSource, ScrollAnchor, snapping::snap_partition_edges};
use kpui_types::{DevicePx, DocPx, Px, Revision, RowKey, ScaleFactor};

use super::{
    ColumnSpec, DataTableModel, DataTableRow, SortDirection, SortSpec, TableSource,
    VisibleTableRow, VisibleTableSlice,
};
use crate::tree::DataError;

impl<R: DataTableRow> DataTableModel<R> {
    /// Validates row identities and column layout, then builds the initial virtual index.
    pub fn new(
        rows: Vec<R>,
        columns: Vec<ColumnSpec>,
        estimated_row_height: DocPx,
        sticky_header_height: Px,
    ) -> Result<Self, DataError> {
        Self::validate_table_inputs(
            &columns,
            estimated_row_height,
            sticky_header_height,
            rows.len(),
        )?;
        let order: Vec<_> = (0..rows.len()).collect();
        let display_positions = Self::build_display_positions(&rows, &order)?;
        let index = kpui_layout::VirtualIndex::with_revision(
            rows.len() as u64,
            estimated_row_height,
            Revision::ZERO,
        )?;
        let frozen_column_count = columns.iter().take_while(|column| column.frozen).count();
        Ok(Self {
            rows,
            order,
            display_positions,
            columns,
            frozen_column_count,
            sticky_header_height,
            estimated_row_height,
            revision: Revision::ZERO,
            index,
            sort: None,
        })
    }

    /// Returns the row count in the current display order.
    #[must_use]
    pub fn row_count(&self) -> u64 {
        self.order.len() as u64
    }

    /// Returns the virtual index owned by this model.
    #[must_use]
    pub const fn virtual_index(&self) -> &kpui_layout::VirtualIndex {
        &self.index
    }

    /// Returns the configured sticky header height.
    #[must_use]
    pub const fn sticky_header_height(&self) -> Px {
        self.sticky_header_height
    }

    /// Returns the count of leading frozen columns.
    #[must_use]
    pub const fn frozen_column_count(&self) -> usize {
        self.frozen_column_count
    }

    /// Returns the leading frozen-column slice.
    #[must_use]
    pub fn frozen_columns(&self) -> &[ColumnSpec] {
        self.columns.get(..self.frozen_column_count).unwrap_or(&[])
    }

    /// Returns all column definitions in display order.
    #[must_use]
    pub fn columns(&self) -> &[ColumnSpec] {
        &self.columns
    }

    /// Returns the current sort specification.
    #[must_use]
    pub const fn sort(&self) -> Option<SortSpec> {
        self.sort
    }

    /// Returns a row by its current display index.
    #[must_use]
    pub fn row_at(&self, display_index: u64) -> Option<&R> {
        let position = usize::try_from(display_index).ok()?;
        self.order.get(position).and_then(|row| self.rows.get(*row))
    }

    /// Returns a row by persistent key through the display-position map.
    #[must_use]
    pub fn row_for_key(&self, key: RowKey) -> Option<&R> {
        self.row_at(*self.display_positions.get(&key)?)
    }

    /// Clamps one interactive resize to its configured interval and rejects non-finite input.
    pub fn resize_column(&mut self, index: usize, new_width: Px) -> Result<Px, DataError> {
        if !new_width.0.is_finite() {
            return Err(DataError::InvalidColumnWidth);
        }
        let column = self
            .columns
            .get_mut(index)
            .ok_or(DataError::UnknownColumn(index as u32))?;
        column.width.0 = new_width.0.clamp(column.min_width.0, column.max_width.0);
        Ok(column.width)
    }

    /// Snaps all column boundaries in one shared cumulative partition operation.
    pub fn column_edges(&self, scale: ScaleFactor, start: Px) -> Result<Vec<DevicePx>, DataError> {
        let spans: Vec<_> = self.columns.iter().map(|column| column.width).collect();
        let mut edges = Vec::with_capacity(spans.len().saturating_add(1));
        snap_partition_edges(scale, start, &spans, &mut edges)?;
        Ok(edges)
    }

    /// Stable-sorts by one row-provided key and preserves the exact persistent scroll anchor.
    pub fn apply_sort(
        &mut self,
        sort: Option<SortSpec>,
        anchor: &mut ScrollAnchor,
    ) -> Result<(), DataError> {
        self.validate_sort_column(sort)?;
        let new_revision = self.next_revision()?;
        let mut next_order = self.order.clone();
        match sort {
            Some(spec) => Self::stable_sort(&self.rows, &mut next_order, spec),
            None => next_order.sort_unstable(),
        }
        let next_positions = Self::build_display_positions(&self.rows, &next_order)?;
        let anchor_index = Self::sorted_anchor_index(anchor, &next_positions, next_order.len())?;
        self.apply_index_reset(&next_order, &next_positions, new_revision)?;
        self.order = next_order;
        self.display_positions = next_positions;
        self.revision = new_revision;
        self.sort = sort;
        Self::replace_anchor(anchor, anchor_index);
        Ok(())
    }

    /// Extracts only rows intersecting the viewport and its requested overscan.
    pub fn visible_rows(
        &self,
        scroll_top: DocPx,
        viewport_height: Px,
        overscan_rows: usize,
        max_budget_rows: usize,
    ) -> Result<VisibleTableSlice, DataError> {
        Self::validate_viewport(scroll_top, viewport_height)?;
        if viewport_height.0 == 0.0 || self.row_count() == 0 {
            return Ok(VisibleTableSlice {
                start_index: 0,
                top_offset: DocPx(0.0),
                rows: Vec::new(),
            });
        }
        let range = self.visible_indices(scroll_top, viewport_height, overscan_rows)?;
        let count = usize::try_from(range.end - range.start).map_err(|_| {
            DataError::VirtualBudgetExceeded {
                requested: usize::MAX,
                max: max_budget_rows,
            }
        })?;
        if count > max_budget_rows {
            return Err(DataError::VirtualBudgetExceeded {
                requested: count,
                max: max_budget_rows,
            });
        }
        self.materialize_slice(range, scroll_top, count)
    }

    /// Validates viewport coordinates before any index lookup.
    fn validate_viewport(scroll_top: DocPx, viewport_height: Px) -> Result<(), DataError> {
        if !scroll_top.0.is_finite() || !viewport_height.0.is_finite() || viewport_height.0 < 0.0 {
            return Err(DataError::InvalidExtent);
        }
        Ok(())
    }

    /// Resolves a bounded B+Tree interval with offset and prefix-coordinate lookups.
    fn visible_indices(
        &self,
        scroll_top: DocPx,
        viewport_height: Px,
        overscan_rows: usize,
    ) -> Result<std::ops::Range<u64>, DataError> {
        let total_height = self.index.total_height().0;
        let top = scroll_top.0.max(0.0).min(total_height);
        let count = self.row_count();
        let Some((first_visible, _)) = self.index.row_at_offset(DocPx(top)) else {
            return Ok(count..count);
        };
        let _row_top = self
            .index
            .doc_y_of_row(first_visible)
            .ok_or(DataError::IndexLookupFailed)?;
        let bottom = (top + f64::from(viewport_height.0)).min(total_height);
        let end_visible = if bottom >= total_height {
            count
        } else {
            self.index
                .row_at_offset(DocPx(bottom))
                .map(|(row, local)| row + u64::from(local.0 > 0.0))
                .unwrap_or(count)
        };
        let overscan = overscan_rows as u64;
        let start = first_visible.saturating_sub(overscan);
        let end = end_visible.saturating_add(overscan).min(count).max(start);
        Ok(start..end)
    }

    /// Copies only bounded row identities after the budget check has succeeded.
    fn materialize_slice(
        &self,
        range: std::ops::Range<u64>,
        scroll_top: DocPx,
        count: usize,
    ) -> Result<VisibleTableSlice, DataError> {
        let mut rows = Vec::with_capacity(count);
        for index in range.clone() {
            rows.push(VisibleTableRow {
                index,
                key: self.key_at(index).ok_or(DataError::IndexLookupFailed)?,
            });
        }
        let viewport_top = scroll_top.0.max(0.0);
        let top_offset = self
            .index
            .doc_y_of_row(range.start)
            .map(|row_top| DocPx(row_top.0 - viewport_top))
            .ok_or(DataError::IndexLookupFailed)?;
        Ok(VisibleTableSlice {
            start_index: range.start,
            top_offset,
            rows,
        })
    }

    /// Applies the candidate display order to `VirtualIndex` before committing it locally.
    fn apply_index_reset(
        &mut self,
        order: &[usize],
        positions: &HashMap<RowKey, u64>,
        revision: Revision,
    ) -> Result<(), DataError> {
        let source = TableSource {
            rows: &self.rows,
            order,
            positions,
            revision,
            estimated_height: self.estimated_row_height,
        };
        self.index
            .apply_changes(self.revision, revision, &[RowChange::Reset], &source)?;
        Ok(())
    }

    /// Resolves and validates the requested sort column.
    fn validate_sort_column(&self, sort: Option<SortSpec>) -> Result<(), DataError> {
        if let Some(spec) = sort
            && !self.columns.iter().any(|column| column.id == spec.column)
        {
            return Err(DataError::UnknownColumn(spec.column));
        }
        Ok(())
    }

    /// Advances revision without allowing wraparound.
    fn next_revision(&self) -> Result<Revision, DataError> {
        self.revision
            .0
            .checked_add(1)
            .map(Revision)
            .ok_or(DataError::RevisionOverflow)
    }

    /// Preserves a stable key anchor and rejects stale keys before index mutation.
    fn sorted_anchor_index(
        anchor: &ScrollAnchor,
        positions: &HashMap<RowKey, u64>,
        row_count: usize,
    ) -> Result<u64, DataError> {
        match anchor.row_key() {
            Some(key) => positions
                .get(&key)
                .copied()
                .ok_or(DataError::UnknownRow(key)),
            None => Ok(anchor.row_index().min(row_count as u64)),
        }
    }

    /// Replaces only the row index while retaining key and intra-row scroll coordinates.
    fn replace_anchor(anchor: &mut ScrollAnchor, row_index: u64) {
        *anchor = ScrollAnchor::new(
            row_index,
            anchor.row_key(),
            anchor.offset_in_row(),
            anchor.viewport_scroll_top(),
        );
    }

    /// Validates finite table metrics and a contiguous frozen-column prefix.
    fn validate_table_inputs(
        columns: &[ColumnSpec],
        estimated_row_height: DocPx,
        sticky_header_height: Px,
        row_count: usize,
    ) -> Result<(), DataError> {
        if !estimated_row_height.0.is_finite()
            || estimated_row_height.0 <= 0.0
            || !(estimated_row_height.0 * row_count as f64).is_finite()
            || !sticky_header_height.0.is_finite()
            || sticky_header_height.0 < 0.0
        {
            return Err(DataError::InvalidExtent);
        }
        let mut ids = HashSet::with_capacity(columns.len());
        let mut unfrozen_seen = false;
        for column in columns {
            if !ids.insert(column.id) {
                return Err(DataError::DuplicateColumn(column.id));
            }
            if column.frozen && unfrozen_seen {
                return Err(DataError::InvalidColumnWidth);
            }
            unfrozen_seen |= !column.frozen;
        }
        Ok(())
    }

    /// Builds stable-key to display-index mappings and rejects duplicate row identities.
    fn build_display_positions(
        rows: &[R],
        order: &[usize],
    ) -> Result<HashMap<RowKey, u64>, DataError> {
        let mut positions = HashMap::with_capacity(order.len());
        for (display_index, source_index) in order.iter().copied().enumerate() {
            let row = rows.get(source_index).ok_or(DataError::IndexLookupFailed)?;
            if positions.insert(row.key(), display_index as u64).is_some() {
                return Err(DataError::DuplicateRow(row.key()));
            }
        }
        Ok(positions)
    }

    /// Applies stable sort ordering with original storage index as deterministic tie-breaker.
    fn stable_sort(rows: &[R], order: &mut [usize], spec: SortSpec) {
        order.sort_by(|left, right| {
            let comparison = rows[*left]
                .sort_key(spec.column)
                .compare(rows[*right].sort_key(spec.column));
            let directed = match spec.direction {
                SortDirection::Ascending => comparison,
                SortDirection::Descending => comparison.reverse(),
            };
            directed.then_with(|| left.cmp(right))
        });
    }
}
