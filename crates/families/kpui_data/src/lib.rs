// @author kongweiguang

//! Flat-projected million-node `VirtualTree` and high-performance fixed-column data table family (zero internal Cargo features).

use kpui_types::{AssetId, RowKey};

/// Flat visible row projection snapshot for a tree node (Seam Builder pattern: private fields, single-bool `with_*` builders, `is_*`/`has_*` getters).
///
/// Rationale: only expanded visible nodes are projected into the virtual list sequence, avoiding unmounted UI nodes for hundreds of thousands of collapsed entries.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FlatTreeEntry {
    key: RowKey,
    icon: AssetId,
    depth: u16,
    expanded: bool,
    has_children: bool,
}

impl FlatTreeEntry {
    /// Constructs a depth-`0` leaf projection entry keyed by a non-zero persistent business `RowKey`.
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

    /// Sets whether this node has expandable children (controls disclosure chevron rendering).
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn flat_tree_entry_builders_preserve_row_key_and_flags() {
        let key = RowKey::new(77).unwrap();
        let entry = FlatTreeEntry::new(key)
            .with_icon(AssetId(3))
            .with_depth(2)
            .with_has_children(true)
            .with_expanded(true);
        assert_eq!(entry.key(), key);
        assert_eq!(entry.icon(), AssetId(3));
        assert_eq!(entry.depth(), 2);
        assert!(entry.has_children());
        assert!(entry.is_expanded());
    }
}
