// @author kongweiguang

//! Read-only mount queries over committed scope declarations.

use super::Kernel;
use crate::payload::MountDescriptor;
use kpui_types::{NodeId, ScopeId};

impl Kernel {
    /// Returns the current committed mount revision used to reject stale transfers.
    #[must_use]
    pub const fn mount_revision(&self) -> u64 {
        self.mount_revision
    }

    /// Returns the committed mount declaration snapshot for one live scope without layout geometry.
    ///
    /// `component_id == Some(_)` identifies component-owned scope slots; those descriptors have
    /// no transferable explicit child scope and are filtered out by `mounted_child`.
    #[must_use]
    pub fn committed_mounts(&self, scope: ScopeId) -> Option<Vec<MountDescriptor>> {
        let record = self.scopes.get(scope)?;
        let mut mounts = record.committed.payloads.mounts().to_vec();
        if let Some(overlay) = self.mount_overrides.get(&scope) {
            mounts.retain(|mount| !overlay.removed.contains(mount));
            for mount in &overlay.added {
                if !mounts.contains(mount) {
                    mounts.push(*mount);
                }
            }
        }
        Some(mounts)
    }

    /// Resolves an explicit mount descriptor to its live child scope.
    #[must_use]
    pub fn mounted_child(&self, mount: MountDescriptor) -> Option<ScopeId> {
        if mount.component_id().is_some() || !mount.child_scope().is_defined() {
            return None;
        }
        self.scopes
            .get(mount.child_scope())
            .map(|_| mount.child_scope())
    }

    /// Returns the live host node for a committed child scope, if it has a parent mount.
    #[must_use]
    pub fn parent_mount(&self, child: ScopeId) -> Option<NodeId> {
        let record = self.scopes.get(child)?;
        if record.parent_mount.is_defined() {
            return Some(record.parent_mount);
        }
        self.nodes.iter().find_map(|(node, _)| {
            self.node(node)
                .filter(|view| view.mounted_scope() == Some(child))
                .map(|_| node)
        })
    }
}
