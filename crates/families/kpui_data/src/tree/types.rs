// @author kongweiguang

//! Shared tree edit records, row data, projection, and navigation vocabulary.

use std::collections::HashMap;

use kpui_layout::{LayoutError, RowChange, RowSource, VirtualIndexError};
use kpui_types::{AssetId, DocPx, GeometryError, Revision, RowKey};

use crate::FlatTreeEntry;

/// Structured errors shared by virtual trees and data tables.
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq)]
pub enum DataError {
    /// A referenced row key does not exist in the model.
    UnknownRow(RowKey),
    /// A new node refers to a parent not present in the tree.
    UnknownParent(RowKey),
    /// A persistent row key already exists in the model.
    DuplicateRow(RowKey),
    /// The model revision reached the end of its non-wrapping domain.
    RevisionOverflow,
    /// A rename commit was requested without an active rename slot.
    RenameNotActive,
    /// The caller rejected the current rename draft.
    RenameRejected(&'static str),
    /// A row estimate or viewport extent is invalid.
    InvalidExtent,
    /// A table column definition has invalid finite width bounds.
    InvalidColumnWidth,
    /// Column identifiers must be unique.
    DuplicateColumn(u32),
    /// A requested column identifier does not exist.
    UnknownColumn(u32),
    /// A visible-row budget is too small for the requested viewport window.
    VirtualBudgetExceeded { requested: usize, max: usize },
    /// An index lookup failed despite a validated row range.
    IndexLookupFailed,
    /// Shared-edge snapping rejected the geometry input.
    Geometry(GeometryError),
    /// Shared layout validation rejected a value.
    Layout(LayoutError),
    /// The upstream virtual index rejected a source batch.
    VirtualIndex(VirtualIndexError),
}

impl DataError {
    /// Returns the diagnostic class associated with this failure.
    #[must_use]
    pub const fn diagnostic_code(&self) -> &'static str {
        match self {
            Self::VirtualBudgetExceeded { .. } => "KUI014",
            Self::VirtualIndex(error) => error.diagnostic_code(),
            _ => "KUI002",
        }
    }
}

impl core::fmt::Display for DataError {
    /// Formats model errors without requiring an external error dependency.
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        match self {
            Self::UnknownRow(key) => write!(f, "row {} does not exist", key.value()),
            Self::UnknownParent(key) => write!(f, "parent row {} does not exist", key.value()),
            Self::DuplicateRow(key) => write!(f, "row {} already exists", key.value()),
            Self::RevisionOverflow => write!(f, "data revision cannot advance"),
            Self::RenameNotActive => write!(f, "no row rename is active"),
            Self::RenameRejected(reason) => write!(f, "row rename rejected: {reason}"),
            Self::InvalidExtent => write!(f, "extent must be finite and non-negative"),
            Self::InvalidColumnWidth => write!(f, "column width bounds are invalid"),
            Self::DuplicateColumn(id) => write!(f, "column identifier {id} is duplicated"),
            Self::UnknownColumn(id) => write!(f, "column identifier {id} does not exist"),
            Self::VirtualBudgetExceeded { requested, max } => {
                write!(f, "viewport requires {requested} rows, budget is {max}")
            }
            Self::IndexLookupFailed => write!(f, "virtual row lookup failed"),
            Self::Geometry(error) => write!(f, "geometry conversion failed: {error}"),
            Self::Layout(error) => write!(f, "layout validation failed: {error}"),
            Self::VirtualIndex(error) => write!(f, "virtual index update failed: {error}"),
        }
    }
}

impl core::error::Error for DataError {}

impl From<VirtualIndexError> for DataError {
    /// Preserves upstream virtual-index error classification.
    fn from(error: VirtualIndexError) -> Self {
        Self::VirtualIndex(error)
    }
}

impl From<LayoutError> for DataError {
    /// Preserves the upstream layout failure at the data-family boundary.
    fn from(error: LayoutError) -> Self {
        Self::Layout(error)
    }
}

impl From<GeometryError> for DataError {
    /// Preserves the upstream geometry failure at the data-family boundary.
    fn from(error: GeometryError) -> Self {
        Self::Geometry(error)
    }
}

/// One revision-contiguous edit batch suitable for `VirtualIndex::apply_changes`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TreeEditBatch {
    pub(super) base_rev: Revision,
    pub(super) new_rev: Revision,
    pub(super) changes: Vec<RowChange>,
}

impl TreeEditBatch {
    /// Returns the source revision before this edit.
    #[must_use]
    pub const fn base_rev(&self) -> Revision {
        self.base_rev
    }

    /// Returns the source revision after this edit.
    #[must_use]
    pub const fn new_rev(&self) -> Revision {
        self.new_rev
    }

    /// Returns ordered index changes for direct application to a `VirtualIndex`.
    #[must_use]
    pub fn changes(&self) -> &[RowChange] {
        &self.changes
    }
}

/// Persistent model data for one tree row.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TreeNodeData {
    pub(super) key: RowKey,
    pub(super) parent: Option<RowKey>,
    pub(super) icon: AssetId,
    pub(super) label: String,
    pub(super) has_children: bool,
    pub(super) expanded: bool,
}

impl TreeNodeData {
    /// Creates a collapsed tree row with a stable key and label.
    #[must_use]
    pub fn new(key: RowKey, label: impl Into<String>) -> Self {
        Self {
            key,
            parent: None,
            icon: AssetId(0),
            label: label.into(),
            has_children: false,
            expanded: false,
        }
    }

    /// Sets the optional parent row key.
    #[must_use]
    pub fn with_parent(mut self, parent: Option<RowKey>) -> Self {
        self.parent = parent;
        self
    }

    /// Sets the row icon asset.
    #[must_use]
    pub const fn with_icon(mut self, icon: AssetId) -> Self {
        self.icon = icon;
        self
    }

    /// Sets the disclosure indicator state.
    #[must_use]
    pub const fn with_has_children(mut self, has_children: bool) -> Self {
        self.has_children = has_children;
        self
    }

    /// Sets the initial expanded state.
    #[must_use]
    pub const fn with_expanded(mut self, expanded: bool) -> Self {
        self.expanded = expanded;
        self
    }

    /// Returns the persistent row key.
    #[must_use]
    pub const fn key(&self) -> RowKey {
        self.key
    }

    /// Returns the optional parent row key.
    #[must_use]
    pub const fn parent(&self) -> Option<RowKey> {
        self.parent
    }

    /// Returns the row icon asset.
    #[must_use]
    pub const fn icon(&self) -> AssetId {
        self.icon
    }

    /// Returns the row label.
    #[must_use]
    pub fn label(&self) -> &str {
        &self.label
    }

    /// Returns whether the row has expandable children.
    #[must_use]
    pub const fn has_children(&self) -> bool {
        self.has_children
    }

    /// Returns whether the row is expanded.
    #[must_use]
    pub const fn is_expanded(&self) -> bool {
        self.expanded
    }
}

/// Internal tree arena node with compact child adjacency.
#[derive(Clone, Debug)]
pub(super) struct TreeNode {
    pub(super) data: TreeNodeData,
    pub(super) children: Vec<RowKey>,
}

/// Flat visible rows and the constant-time persistent-key reverse map.
#[derive(Clone, Debug)]
pub struct TreeProjection {
    pub(super) visible: Vec<FlatTreeEntry>,
    pub(super) key_to_visible: HashMap<RowKey, usize>,
    pub(super) revision: Revision,
    pub(super) estimated_height: DocPx,
}

impl TreeProjection {
    /// Returns the currently visible flat rows.
    #[must_use]
    pub fn visible(&self) -> &[FlatTreeEntry] {
        &self.visible
    }

    /// Returns the visible row index for a stable key in expected constant time.
    #[must_use]
    pub fn index_of(&self, key: RowKey) -> Option<u64> {
        self.key_to_visible.get(&key).map(|index| *index as u64)
    }

    /// Returns the persistent key at a visible row index.
    #[must_use]
    pub fn key_at(&self, index: u64) -> Option<RowKey> {
        usize::try_from(index)
            .ok()
            .and_then(|index| self.visible.get(index))
            .map(FlatTreeEntry::key)
    }
}

impl RowSource for TreeProjection {
    /// Returns the projection's monotonic data revision.
    fn revision(&self) -> Revision {
        self.revision
    }

    /// Returns the number of visible projected rows.
    fn row_count(&self) -> u64 {
        self.visible.len() as u64
    }

    /// Looks up a visible row key by index.
    fn key_at(&self, index: u64) -> Option<RowKey> {
        Self::key_at(self, index)
    }

    /// Looks up the visible index of a persistent row key.
    fn index_of(&self, key: RowKey) -> Option<u64> {
        Self::index_of(self, key)
    }

    /// Returns the configured estimated logical row height.
    fn estimated_height(&self) -> DocPx {
        self.estimated_height
    }
}

/// Keyboard navigation actions for a visible tree projection.
#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TreeNavKey {
    /// Move to the preceding visible row.
    Up,
    /// Move to the following visible row.
    Down,
    /// Collapse the active row or move to its parent.
    Left,
    /// Expand the active row or move to its first child.
    Right,
    /// Move to the first visible row.
    Home,
    /// Move to the last visible row.
    End,
    /// Move upward by a caller-supplied visible row count.
    PageUp,
    /// Move downward by a caller-supplied visible row count.
    PageDown,
}

/// Draft state for one active inline row rename.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InlineRenameSlot {
    pub(super) key: RowKey,
    pub(super) original_label: String,
    pub(super) draft: String,
}

impl InlineRenameSlot {
    /// Returns the row being renamed.
    #[must_use]
    pub const fn key(&self) -> RowKey {
        self.key
    }

    /// Returns the label captured when editing began.
    #[must_use]
    pub fn original_label(&self) -> &str {
        &self.original_label
    }

    /// Returns the current editable draft.
    #[must_use]
    pub fn draft(&self) -> &str {
        &self.draft
    }
}
