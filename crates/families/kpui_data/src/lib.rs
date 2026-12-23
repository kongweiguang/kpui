// @author kongweiguang

//! In-memory virtual trees, data tables, and persistent selection primitives.

#![deny(unsafe_code)]

use kpui_types::{AssetId, RowKey};

mod selection;
mod table;
mod tree;

#[cfg(test)]
mod tests;

pub use selection::{CellCoordinate, TableSelection, TableSelectionState, TreeSelection};
pub use table::{
    ColumnSpec, DataTableModel, DataTableRow, SortDirection, SortKey, SortSpec, VisibleTableRow,
    VisibleTableSlice,
};
pub use tree::{
    DataError, InlineRenameSlot, TreeEditBatch, TreeNavKey, TreeNodeData, TreeProjection,
    VirtualTree,
};

/// Flat visible row projection snapshot for a tree node.
///
/// Fields remain private so projection state can only be assembled through validated builders.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FlatTreeEntry {
    key: RowKey,
    icon: AssetId,
    depth: u16,
    expanded: bool,
    has_children: bool,
}

impl FlatTreeEntry {
    /// Constructs a depth-zero leaf projection entry for a persistent business row key.
    #[inline]
    #[must_use]
    pub const fn new(key: RowKey) -> Self {
        Self {
            key,
            icon: AssetId(0),
            depth: 0,
            expanded: false,
            has_children: false,
        }
    }

    /// Sets the leading icon asset handle.
    #[inline]
    #[must_use]
    pub const fn with_icon(mut self, icon: AssetId) -> Self {
        self.icon = icon;
        self
    }

    /// Sets the tree indentation depth.
    #[inline]
    #[must_use]
    pub const fn with_depth(mut self, depth: u16) -> Self {
        self.depth = depth;
        self
    }

    /// Sets whether this node is currently expanded.
    #[inline]
    #[must_use]
    pub const fn with_expanded(mut self, expanded: bool) -> Self {
        self.expanded = expanded;
        self
    }

    /// Sets whether this node has expandable children.
    #[inline]
    #[must_use]
    pub const fn with_has_children(mut self, has_children: bool) -> Self {
        self.has_children = has_children;
        self
    }

    /// Returns the persistent row key.
    #[inline]
    #[must_use]
    pub const fn key(&self) -> RowKey {
        self.key
    }

    /// Returns the icon asset handle.
    #[inline]
    #[must_use]
    pub const fn icon(&self) -> AssetId {
        self.icon
    }

    /// Returns the tree indentation depth.
    #[inline]
    #[must_use]
    pub const fn depth(&self) -> u16 {
        self.depth
    }

    /// Returns whether this node is expanded.
    #[inline]
    #[must_use]
    pub const fn is_expanded(&self) -> bool {
        self.expanded
    }

    /// Returns whether this node has children.
    #[inline]
    #[must_use]
    pub const fn has_children(&self) -> bool {
        self.has_children
    }
}
