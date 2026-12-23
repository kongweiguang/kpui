// @author kongweiguang

//! In-memory tree arena and flat projection public API.

use std::collections::HashMap;

use kpui_types::{DocPx, Revision, RowKey};

mod edits;
mod navigation;
mod types;

use types::TreeNode;
pub use types::{
    DataError, InlineRenameSlot, TreeEditBatch, TreeNavKey, TreeNodeData, TreeProjection,
};

use crate::TreeSelection;

/// In-memory tree arena with parent adjacency and an expanded-only flat row projection.
#[derive(Clone, Debug)]
pub struct VirtualTree {
    pub(in crate::tree) nodes: HashMap<RowKey, TreeNode>,
    pub(in crate::tree) roots: Vec<RowKey>,
    pub(in crate::tree) projection: TreeProjection,
    pub(in crate::tree) selection: TreeSelection,
    pub(in crate::tree) rename: Option<InlineRenameSlot>,
    pub(in crate::tree) last_edit_batch: Option<TreeEditBatch>,
}

impl Default for VirtualTree {
    /// Creates an empty tree with a 24 logical-pixel estimated row height.
    fn default() -> Self {
        Self::empty(DocPx(24.0))
    }
}

impl VirtualTree {
    /// Creates an empty tree with a 24 logical-pixel estimated row height.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Creates an empty tree with a validated estimated row height.
    pub fn with_estimated_height(estimated_height: DocPx) -> Result<Self, DataError> {
        if !estimated_height.0.is_finite() || estimated_height.0 < 0.0 {
            return Err(DataError::InvalidExtent);
        }
        Ok(Self::empty(estimated_height))
    }

    /// Creates the invariant-preserving empty model after its estimate was checked.
    fn empty(estimated_height: DocPx) -> Self {
        Self {
            nodes: HashMap::new(),
            roots: Vec::new(),
            projection: TreeProjection {
                visible: Vec::new(),
                key_to_visible: HashMap::new(),
                revision: Revision::ZERO,
                estimated_height,
            },
            selection: TreeSelection::new(),
            rename: None,
            last_edit_batch: None,
        }
    }

    /// Returns the stable visible projection.
    #[must_use]
    pub fn projection(&self) -> &TreeProjection {
        &self.projection
    }

    /// Returns visible projected entries.
    #[must_use]
    pub fn visible(&self) -> &[crate::FlatTreeEntry] {
        self.projection.visible()
    }

    /// Returns the model selection state.
    #[must_use]
    pub const fn selection(&self) -> &TreeSelection {
        &self.selection
    }

    /// Returns a stored node's immutable model data.
    #[must_use]
    pub fn node(&self, key: RowKey) -> Option<&TreeNodeData> {
        self.nodes.get(&key).map(|node| &node.data)
    }

    /// Returns the latest batch, including updates created by inline rename commits.
    #[must_use]
    pub fn last_edit_batch(&self) -> Option<&TreeEditBatch> {
        self.last_edit_batch.as_ref()
    }
}

impl kpui_layout::RowSource for VirtualTree {
    /// Returns the tree's current projection revision.
    fn revision(&self) -> Revision {
        self.projection.revision
    }

    /// Returns the count of currently visible rows.
    fn row_count(&self) -> u64 {
        self.projection.visible.len() as u64
    }

    /// Looks up a visible row key by index.
    fn key_at(&self, index: u64) -> Option<RowKey> {
        self.projection.key_at(index)
    }

    /// Looks up one visible row's index in expected constant time.
    fn index_of(&self, key: RowKey) -> Option<u64> {
        self.projection.index_of(key)
    }

    /// Returns the configured estimated logical row height.
    fn estimated_height(&self) -> DocPx {
        self.projection.estimated_height
    }
}
