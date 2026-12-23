// @author kongweiguang

//! Tree insert, remove, disclosure, label, and inline-rename transactions.

use std::collections::HashSet;

use kpui_layout::RowChange;
use kpui_types::{Revision, RowKey};

use super::VirtualTree;
use super::types::{DataError, InlineRenameSlot, TreeEditBatch, TreeNode};

impl VirtualTree {
    /// Adds one row under an existing parent or to the root sequence.
    pub fn insert_node(&mut self, data: super::TreeNodeData) -> Result<TreeEditBatch, DataError> {
        let base = self.projection.revision;
        let next = Self::next_revision(base)?;
        if self.nodes.contains_key(&data.key) {
            return Err(DataError::DuplicateRow(data.key));
        }
        if let Some(parent) = data.parent
            && !self.nodes.contains_key(&parent)
        {
            return Err(DataError::UnknownParent(parent));
        }
        let parent = data.parent;
        let key = data.key;
        let parent_visible = parent.and_then(|parent| self.projection.index_of(parent));
        self.nodes.insert(
            key,
            TreeNode {
                data,
                children: Vec::new(),
            },
        );
        if let Some(parent_key) = parent {
            if let Some(parent_node) = self.nodes.get_mut(&parent_key) {
                parent_node.children.push(key);
                parent_node.data.has_children = true;
            }
        } else {
            self.roots.push(key);
        }
        self.rebuild_projection();
        let mut changes = Vec::with_capacity(2);
        if let Some(index) = parent_visible {
            changes.push(RowChange::Update {
                at: index,
                count: 1,
            });
        }
        if let Some(index) = self.projection.index_of(key) {
            changes.push(RowChange::Insert {
                at: index,
                count: 1,
            });
        }
        Ok(self.finish_batch(base, next, changes))
    }

    /// Removes one node and every descendant while preserving unrelated sibling order.
    pub fn remove_subtree(&mut self, key: RowKey) -> Result<TreeEditBatch, DataError> {
        let base = self.projection.revision;
        let next = Self::next_revision(base)?;
        let parent = self
            .nodes
            .get(&key)
            .ok_or(DataError::UnknownRow(key))?
            .data
            .parent;
        let parent_visible = parent.and_then(|parent| self.projection.index_of(parent));
        let visible_span = self.visible_subtree_span(key);
        let removed = self.collect_subtree(key);
        let removed_set: HashSet<_> = removed.iter().copied().collect();
        self.detach_subtree(key, parent);
        for removed_key in removed {
            self.nodes.remove(&removed_key);
        }
        self.selection.retain_live_keys(&removed_set);
        if self
            .rename
            .as_ref()
            .is_some_and(|slot| removed_set.contains(&slot.key))
        {
            self.rename = None;
        }
        self.rebuild_projection();
        let mut changes = Vec::with_capacity(2);
        if let Some(index) = parent_visible {
            changes.push(RowChange::Update {
                at: index,
                count: 1,
            });
        }
        if let Some((at, count)) = visible_span {
            changes.push(RowChange::Remove { at, count });
        }
        Ok(self.finish_batch(base, next, changes))
    }

    /// Expands a row and inserts its currently visible descendants into the projection.
    pub fn expand(&mut self, key: RowKey) -> Result<TreeEditBatch, DataError> {
        self.change_expanded(key, true)
    }

    /// Collapses a row and removes its currently visible descendants from the projection.
    pub fn collapse(&mut self, key: RowKey) -> Result<TreeEditBatch, DataError> {
        self.change_expanded(key, false)
    }

    /// Toggles a row's expansion state.
    pub fn toggle(&mut self, key: RowKey) -> Result<TreeEditBatch, DataError> {
        let node = self.nodes.get(&key).ok_or(DataError::UnknownRow(key))?;
        self.change_expanded(key, !node.data.expanded)
    }

    /// Replaces one row label and emits an update when that row is visible.
    pub fn set_label(
        &mut self,
        key: RowKey,
        new_label: impl Into<String>,
    ) -> Result<TreeEditBatch, DataError> {
        let base = self.projection.revision;
        let next = Self::next_revision(base)?;
        let index = self.projection.index_of(key);
        let node = self.nodes.get_mut(&key).ok_or(DataError::UnknownRow(key))?;
        node.data.label = new_label.into();
        let changes = index
            .map(|at| vec![RowChange::Update { at, count: 1 }])
            .unwrap_or_default();
        Ok(self.finish_batch(base, next, changes))
    }

    /// Begins editing the current label of one persistent row.
    pub fn begin_rename(&mut self, key: RowKey) -> Result<(), DataError> {
        let node = self.nodes.get(&key).ok_or(DataError::UnknownRow(key))?;
        let label = node.data.label.clone();
        self.rename = Some(InlineRenameSlot {
            key,
            original_label: label.clone(),
            draft: label,
        });
        Ok(())
    }

    /// Replaces the active rename draft.
    pub fn update_rename_draft(&mut self, text: impl Into<String>) -> Result<(), DataError> {
        let slot = self.rename.as_mut().ok_or(DataError::RenameNotActive)?;
        slot.draft = text.into();
        Ok(())
    }

    /// Validates and commits the active draft, keeping it open after validation failure.
    pub fn commit_rename(
        &mut self,
        validator: impl Fn(&str) -> Result<(), &'static str>,
    ) -> Result<RowKey, DataError> {
        let slot = self.rename.as_ref().ok_or(DataError::RenameNotActive)?;
        validator(&slot.draft).map_err(DataError::RenameRejected)?;
        let key = slot.key;
        let draft = slot.draft.clone();
        self.set_label(key, draft)?;
        self.rename = None;
        Ok(key)
    }

    /// Cancels an active rename draft without changing row data.
    pub fn cancel_rename(&mut self) {
        self.rename = None;
    }

    /// Returns the active rename slot, if any.
    #[must_use]
    pub fn rename_slot(&self) -> Option<&InlineRenameSlot> {
        self.rename.as_ref()
    }

    /// Detaches a subtree root from its parent adjacency or the root list.
    fn detach_subtree(&mut self, key: RowKey, parent: Option<RowKey>) {
        if let Some(parent_key) = parent {
            if let Some(parent_node) = self.nodes.get_mut(&parent_key) {
                parent_node.children.retain(|child| *child != key);
                parent_node.data.has_children = !parent_node.children.is_empty();
            }
        } else {
            self.roots.retain(|root| *root != key);
        }
    }

    /// Changes expansion state and builds the corresponding row update and splice records.
    fn change_expanded(&mut self, key: RowKey, expanded: bool) -> Result<TreeEditBatch, DataError> {
        let base = self.projection.revision;
        let next = Self::next_revision(base)?;
        let index = self.projection.index_of(key);
        let before = self.projection.visible.len();
        let node = self.nodes.get_mut(&key).ok_or(DataError::UnknownRow(key))?;
        node.data.expanded = expanded;
        self.rebuild_projection();
        let after = self.projection.visible.len();
        let mut changes = Vec::with_capacity(2);
        if let Some(at) = index {
            changes.push(RowChange::Update { at, count: 1 });
            if after > before {
                changes.push(RowChange::Insert {
                    at: at + 1,
                    count: (after - before) as u64,
                });
            } else if before > after {
                changes.push(RowChange::Remove {
                    at: at + 1,
                    count: (before - after) as u64,
                });
            }
        }
        Ok(self.finish_batch(base, next, changes))
    }

    /// Computes the contiguous visible span removed with one expanded subtree root.
    fn visible_subtree_span(&self, key: RowKey) -> Option<(u64, u64)> {
        let start = usize::try_from(self.projection.index_of(key)?).ok()?;
        let depth = self.projection.visible.get(start)?.depth();
        let mut end = start + 1;
        while self
            .projection
            .visible
            .get(end)
            .is_some_and(|entry| entry.depth() > depth)
        {
            end += 1;
        }
        Some((start as u64, (end - start) as u64))
    }

    /// Collects a subtree iteratively so deeply nested data cannot overflow the call stack.
    fn collect_subtree(&self, root: RowKey) -> Vec<RowKey> {
        let mut result = Vec::new();
        let mut pending = vec![root];
        while let Some(key) = pending.pop() {
            result.push(key);
            if let Some(node) = self.nodes.get(&key) {
                pending.extend(node.children.iter().copied());
            }
        }
        result
    }

    /// Rebuilds visible preorder rows and the persistent-key index in one projection pass.
    fn rebuild_projection(&mut self) {
        let mut visible = Vec::with_capacity(self.projection.visible.len());
        let mut pending = Vec::with_capacity(self.roots.len());
        pending.extend(self.roots.iter().rev().map(|key| (*key, 0_u16)));
        while let Some((key, depth)) = pending.pop() {
            let Some(node) = self.nodes.get(&key) else {
                continue;
            };
            visible.push(
                crate::FlatTreeEntry::new(key)
                    .with_icon(node.data.icon)
                    .with_depth(depth)
                    .with_expanded(node.data.expanded)
                    .with_has_children(node.data.has_children || !node.children.is_empty()),
            );
            if node.data.expanded {
                let child_depth = depth.saturating_add(1);
                pending.extend(
                    node.children
                        .iter()
                        .rev()
                        .map(|child| (*child, child_depth)),
                );
            }
        }
        let key_to_visible = visible
            .iter()
            .enumerate()
            .map(|(index, entry)| (entry.key(), index))
            .collect();
        self.projection.visible = visible;
        self.projection.key_to_visible = key_to_visible;
    }

    /// Advances one revision without wrapping into an earlier source identity.
    fn next_revision(base: Revision) -> Result<Revision, DataError> {
        base.0
            .checked_add(1)
            .map(Revision)
            .ok_or(DataError::RevisionOverflow)
    }

    /// Records a successful edit revision and retains its latest batch for rename callers.
    fn finish_batch(
        &mut self,
        base_rev: Revision,
        new_rev: Revision,
        changes: Vec<RowChange>,
    ) -> TreeEditBatch {
        self.projection.revision = new_rev;
        let batch = TreeEditBatch {
            base_rev,
            new_rev,
            changes,
        };
        self.last_edit_batch = Some(batch.clone());
        batch
    }
}
