// @author kongweiguang

//! Serializable multi-pane split and tabbed docking component family (zero internal Cargo features, linked on demand).

use core::num::NonZeroU64;
use kpui_types::ScopeId;

mod layout;
mod snapshot;
mod snapshot_wire;
mod transfer;
mod tree;

pub use layout::PaneRect;
pub use snapshot::{
    CollapsedEdgeMemory, DockSnapshot, PanelDescriptor, SnapshotNode, SnapshotNodeKind,
    restore_from_snapshot,
};
pub use snapshot_wire::{decode_snapshot, encode_snapshot};
pub use tree::{DockEdge, DockError, DockNode, DockNodeId, DockTree};

#[cfg(test)]
mod tests;

/// Persistent business identifier for a dock panel across sessions (distinct from runtime-only `ScopeId`).
#[repr(transparent)]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct PanelId(NonZeroU64);

impl PanelId {
    /// Constructs a non-zero persistent panel ID; returns `None` for `0`.
    #[inline]
    #[must_use]
    pub const fn new(raw: u64) -> Option<Self> {
        match NonZeroU64::new(raw) {
            Some(nz) => Some(Self(nz)),
            None => None,
        }
    }

    /// Returns the underlying non-zero 64-bit value.
    #[inline]
    #[must_use]
    pub const fn value(self) -> u64 {
        self.0.get()
    }
}

/// Split axis for a dock container.
#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum SplitAxis {
    /// Side-by-side horizontal split.
    Horizontal,
    /// Stacked vertical split.
    Vertical,
}

/// Dock tab descriptor (Seam Builder pattern with private fields):
/// holds the target panel's persistent runtime `ScopeId` so drag-and-drop reparenting moves only the mount slot without unmounting or rebuilding component state.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DockTab {
    panel_id: Option<PanelId>,
    panel_scope: ScopeId,
    title_id: u32,
}

impl DockTab {
    /// Constructs a dock tab descriptor bound to a mounted `panel_scope`.
    #[must_use]
    pub const fn new(panel_scope: ScopeId, title_id: u32) -> Self {
        Self {
            panel_id: None,
            panel_scope,
            title_id,
        }
    }

    /// Attaches a stable `PanelId` for layout persistence and restoration.
    #[must_use]
    pub const fn with_panel_id(mut self, panel_id: PanelId) -> Self {
        self.panel_id = Some(panel_id);
        self
    }

    /// Returns the optional persistent panel ID.
    #[must_use]
    pub const fn panel_id(&self) -> Option<PanelId> {
        self.panel_id
    }

    /// Returns the mounted component scope handle for the current session.
    #[must_use]
    pub const fn panel_scope(&self) -> ScopeId {
        self.panel_scope
    }

    /// Returns the tab title text resource or local payload index.
    #[must_use]
    pub const fn title_id(&self) -> u32 {
        self.title_id
    }
}
