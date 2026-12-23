// @author kongweiguang
#![deny(unsafe_code)]

//! Checkbox and radio selection models backed by unstyled semantic controls.

use kpui_base::{CheckboxBase, CheckboxState};
use kpui_kernel::SlotWriter;
use kpui_types::{NodeKey, StyleId};
/// Binary checkbox model that preserves `kpui_base` checked and mixed semantics.
#[non_exhaustive]
#[derive(Clone, Debug)]
pub struct Checkbox {
    label: String,
    disabled: bool,
    behavior: CheckboxBase,
}

impl Checkbox {
    /// Creates an unchecked checkbox with the supplied label.
    #[must_use]
    pub fn new(label: impl Into<String>) -> Self {
        Self {
            label: label.into(),
            disabled: false,
            behavior: CheckboxBase::new(),
        }
    }

    /// Sets checked state while clearing any mixed marker.
    #[must_use]
    pub fn with_checked(mut self, checked: bool) -> Self {
        self.set_checked(checked);
        self
    }

    /// Sets the mixed state while clearing a checked value.
    #[must_use]
    pub fn with_mixed(mut self, mixed: bool) -> Self {
        if mixed {
            self.behavior.set_state(CheckboxState::Mixed);
        }
        self
    }

    /// Returns whether the checkbox is checked.
    #[must_use]
    pub const fn is_checked(&self) -> bool {
        self.behavior.is_checked()
    }

    /// Returns whether the checkbox represents a mixed value.
    #[must_use]
    pub const fn is_mixed(&self) -> bool {
        self.behavior.is_mixed()
    }

    /// Sets checked state and removes mixed-state semantics.
    pub fn set_checked(&mut self, checked: bool) {
        let state = if checked {
            CheckboxState::Checked
        } else {
            CheckboxState::Unchecked
        };
        self.behavior.set_state(state);
    }

    /// Toggles the binary state unless the control is disabled.
    pub fn toggle(&mut self) -> bool {
        if !self.disabled {
            self.set_checked(!self.is_checked());
        }
        self.is_checked()
    }

    /// Sets disabled state and cancels any active capture.
    #[must_use]
    pub fn with_disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self.behavior.button_mut().set_disabled(disabled);
        self
    }

    /// Emits a state marker and the checkbox label through styled slots.
    pub fn emit(&self, writer: &mut SlotWriter, key: NodeKey, style: StyleId) {
        writer.begin_container(key, style);
        let marker = if self.is_checked() { "[x] " } else { "[ ] " };
        writer.text_styled(key.child(1), style, marker);
        writer.text_styled(key.child(2), style, &self.label);
        writer.end();
    }
}

/// Mutually exclusive radio row with explicit selection and disabled state.
#[non_exhaustive]
#[derive(Clone, Debug)]
pub struct RadioOption {
    label: String,
    selected: bool,
    disabled: bool,
}

impl RadioOption {
    /// Creates one radio option in the unselected state.
    #[must_use]
    pub fn new(label: impl Into<String>) -> Self {
        Self {
            label: label.into(),
            selected: false,
            disabled: false,
        }
    }

    /// Sets the initial selection state.
    #[must_use]
    pub const fn with_selected(mut self, selected: bool) -> Self {
        self.selected = selected;
        self
    }

    /// Sets whether this option can be selected.
    #[must_use]
    pub const fn with_disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    /// Returns the option label.
    #[must_use]
    pub fn label(&self) -> &str {
        &self.label
    }

    /// Returns whether this option is selected.
    #[must_use]
    pub const fn is_selected(&self) -> bool {
        self.selected
    }

    /// Selects this option unless disabled and reports whether selection changed.
    pub fn select(&mut self) -> bool {
        if self.disabled || self.selected {
            return false;
        }
        self.selected = true;
        true
    }

    /// Emits a selection marker followed by its styled label.
    pub fn emit(&self, writer: &mut SlotWriter, key: NodeKey, style: StyleId) {
        writer.begin_container(key, style);
        let marker = if self.selected { "(*) " } else { "( ) " };
        writer.text_styled(key.child(1), style, marker);
        writer.text_styled(key.child(2), style, &self.label);
        writer.end();
    }
}
