// @author kongweiguang

//! Semantic control states layered over the common capture-safe button primitive.

use kpui_platform::PointerButton;
use kpui_types::{NodeId, Point, Px, WindowId};

use super::{
    AccessibleMeta, AccessibleStates, ButtonBase, CaptureLease, PointerOutcome, SemanticRole,
};
use crate::drag_drop::{DragCancelReason, DragCommit, DragDropCoordinator, DragKind};

/// Toggle button state that changes only after a valid captured click.
#[derive(Clone, Debug, Default)]
pub struct ToggleBase {
    button: ButtonBase,
    pressed: bool,
}

impl ToggleBase {
    /// Creates a toggle in its unpressed state.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Returns mutable access to shared pointer behavior.
    pub fn button_mut(&mut self) -> &mut ButtonBase {
        &mut self.button
    }

    /// Starts a captured pointer gesture.
    pub fn pointer_down(
        &mut self,
        window: WindowId,
        owner: NodeId,
        button: PointerButton,
        inside: bool,
    ) -> Option<CaptureLease> {
        self.button.pointer_down(window, owner, button, inside)
    }

    /// Returns the current toggle value.
    #[must_use]
    pub const fn is_pressed(&self) -> bool {
        self.pressed
    }

    /// Sets the toggle value from its owning state model.
    pub fn set_pressed(&mut self, pressed: bool) {
        self.pressed = pressed;
    }

    /// Applies a click transition and toggles the value on activation.
    pub fn pointer_up(&mut self, button: PointerButton, inside: bool) -> PointerOutcome {
        let outcome = self.button.pointer_up(button, inside);
        if outcome.clicked {
            self.pressed = !self.pressed;
        }
        outcome
    }

    /// Builds current toggle semantics with its computed accessible name.
    #[must_use]
    pub fn accessible_meta(&self, name: impl Into<String>) -> AccessibleMeta {
        let states = AccessibleStates::default().with(AccessibleStates::CHECKED, self.pressed);
        self.button
            .accessible_meta_for(SemanticRole::ToggleButton, name, states)
    }
}

/// Checkbox state with explicit mixed-value semantics.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CheckboxState {
    /// No checkbox value is selected.
    Unchecked,
    /// The checkbox value is selected.
    Checked,
    /// The checkbox represents a mixed or indeterminate value.
    Mixed,
}

/// Checkbox state with explicit mixed-value semantics.
#[derive(Clone, Debug, Default)]
pub struct CheckboxBase {
    button: ButtonBase,
    checked: bool,
    mixed: bool,
}

impl CheckboxBase {
    /// Creates an unchecked, non-mixed checkbox.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Returns mutable access to shared pointer behavior.
    pub fn button_mut(&mut self) -> &mut ButtonBase {
        &mut self.button
    }

    /// Starts a captured pointer gesture.
    pub fn pointer_down(
        &mut self,
        window: WindowId,
        owner: NodeId,
        button: PointerButton,
        inside: bool,
    ) -> Option<CaptureLease> {
        self.button.pointer_down(window, owner, button, inside)
    }

    /// Returns whether the checkbox is checked.
    #[must_use]
    pub const fn is_checked(&self) -> bool {
        self.checked
    }

    /// Returns whether the checkbox currently represents a mixed value.
    #[must_use]
    pub const fn is_mixed(&self) -> bool {
        self.mixed
    }

    /// Sets the checked and mixed flags from one mutually exclusive state.
    pub fn set_state(&mut self, state: CheckboxState) {
        self.checked = state == CheckboxState::Checked;
        self.mixed = state == CheckboxState::Mixed;
    }

    /// Toggles a valid click and clears mixed state.
    pub fn pointer_up(&mut self, button: PointerButton, inside: bool) -> PointerOutcome {
        let outcome = self.button.pointer_up(button, inside);
        if outcome.clicked {
            self.checked = !self.checked;
            self.mixed = false;
        }
        outcome
    }

    /// Builds current checkbox semantics with its computed accessible name.
    #[must_use]
    pub fn accessible_meta(&self, name: impl Into<String>) -> AccessibleMeta {
        let states = AccessibleStates::default()
            .with(AccessibleStates::CHECKED, self.checked)
            .with(AccessibleStates::MIXED, self.mixed);
        self.button
            .accessible_meta_for(SemanticRole::Checkbox, name, states)
    }
}

/// Tab behavior that selects on activation and never deselects itself.
#[derive(Clone, Debug, Default)]
pub struct TabBase {
    button: ButtonBase,
    selected: bool,
}

impl TabBase {
    /// Creates an unselected tab.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Returns mutable access to shared pointer behavior.
    pub fn button_mut(&mut self) -> &mut ButtonBase {
        &mut self.button
    }

    /// Starts a captured pointer gesture.
    pub fn pointer_down(
        &mut self,
        window: WindowId,
        owner: NodeId,
        button: PointerButton,
        inside: bool,
    ) -> Option<CaptureLease> {
        self.button.pointer_down(window, owner, button, inside)
    }

    /// Returns whether this tab is selected.
    #[must_use]
    pub const fn is_selected(&self) -> bool {
        self.selected
    }

    /// Sets selected state from the owning tab list.
    pub fn set_selected(&mut self, selected: bool) {
        self.selected = selected;
    }

    /// Selects this tab after a valid captured click.
    pub fn pointer_up(&mut self, button: PointerButton, inside: bool) -> PointerOutcome {
        let outcome = self.button.pointer_up(button, inside);
        if outcome.clicked {
            self.selected = true;
        }
        outcome
    }

    /// Builds current tab semantics with its computed accessible name.
    #[must_use]
    pub fn accessible_meta(&self, name: impl Into<String>) -> AccessibleMeta {
        let states = AccessibleStates::default().with(AccessibleStates::SELECTED, self.selected);
        self.button
            .accessible_meta_for(SemanticRole::Tab, name, states)
    }
}

/// Menu entry behavior with optional checkable selection state.
#[derive(Clone, Debug, Default)]
pub struct MenuItemBase {
    button: ButtonBase,
    checkable: bool,
    checked: bool,
}

impl MenuItemBase {
    /// Creates a non-checkable menu item.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Returns mutable access to shared pointer behavior.
    pub fn button_mut(&mut self) -> &mut ButtonBase {
        &mut self.button
    }

    /// Starts a captured pointer gesture.
    pub fn pointer_down(
        &mut self,
        window: WindowId,
        owner: NodeId,
        button: PointerButton,
        inside: bool,
    ) -> Option<CaptureLease> {
        self.button.pointer_down(window, owner, button, inside)
    }

    /// Sets whether click activation toggles the checked value.
    pub fn set_checkable(&mut self, checkable: bool) {
        self.checkable = checkable;
    }

    /// Returns the current checked value.
    #[must_use]
    pub const fn is_checked(&self) -> bool {
        self.checked
    }

    /// Sets the checked value from the owning menu model.
    pub fn set_checked(&mut self, checked: bool) {
        self.checked = checked;
    }

    /// Toggles check state after a valid click when this item is checkable.
    pub fn pointer_up(&mut self, button: PointerButton, inside: bool) -> PointerOutcome {
        let outcome = self.button.pointer_up(button, inside);
        if outcome.clicked && self.checkable {
            self.checked = !self.checked;
        }
        outcome
    }

    /// Builds current menu semantics with its computed accessible name.
    #[must_use]
    pub fn accessible_meta(&self, name: impl Into<String>) -> AccessibleMeta {
        let states = AccessibleStates::default().with(AccessibleStates::CHECKED, self.checked);
        self.button
            .accessible_meta_for(SemanticRole::MenuItem, name, states)
    }
}

/// Splitter drag behavior backed by the shared cancellable drag transaction.
#[derive(Clone, Debug, Default)]
pub struct SplitterBase {
    disabled: bool,
    drag: DragDropCoordinator,
}

impl SplitterBase {
    /// Creates an enabled splitter with no active drag.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Starts a splitter transaction and acquires pointer capture.
    pub fn pointer_down(
        &mut self,
        window: WindowId,
        owner: NodeId,
        button: PointerButton,
        origin: Point<Px>,
    ) -> Option<CaptureLease> {
        if self.disabled {
            return None;
        }
        self.drag
            .begin(window, owner, button, DragKind::Splitter, origin)
    }

    /// Updates the active splitter position.
    pub fn pointer_move(&mut self, position: Point<Px>) -> bool {
        self.drag.update(position)
    }

    /// Commits the splitter transaction on a matching release.
    pub fn pointer_up(&mut self, button: PointerButton) -> Option<DragCommit> {
        self.drag.commit_button(button)
    }

    /// Cancels an active splitter drag on capture loss.
    pub fn pointer_capture_lost(&mut self, window: WindowId) -> bool {
        self.drag.pointer_capture_lost(window)
    }

    /// Disables the splitter and immediately cancels its active drag.
    pub fn set_disabled(&mut self, disabled: bool) -> bool {
        self.disabled = disabled;
        if disabled {
            self.drag.cancel(DragCancelReason::Disabled)
        } else {
            false
        }
    }

    /// Cancels the current splitter transaction on Escape.
    pub fn escape(&mut self) -> bool {
        self.drag.escape()
    }

    /// Cancels the drag if its owner node is unmounted.
    pub fn unmount(&mut self, owner: NodeId) -> bool {
        self.drag.unmount(owner)
    }

    /// Returns whether a splitter drag is active.
    #[must_use]
    pub fn is_active(&self) -> bool {
        self.drag.is_internal_active()
    }

    /// Builds splitter semantics with its computed accessible name.
    #[must_use]
    pub fn accessible_meta(&self, name: impl Into<String>) -> AccessibleMeta {
        AccessibleMeta::new(SemanticRole::Splitter, name)
            .with_state(AccessibleStates::DISABLED, self.disabled)
            .with_state(AccessibleStates::ACTIVE, self.is_active())
            .with_state(AccessibleStates::FOCUSABLE, !self.disabled)
    }
}
