// @author kongweiguang

//! Unstyled interaction foundations for semantic atoms, focus, overlays, positioning, and key chords.

#![deny(unsafe_code)]

pub mod atoms;
pub mod drag_drop;
pub mod focus_nav;
pub mod keymap;
pub mod overlay;
pub mod positioner;

pub use atoms::{
    AccessibleMeta, AccessibleStates, ButtonBase, CaptureLease, CheckboxBase, CheckboxState,
    MenuItemBase, PointerOutcome, SemanticRole, SplitterBase, TabBase, ToggleBase,
};
pub use drag_drop::{
    DragCancelReason, DragCommit, DragDropCoordinator, DragKind, ExternalFileDrop,
};
pub use focus_nav::{
    FocusDirection, FocusGroup, FocusGroupKind, FocusNavigator, FocusPath, FocusPolicy,
    FocusTarget, FocusTrap,
};
pub use keymap::{
    CHORD_TIMEOUT_MS, ChordKeymap, ChordMatchResult, KeyBinding, KeyBindingSource, KeyChord,
    KeyContextFlags, KeyContextPredicate, KeyStroke, RouteDisposition,
};
pub use overlay::{
    ContextMenuBase, DialogBase, EscapeOutcome, OutsidePressOutcome, OverlayKind, OverlayStack,
    PopoverBase,
};
pub use positioner::{AnchorCollisionPolicy, AnchoredPositioner, Placement, PositionResult};

#[cfg(test)]
mod tests;
