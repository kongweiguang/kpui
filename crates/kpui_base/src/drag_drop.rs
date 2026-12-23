// @author kongweiguang

//! Cancellable in-window drag transactions and external file-drop coordination.

use kpui_platform::PointerButton;
use kpui_types::{NodeId, Point, Px, WindowId};

use crate::atoms::CaptureLease;

/// Kind of in-window drag transaction.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DragKind {
    /// Resize a splitter-controlled region.
    Splitter,
    /// Move a floating panel or dock item.
    Panel,
}

/// Reason an active interaction was cancelled.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DragCancelReason {
    /// The host revoked pointer capture.
    PointerCaptureLost,
    /// Escape cancelled the current operation.
    Escape,
    /// The owning control became disabled.
    Disabled,
    /// The owning node left the retained tree.
    Unmounted,
}

/// Completed in-window drag transaction.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DragCommit {
    /// Drag operation category.
    pub kind: DragKind,
    /// Node that owned the operation.
    pub owner: NodeId,
    /// Initial pointer position.
    pub start: Point<Px>,
    /// Final pointer position.
    pub end: Point<Px>,
}

/// Completed external file-drop transaction.
#[derive(Clone, Debug, PartialEq)]
pub struct ExternalFileDrop {
    /// Window that received the files.
    pub window: WindowId,
    /// Host-provided file identifiers or paths.
    pub files: Box<[String]>,
    /// Position where the drop completed.
    pub position: Point<Px>,
}

#[derive(Clone, Debug)]
enum ActiveInteraction {
    Internal {
        capture: CaptureLease,
        kind: DragKind,
        start: Point<Px>,
        current: Point<Px>,
    },
    External {
        window: WindowId,
        files: Box<[String]>,
        current: Point<Px>,
    },
}

/// Owns at most one drag or file-drop transaction and tears it down on every abort path.
#[derive(Clone, Debug, Default)]
pub struct DragDropCoordinator {
    active: Option<ActiveInteraction>,
}

impl DragDropCoordinator {
    /// Creates an idle drag and drop coordinator.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Starts an in-window splitter or panel transaction and acquires pointer capture.
    pub fn begin(
        &mut self,
        window: WindowId,
        owner: NodeId,
        button: PointerButton,
        kind: DragKind,
        origin: Point<Px>,
    ) -> Option<CaptureLease> {
        if self.active.is_some() {
            return None;
        }
        let capture = CaptureLease {
            window,
            owner,
            button,
        };
        self.active = Some(ActiveInteraction::Internal {
            capture,
            kind,
            start: origin,
            current: origin,
        });
        Some(capture)
    }

    /// Starts an external file drag when at least one file was supplied.
    pub fn begin_external_files(
        &mut self,
        window: WindowId,
        files: impl IntoIterator<Item = String>,
        position: Point<Px>,
    ) -> bool {
        if self.active.is_some() {
            return false;
        }
        let files: Vec<_> = files.into_iter().collect();
        if files.is_empty() {
            return false;
        }
        self.active = Some(ActiveInteraction::External {
            window,
            files: files.into_boxed_slice(),
            current: position,
        });
        true
    }

    /// Updates the current pointer position for either active interaction type.
    pub fn update(&mut self, position: Point<Px>) -> bool {
        match self.active.as_mut() {
            Some(ActiveInteraction::Internal { current, .. })
            | Some(ActiveInteraction::External { current, .. }) => {
                *current = position;
                true
            }
            None => false,
        }
    }

    /// Commits the active in-window transaction on its captured button release.
    pub fn commit_button(&mut self, button: PointerButton) -> Option<DragCommit> {
        let active = self.active.take()?;
        match active {
            ActiveInteraction::Internal {
                capture,
                kind,
                start,
                current,
            } if capture.button == button => Some(DragCommit {
                kind,
                owner: capture.owner,
                start,
                end: current,
            }),
            other => {
                self.active = Some(other);
                None
            }
        }
    }

    /// Commits an active external file drop and returns its paths and final position.
    pub fn commit_external_files(&mut self) -> Option<ExternalFileDrop> {
        let active = self.active.take()?;
        match active {
            ActiveInteraction::External {
                window,
                files,
                current,
            } => Some(ExternalFileDrop {
                window,
                files,
                position: current,
            }),
            other => {
                self.active = Some(other);
                None
            }
        }
    }

    /// Cancels the active transaction regardless of its kind.
    pub fn cancel(&mut self, _reason: DragCancelReason) -> bool {
        self.active.take().is_some()
    }

    /// Cancels an active transaction whose window loses pointer capture.
    pub fn pointer_capture_lost(&mut self, window: WindowId) -> bool {
        let belongs = match self.active.as_ref() {
            Some(ActiveInteraction::Internal { capture, .. }) => capture.window == window,
            Some(ActiveInteraction::External { window: owner, .. }) => *owner == window,
            None => false,
        };
        belongs && self.cancel(DragCancelReason::PointerCaptureLost)
    }

    /// Cancels a transaction when its internal owner becomes disabled.
    pub fn set_enabled(&mut self, owner: NodeId, enabled: bool) -> bool {
        if enabled {
            return false;
        }
        let belongs = matches!(
            self.active,
            Some(ActiveInteraction::Internal { capture, .. }) if capture.owner == owner
        );
        belongs && self.cancel(DragCancelReason::Disabled)
    }

    /// Cancels an internal transaction when its owner is unmounted.
    pub fn unmount(&mut self, owner: NodeId) -> bool {
        let belongs = matches!(
            self.active,
            Some(ActiveInteraction::Internal { capture, .. }) if capture.owner == owner
        );
        belongs && self.cancel(DragCancelReason::Unmounted)
    }

    /// Cancels the current operation in response to Escape.
    pub fn escape(&mut self) -> bool {
        self.cancel(DragCancelReason::Escape)
    }

    /// Returns whether any internal or external interaction is active.
    #[must_use]
    pub fn is_active(&self) -> bool {
        self.active.is_some()
    }

    /// Returns whether an in-window drag is active.
    #[must_use]
    pub fn is_internal_active(&self) -> bool {
        matches!(self.active, Some(ActiveInteraction::Internal { .. }))
    }
}
