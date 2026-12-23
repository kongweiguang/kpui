// @author kongweiguang

//! Stable million-row table order, bounded viewport extraction, and shared-edge columns.

use std::cmp::Ordering;
use std::collections::HashMap;

use kpui_layout::VirtualIndex;
use kpui_types::{DocPx, Px, Revision, RowKey};

mod model;
mod source;

/// Column layout and presentation metadata.
#[derive(Clone, Debug, PartialEq)]
pub struct ColumnSpec {
    id: u32,
    width: Px,
    min_width: Px,
    max_width: Px,
    title: String,
    frozen: bool,
}

impl ColumnSpec {
    /// Validates and creates a column whose current width lies within its finite bounds.
    pub fn new(id: u32, width: Px, min_width: Px, max_width: Px) -> Result<Self, super::DataError> {
        if ![width.0, min_width.0, max_width.0]
            .into_iter()
            .all(f32::is_finite)
            || min_width.0 < 0.0
            || min_width.0 > width.0
            || width.0 > max_width.0
        {
            return Err(super::DataError::InvalidColumnWidth);
        }
        Ok(Self {
            id,
            width,
            min_width,
            max_width,
            title: String::new(),
            frozen: false,
        })
    }

    /// Sets the visible column title.
    #[must_use]
    pub fn with_title(mut self, title: impl Into<String>) -> Self {
        self.title = title.into();
        self
    }

    /// Sets whether the column participates in the leading frozen-column prefix.
    #[must_use]
    pub const fn with_frozen(mut self, frozen: bool) -> Self {
        self.frozen = frozen;
        self
    }

    /// Returns the stable column identifier.
    #[must_use]
    pub const fn id(&self) -> u32 {
        self.id
    }

    /// Returns the current logical width.
    #[must_use]
    pub const fn width(&self) -> Px {
        self.width
    }

    /// Returns the minimum logical width.
    #[must_use]
    pub const fn min_width(&self) -> Px {
        self.min_width
    }

    /// Returns the maximum logical width.
    #[must_use]
    pub const fn max_width(&self) -> Px {
        self.max_width
    }

    /// Returns the column title.
    #[must_use]
    pub fn title(&self) -> &str {
        &self.title
    }

    /// Returns whether the column is frozen.
    #[must_use]
    pub const fn is_frozen(&self) -> bool {
        self.frozen
    }
}

/// Stable sort direction.
#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SortDirection {
    /// Sort lower keys before higher keys.
    Ascending,
    /// Sort higher keys before lower keys.
    Descending,
}

/// Column identifier and direction for a stable table sort.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SortSpec {
    column: u32,
    direction: SortDirection,
}

impl SortSpec {
    /// Creates a sort specification for one stable column identifier.
    #[must_use]
    pub const fn new(column: u32, direction: SortDirection) -> Self {
        Self { column, direction }
    }

    /// Returns the sorted column identifier.
    #[must_use]
    pub const fn column(self) -> u32 {
        self.column
    }

    /// Returns the sort direction.
    #[must_use]
    pub const fn direction(self) -> SortDirection {
        self.direction
    }
}

/// Borrowed sortable scalar returned by a table row.
#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum SortKey<'a> {
    /// Signed integer sort value.
    Signed(i64),
    /// Unsigned integer sort value.
    Unsigned(u64),
    /// Floating-point sort value ordered by its total IEEE-754 ordering.
    Float(f64),
    /// UTF-8 lexicographic sort value.
    Text(&'a str),
    /// Boolean sort value, with `false` before `true`.
    Boolean(bool),
}

impl SortKey<'_> {
    /// Compares equal key kinds naturally and orders mixed kinds by fixed variant rank.
    pub(super) fn compare(self, other: Self) -> Ordering {
        match (self, other) {
            (Self::Signed(left), Self::Signed(right)) => left.cmp(&right),
            (Self::Unsigned(left), Self::Unsigned(right)) => left.cmp(&right),
            (Self::Float(left), Self::Float(right)) => left.total_cmp(&right),
            (Self::Text(left), Self::Text(right)) => left.cmp(right),
            (Self::Boolean(left), Self::Boolean(right)) => left.cmp(&right),
            (left, right) => left.rank().cmp(&right.rank()),
        }
    }

    /// Returns a deterministic rank for comparisons between unlike scalar kinds.
    const fn rank(self) -> u8 {
        match self {
            Self::Signed(_) => 0,
            Self::Unsigned(_) => 1,
            Self::Float(_) => 2,
            Self::Text(_) => 3,
            Self::Boolean(_) => 4,
        }
    }
}

/// Small row contract required for identity and application-defined stable sorting.
pub trait DataTableRow {
    /// Returns the row's persistent, nonzero identity.
    fn key(&self) -> RowKey;

    /// Returns the scalar sort value for one column identifier.
    fn sort_key(&self, column: u32) -> SortKey<'_>;
}

/// One realized row identity and its logical display index.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct VisibleTableRow {
    index: u64,
    key: RowKey,
}

impl VisibleTableRow {
    /// Returns the current display index.
    #[must_use]
    pub const fn index(self) -> u64 {
        self.index
    }

    /// Returns the persistent row key.
    #[must_use]
    pub const fn key(self) -> RowKey {
        self.key
    }
}

/// Bounded visible rows plus the first row's offset inside the viewport.
#[derive(Clone, Debug, PartialEq)]
pub struct VisibleTableSlice {
    start_index: u64,
    top_offset: DocPx,
    rows: Vec<VisibleTableRow>,
}

impl VisibleTableSlice {
    /// Returns the first realized display index.
    #[must_use]
    pub const fn start_index(&self) -> u64 {
        self.start_index
    }

    /// Returns the first realized row's y coordinate relative to the viewport top.
    ///
    /// The value is negative when leading overscan rows begin above the viewport.
    #[must_use]
    pub const fn top_offset(&self) -> DocPx {
        self.top_offset
    }

    /// Returns realized row identities in display order.
    #[must_use]
    pub fn rows(&self) -> &[VisibleTableRow] {
        &self.rows
    }

    /// Returns the number of realized rows.
    #[must_use]
    pub fn len(&self) -> usize {
        self.rows.len()
    }

    /// Returns whether the viewport realized no rows.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.rows.is_empty()
    }
}

/// Owned row storage and display order backed directly by `kpui_layout::VirtualIndex`.
#[derive(Debug)]
pub struct DataTableModel<R> {
    pub(super) rows: Vec<R>,
    pub(super) order: Vec<usize>,
    pub(super) display_positions: HashMap<RowKey, u64>,
    pub(super) columns: Vec<ColumnSpec>,
    pub(super) frozen_column_count: usize,
    pub(super) sticky_header_height: Px,
    pub(super) estimated_row_height: DocPx,
    pub(super) revision: Revision,
    pub(super) index: VirtualIndex,
    pub(super) sort: Option<SortSpec>,
}

/// Borrowed candidate display order used to update the upstream index transactionally.
pub(super) struct TableSource<'a, R> {
    pub(super) rows: &'a [R],
    pub(super) order: &'a [usize],
    pub(super) positions: &'a HashMap<RowKey, u64>,
    pub(super) revision: Revision,
    pub(super) estimated_height: DocPx,
}
