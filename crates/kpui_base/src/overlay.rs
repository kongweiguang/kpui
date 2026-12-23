// @author kongweiguang

//! Nested overlay dismissal, modal focus trapping, and saved focus return targets.

use crate::focus_nav::{FocusPath, FocusTarget, FocusTrap};
use crate::keymap::KeyContextFlags;

/// Unstyled category that controls overlay dismissal and focus behavior.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OverlayKind {
    /// Traps focus and blocks hit testing behind the dialog.
    ModalDialog,
    /// Dismisses on Escape and outside press.
    DismissiblePopover,
    /// Dismisses on Escape and outside press.
    ContextMenu,
    /// Does not capture focus or consume Escape.
    PassiveTooltip,
}

/// Result from handling Escape against the active input context.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum EscapeOutcome {
    /// The active IME composition owns Escape.
    CancelIme,
    /// One dismissible overlay was removed.
    Dismissed {
        /// Kind of overlay that was removed.
        kind: OverlayKind,
        /// Saved focus target to resolve after the overlay closes.
        restore_focus: Option<FocusTarget>,
    },
    /// No dismissible overlay was present.
    Unhandled,
}

/// Result from an outside pointer press.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OutsidePressOutcome {
    /// One popover or context menu was removed.
    Dismissed(OverlayKind),
    /// A modal overlay blocks the background press.
    BlockedByModal,
    /// No dismissible overlay matched the press.
    Ignored,
}

#[derive(Clone, Debug)]
struct OverlayEntry {
    kind: OverlayKind,
    saved_focus: Option<FocusTarget>,
    focus_trap: Option<FocusTrap>,
}

/// LIFO overlay registry with transparent passive tooltips.
#[derive(Clone, Debug, Default)]
pub struct OverlayStack {
    entries: Vec<OverlayEntry>,
}

impl OverlayStack {
    /// Creates an empty overlay stack.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Pushes a non-modal overlay; tooltips deliberately discard focus return state.
    pub fn push(&mut self, kind: OverlayKind, saved_focus: Option<FocusTarget>) -> bool {
        if kind == OverlayKind::ModalDialog {
            return false;
        }
        self.entries.push(OverlayEntry {
            kind,
            saved_focus: (kind != OverlayKind::PassiveTooltip)
                .then_some(saved_focus)
                .flatten(),
            focus_trap: None,
        });
        true
    }

    /// Pushes a modal overlay with its required focus trap and return target.
    pub fn push_modal(&mut self, trap: FocusTrap, saved_focus: Option<FocusTarget>) {
        self.entries.push(OverlayEntry {
            kind: OverlayKind::ModalDialog,
            saved_focus,
            focus_trap: Some(trap),
        });
    }

    /// Handles Escape by cancelling IME first, then removing the topmost dismissible overlay.
    pub fn handle_escape(&mut self, active_context: KeyContextFlags) -> EscapeOutcome {
        if active_context.satisfies(KeyContextFlags::IME_COMPOSING) {
            return EscapeOutcome::CancelIme;
        }
        let Some(index) = self.entries.iter().rposition(|entry| {
            matches!(
                entry.kind,
                OverlayKind::ModalDialog
                    | OverlayKind::DismissiblePopover
                    | OverlayKind::ContextMenu
            )
        }) else {
            return EscapeOutcome::Unhandled;
        };
        let entry = self.entries.remove(index);
        EscapeOutcome::Dismissed {
            kind: entry.kind,
            restore_focus: entry.saved_focus,
        }
    }

    /// Dismisses the topmost popover or context menu on an outside press.
    pub fn outside_press(&mut self) -> OutsidePressOutcome {
        let Some(index) = self.entries.iter().rposition(|entry| {
            matches!(
                entry.kind,
                OverlayKind::DismissiblePopover | OverlayKind::ContextMenu
            )
        }) else {
            return if self.has_modal() {
                OutsidePressOutcome::BlockedByModal
            } else {
                OutsidePressOutcome::Ignored
            };
        };
        let entry = self.entries.remove(index);
        OutsidePressOutcome::Dismissed(entry.kind)
    }

    /// Returns whether any modal overlay blocks background hit testing.
    #[must_use]
    pub fn blocks_background_hit_testing(&self) -> bool {
        self.has_modal()
    }

    /// Returns whether a path is within the topmost active modal subtree.
    #[must_use]
    pub fn allows_hit_test(&self, target: &FocusPath) -> bool {
        self.focus_trap()
            .is_none_or(|trap| target.is_within(&trap.root))
    }

    /// Returns the topmost modal trap, skipping non-modal overlays.
    #[must_use]
    pub fn focus_trap(&self) -> Option<&FocusTrap> {
        self.entries
            .iter()
            .rev()
            .find_map(|entry| entry.focus_trap.as_ref())
    }

    /// Returns the effective framework key context for the stack.
    #[must_use]
    pub fn context_flags(&self) -> KeyContextFlags {
        KeyContextFlags::GLOBAL
            .with(KeyContextFlags::OVERLAY_OPEN, !self.entries.is_empty())
            .with(KeyContextFlags::MODAL_TRAPPED, self.has_modal())
    }

    /// Returns the number of currently registered overlays.
    #[must_use]
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// Returns whether no overlays are registered.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// Returns whether any modal dialog is present.
    fn has_modal(&self) -> bool {
        self.entries
            .iter()
            .any(|entry| entry.kind == OverlayKind::ModalDialog)
    }
}

/// Dialog wrapper that always installs a modal focus trap.
#[derive(Clone, Debug)]
pub struct DialogBase {
    trap: FocusTrap,
    saved_focus: Option<FocusTarget>,
}

impl DialogBase {
    /// Creates a dialog with its focus trap and optional return target.
    #[must_use]
    pub fn new(trap: FocusTrap, saved_focus: Option<FocusTarget>) -> Self {
        Self { trap, saved_focus }
    }

    /// Pushes this dialog and activates modal hit-test blocking.
    pub fn open(&self, stack: &mut OverlayStack) {
        stack.push_modal(self.trap.clone(), self.saved_focus.clone());
    }
}

/// Dismissible popover wrapper with no visual or platform policy.
#[derive(Clone, Copy, Debug, Default)]
pub struct PopoverBase;

impl PopoverBase {
    /// Creates a popover behavior wrapper.
    #[must_use]
    pub const fn new() -> Self {
        Self
    }

    /// Pushes a popover with an optional focus return target.
    pub fn open(&self, stack: &mut OverlayStack, saved_focus: Option<FocusTarget>) -> bool {
        stack.push(OverlayKind::DismissiblePopover, saved_focus)
    }
}

/// Dismissible context-menu wrapper with no visual or platform policy.
#[derive(Clone, Copy, Debug, Default)]
pub struct ContextMenuBase;

impl ContextMenuBase {
    /// Creates a context-menu behavior wrapper.
    #[must_use]
    pub const fn new() -> Self {
        Self
    }

    /// Pushes a context menu with an optional focus return target.
    pub fn open(&self, stack: &mut OverlayStack, saved_focus: Option<FocusTarget>) -> bool {
        stack.push(OverlayKind::ContextMenu, saved_focus)
    }
}
