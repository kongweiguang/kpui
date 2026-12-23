// @author kongweiguang

//! `RowSource` implementations for the table and candidate sort order.

use kpui_layout::RowSource;
use kpui_types::{DocPx, Revision, RowKey};

use super::{DataTableModel, DataTableRow, TableSource};

impl<R: DataTableRow> RowSource for DataTableModel<R> {
    /// Returns the table's current display-order revision.
    fn revision(&self) -> Revision {
        self.revision
    }

    /// Returns the number of rows in display order.
    fn row_count(&self) -> u64 {
        self.order.len() as u64
    }

    /// Returns the persistent key at a display index.
    fn key_at(&self, index: u64) -> Option<RowKey> {
        let source_index = self.order.get(usize::try_from(index).ok()?)?;
        self.rows.get(*source_index).map(DataTableRow::key)
    }

    /// Returns the current display index for one persistent row key.
    fn index_of(&self, key: RowKey) -> Option<u64> {
        self.display_positions.get(&key).copied()
    }

    /// Returns the configured estimated logical row height.
    fn estimated_height(&self) -> DocPx {
        self.estimated_row_height
    }
}

impl<R: DataTableRow> RowSource for TableSource<'_, R> {
    /// Returns the candidate sort revision before it is committed to the model.
    fn revision(&self) -> Revision {
        self.revision
    }

    /// Returns the candidate display-order row count.
    fn row_count(&self) -> u64 {
        self.order.len() as u64
    }

    /// Resolves a persistent key in the candidate display order.
    fn key_at(&self, index: u64) -> Option<RowKey> {
        let source_index = self.order.get(usize::try_from(index).ok()?)?;
        self.rows.get(*source_index).map(DataTableRow::key)
    }

    /// Resolves a row key in the candidate display order.
    fn index_of(&self, key: RowKey) -> Option<u64> {
        self.positions.get(&key).copied()
    }

    /// Returns the model's configured row estimate.
    fn estimated_height(&self) -> DocPx {
        self.estimated_height
    }
}
