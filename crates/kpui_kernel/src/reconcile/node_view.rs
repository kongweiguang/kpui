// @author kongweiguang

//! Checked kernel node views resolved from compact locators and committed scope data.

use super::Kernel;
use crate::node_arena::NodeView;
use crate::slot::{SlotFlags, SlotKind};
use kpui_types::{LocalNodeKey, NodeId, ScopeId};

impl Kernel {
    /// Returns a view only when locator generation, owner scope, and committed slot agree.
    #[must_use]
    pub fn node(&self, id: NodeId) -> Option<NodeView<'_>> {
        let locator = self.nodes.get(id)?;
        let scope = self.scopes.id_at(locator.scope_index())?;
        let record = self.scopes.get(scope)?;
        if id == record.scope_root {
            return Some(NodeView::new(
                id,
                locator,
                scope,
                record.parent_mount,
                record.mount_key,
                SlotKind::Container,
                None,
            ));
        }
        let slot_index = usize::from(locator.slot_index());
        if record.node_map.as_slice().get(slot_index) != Some(&id) {
            return None;
        }
        let slot = self.slot_pool.get(record.active)?.get(slot_index)?;
        let parent = self.nodes.id_at(locator.parent_slot())?;
        let parent_locator = self.nodes.get(parent)?;
        if parent_locator.scope_index() != locator.scope_index()
            || (parent != record.scope_root
                && usize::from(parent_locator.slot_index()) >= slot_index)
        {
            return None;
        }
        let kind = SlotKind::from_raw(slot.kind)?;
        let local_key = LocalNodeKey {
            key: slot.key,
            is_row_keyed: slot.flags & SlotFlags::ROW_KEYED != 0,
        };
        let mounted_scope = self.committed_mount_at(scope, slot_index as u16);
        Some(NodeView::new(
            id,
            locator,
            scope,
            parent,
            local_key,
            kind,
            mounted_scope,
        ))
    }

    /// Resolves a committed mount overlay without allocating a complete declaration snapshot.
    fn committed_mount_at(&self, scope: ScopeId, slot_index: u16) -> Option<ScopeId> {
        let record = self.scopes.get(scope)?;
        let base = record
            .committed
            .payloads
            .mounts()
            .iter()
            .find(|mount| mount.slot_index() == u32::from(slot_index))
            .copied();
        let overlay = self.mount_overrides.get(&scope);
        let effective = overlay
            .and_then(|changes| {
                changes
                    .added
                    .iter()
                    .find(|mount| mount.slot_index() == u32::from(slot_index))
                    .copied()
            })
            .or_else(|| {
                base.filter(|mount| !overlay.is_some_and(|changes| changes.removed.contains(mount)))
            })?;
        (effective.component_id().is_none() && effective.child_scope().is_defined())
            .then_some(effective.child_scope())
    }
}
