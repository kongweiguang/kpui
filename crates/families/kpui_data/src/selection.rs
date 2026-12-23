// @author kongweiguang

//! Persistent row, cell, and tree selection state.

use std::collections::HashSet;

use kpui_types::RowKey;

/// A persistent table cell coordinate.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct CellCoordinate {
    row: RowKey,
    column: u32,
}

impl CellCoordinate {
    /// Creates a cell coordinate from a stable row key and column identifier.
    #[must_use]
    pub const fn new(row: RowKey, column: u32) -> Self {
        Self { row, column }
    }

    /// Returns the row key for this cell.
    #[must_use]
    pub const fn row(self) -> RowKey {
        self.row
    }

    /// Returns the column identifier for this cell.
    #[must_use]
    pub const fn column(self) -> u32 {
        self.column
    }
}

/// Current table selection shape.
#[non_exhaustive]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum TableSelectionState {
    /// No row or cell is selected.
    #[default]
    Empty,
    /// One persistent row is selected.
    Row(RowKey),
    /// An inclusive range is anchored at `anchor` and ends at `extent`.
    Range { anchor: RowKey, extent: RowKey },
    /// One cell is selected.
    Cell(CellCoordinate),
}

/// Row, contiguous range, or cell selection state for a table.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct TableSelection {
    state: TableSelectionState,
}

impl TableSelection {
    /// Selects one row and clears any previous range or cell selection.
    pub fn select_row(&mut self, row: RowKey) {
        self.state = TableSelectionState::Row(row);
    }

    /// Selects the inclusive row range between stable anchor and extent keys.
    pub fn select_range(&mut self, anchor: RowKey, extent: RowKey) {
        self.state = TableSelectionState::Range { anchor, extent };
    }

    /// Selects one row and column coordinate.
    pub fn select_cell(&mut self, row: RowKey, column: u32) {
        self.state = TableSelectionState::Cell(CellCoordinate::new(row, column));
    }

    /// Clears the current selection.
    pub fn clear(&mut self) {
        self.state = TableSelectionState::Empty;
    }

    /// Returns the current selection state.
    #[must_use]
    pub const fn state(&self) -> TableSelectionState {
        self.state
    }
}

/// Persistent active, focused, and multi-row selection state for a virtual tree.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TreeSelection {
    active: Option<RowKey>,
    focused: Option<RowKey>,
    selected: HashSet<RowKey>,
}

impl TreeSelection {
    /// Creates an empty tree selection.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Returns the active navigation row.
    #[must_use]
    pub const fn active(&self) -> Option<RowKey> {
        self.active
    }

    /// Returns the focused row when keyboard focus is assigned.
    #[must_use]
    pub const fn focused(&self) -> Option<RowKey> {
        self.focused
    }

    /// Returns the set of selected persistent row keys.
    #[must_use]
    pub const fn selected(&self) -> &HashSet<RowKey> {
        &self.selected
    }

    /// Changes the active navigation row without changing the selected set.
    pub fn set_active(&mut self, key: Option<RowKey>) {
        self.active = key;
    }

    /// Changes the focused row without changing the active navigation row.
    pub fn set_focused(&mut self, key: Option<RowKey>) {
        self.focused = key;
    }

    /// Selects one row while preserving other selected rows.
    pub fn select(&mut self, key: RowKey) {
        self.selected.insert(key);
        self.active = Some(key);
    }

    /// Replaces the selection with one row and makes that row active.
    pub fn select_only(&mut self, key: RowKey) {
        self.selected.clear();
        self.selected.insert(key);
        self.active = Some(key);
    }

    /// Toggles one row in the selected set and makes it active.
    pub fn toggle(&mut self, key: RowKey) {
        if !self.selected.remove(&key) {
            self.selected.insert(key);
        }
        self.active = Some(key);
    }

    /// Clears active, focused, and selected state.
    pub fn clear(&mut self) {
        self.active = None;
        self.focused = None;
        self.selected.clear();
    }

    /// Removes identities deleted with a tree subtree.
    pub(crate) fn retain_live_keys(&mut self, removed: &HashSet<RowKey>) {
        self.selected.retain(|key| !removed.contains(key));
        if self.active.is_some_and(|key| removed.contains(&key)) {
            self.active = None;
        }
        if self.focused.is_some_and(|key| removed.contains(&key)) {
            self.focused = None;
        }
    }
}
