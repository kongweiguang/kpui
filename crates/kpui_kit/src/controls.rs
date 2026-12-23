// @author kongweiguang
#![deny(unsafe_code)]

//! Monomorphic desktop control models that emit styled slots through `SlotWriter`.

mod selection;
pub use selection::{Checkbox, RadioOption};

use kpui_base::{ButtonBase, CaptureLease, PointerOutcome, SplitterBase, ToggleBase};
use kpui_kernel::SlotWriter;
use kpui_platform::PointerButton;
use kpui_types::{NodeId, NodeKey, Point, Px, StyleId, WindowId};

/// Capture-safe text button with explicit disabled state.
#[non_exhaustive]
#[derive(Clone, Debug)]
pub struct Button {
    label: String,
    disabled: bool,
    behavior: ButtonBase,
}

impl Button {
    /// Creates an enabled desktop button with a stable owned label.
    #[must_use]
    pub fn new(label: impl Into<String>) -> Self {
        Self {
            label: label.into(),
            disabled: false,
            behavior: ButtonBase::new(),
        }
    }

    /// Sets the disabled state and cancels any active pointer capture.
    #[must_use]
    pub fn with_disabled(mut self, disabled: bool) -> Self {
        self.set_disabled(disabled);
        self
    }

    /// Returns the button label.
    #[must_use]
    pub fn label(&self) -> &str {
        &self.label
    }

    /// Returns whether activation is disabled.
    #[must_use]
    pub const fn is_disabled(&self) -> bool {
        self.disabled
    }

    /// Updates disabled state and immediately cancels a captured press if needed.
    pub fn set_disabled(&mut self, disabled: bool) -> PointerOutcome {
        self.disabled = disabled;
        self.behavior.set_disabled(disabled)
    }

    /// Starts a capture-backed pointer interaction.
    pub fn pointer_down(
        &mut self,
        window: WindowId,
        owner: NodeId,
        button: PointerButton,
        inside: bool,
    ) -> Option<CaptureLease> {
        self.behavior.pointer_down(window, owner, button, inside)
    }

    /// Ends the matching pointer interaction and reports whether it activated.
    pub fn pointer_up(&mut self, button: PointerButton, inside: bool) -> PointerOutcome {
        self.behavior.pointer_up(button, inside)
    }

    /// Reports whether a keyboard or semantic activation is currently allowed.
    #[must_use]
    pub const fn can_activate(&self) -> bool {
        !self.disabled
    }

    /// Emits a container and one styled text slot without a generic view return type.
    pub fn emit(&self, writer: &mut SlotWriter, key: NodeKey, style: StyleId) {
        writer.begin_container(key, style);
        writer.text_styled(key.child(1), style, &self.label);
        writer.end();
    }
}

/// Compact icon action with a separate accessible label.
#[non_exhaustive]
#[derive(Clone, Debug)]
pub struct IconButton {
    icon: String,
    label: String,
    button: Button,
}

impl IconButton {
    /// Creates an icon button while retaining a readable action name.
    #[must_use]
    pub fn new(icon: impl Into<String>, label: impl Into<String>) -> Self {
        let label = label.into();
        Self {
            icon: icon.into(),
            button: Button::new(label.clone()),
            label,
        }
    }

    /// Returns the icon text or glyph descriptor.
    #[must_use]
    pub fn icon(&self) -> &str {
        &self.icon
    }

    /// Returns the accessible action label.
    #[must_use]
    pub fn label(&self) -> &str {
        &self.label
    }

    /// Sets the disabled state.
    #[must_use]
    pub fn with_disabled(mut self, disabled: bool) -> Self {
        self.button = self.button.with_disabled(disabled);
        self
    }

    /// Reports whether semantic activation is available.
    #[must_use]
    pub const fn can_activate(&self) -> bool {
        self.button.can_activate()
    }

    /// Emits the icon glyph as a styled text payload in one container.
    pub fn emit(&self, writer: &mut SlotWriter, key: NodeKey, style: StyleId) {
        writer.begin_container(key, style);
        writer.text_styled(key.child(1), style, &self.icon);
        writer.end();
    }
}

/// Two-state switch model backed by the unstyled toggle interaction primitive.
#[non_exhaustive]
#[derive(Clone, Debug)]
pub struct ToggleSwitch {
    label: String,
    disabled: bool,
    behavior: ToggleBase,
}

impl ToggleSwitch {
    /// Creates a switch in the off state.
    #[must_use]
    pub fn new(label: impl Into<String>) -> Self {
        Self {
            label: label.into(),
            disabled: false,
            behavior: ToggleBase::new(),
        }
    }

    /// Sets initial switch state.
    #[must_use]
    pub fn with_checked(mut self, checked: bool) -> Self {
        self.behavior.set_pressed(checked);
        self
    }

    /// Returns the current switch state.
    #[must_use]
    pub const fn is_checked(&self) -> bool {
        self.behavior.is_pressed()
    }

    /// Sets switch state from its owning model.
    pub fn set_checked(&mut self, checked: bool) {
        self.behavior.set_pressed(checked);
    }

    /// Toggles the value unless the switch is disabled.
    pub fn toggle(&mut self) -> bool {
        if self.disabled {
            return self.is_checked();
        }
        self.set_checked(!self.is_checked());
        self.is_checked()
    }

    /// Sets disabled state and cancels an active pointer gesture.
    #[must_use]
    pub fn with_disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self.behavior.button_mut().set_disabled(disabled);
        self
    }

    /// Emits the state marker and visible label as styled text slots.
    pub fn emit(&self, writer: &mut SlotWriter, key: NodeKey, style: StyleId) {
        writer.begin_container(key, style);
        let marker = if self.is_checked() { "[x] " } else { "[ ] " };
        writer.text_styled(key.child(1), style, marker);
        writer.text_styled(key.child(2), style, &self.label);
        writer.end();
    }
}

/// Capture-safe splitter with a normalized divider position.
#[non_exhaustive]
#[derive(Clone, Debug)]
pub struct Splitter {
    position: f32,
    behavior: SplitterBase,
}

impl Splitter {
    /// Creates an enabled splitter at the midpoint.
    #[must_use]
    pub fn new() -> Self {
        Self {
            position: 0.5,
            behavior: SplitterBase::new(),
        }
    }

    /// Creates a splitter with the supplied finite normalized position.
    #[must_use]
    pub fn with_position(mut self, position: f32) -> Self {
        self.set_position(position);
        self
    }

    /// Returns the normalized divider position in `0..=1`.
    #[must_use]
    pub const fn position(&self) -> f32 {
        self.position
    }

    /// Clamps finite divider positions and ignores non-finite values.
    pub fn set_position(&mut self, position: f32) {
        if position.is_finite() {
            self.position = position.clamp(0.0, 1.0);
        }
    }

    /// Starts a pointer-captured divider drag.
    pub fn pointer_down(
        &mut self,
        window: WindowId,
        owner: NodeId,
        button: PointerButton,
        origin: Point<Px>,
    ) -> Option<CaptureLease> {
        self.behavior.pointer_down(window, owner, button, origin)
    }

    /// Updates drag coordinates and returns whether a drag is active.
    pub fn pointer_move(&mut self, position: Point<Px>) -> bool {
        self.behavior.pointer_move(position)
    }

    /// Emits one styled divider container.
    pub fn emit(&self, writer: &mut SlotWriter, key: NodeKey, style: StyleId) {
        writer.begin_container(key, style);
        writer.end();
    }
}

impl Default for Splitter {
    /// Creates the enabled midpoint splitter used by standard default construction.
    fn default() -> Self {
        Self::new()
    }
}

/// Normalized scrollbar thumb model independent of platform scroll mechanics.
#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Scrollbar {
    offset: f32,
    viewport_fraction: f32,
}

impl Scrollbar {
    /// Creates a scrollbar at the start of its content range.
    #[must_use]
    pub const fn new() -> Self {
        Self {
            offset: 0.0,
            viewport_fraction: 1.0,
        }
    }

    /// Sets the visible fraction, clamped to the normalized interval.
    #[must_use]
    pub fn with_viewport_fraction(mut self, fraction: f32) -> Self {
        self.set_viewport_fraction(fraction);
        self
    }

    /// Returns the current normalized content offset.
    #[must_use]
    pub const fn offset(&self) -> f32 {
        self.offset
    }

    /// Returns the normalized visible fraction.
    #[must_use]
    pub const fn viewport_fraction(&self) -> f32 {
        self.viewport_fraction
    }

    /// Sets the normalized content offset and ignores non-finite values.
    pub fn set_offset(&mut self, offset: f32) {
        if offset.is_finite() {
            self.offset = offset.clamp(0.0, 1.0);
        }
    }

    /// Sets the normalized thumb extent and ignores non-finite values.
    pub fn set_viewport_fraction(&mut self, fraction: f32) {
        if fraction.is_finite() {
            self.viewport_fraction = fraction.clamp(0.0, 1.0);
        }
    }

    /// Emits a styled scrollbar track container.
    pub fn emit(&self, writer: &mut SlotWriter, key: NodeKey, style: StyleId) {
        writer.begin_container(key, style);
        writer.end();
    }
}

impl Default for Scrollbar {
    /// Creates a scrollbar at the start of its content range.
    fn default() -> Self {
        Self::new()
    }
}

/// Text badge displaying a keyboard shortcut as one compact styled slot.
#[non_exhaustive]
#[derive(Clone, Debug)]
pub struct ShortcutBadge {
    shortcut: String,
}

impl ShortcutBadge {
    /// Creates a badge from one display-ready shortcut string.
    #[must_use]
    pub fn new(shortcut: impl Into<String>) -> Self {
        Self {
            shortcut: shortcut.into(),
        }
    }

    /// Replaces the displayed key sequence.
    #[must_use]
    pub fn with_shortcut(mut self, shortcut: impl Into<String>) -> Self {
        self.shortcut = shortcut.into();
        self
    }

    /// Returns the rendered keyboard sequence.
    #[must_use]
    pub fn shortcut(&self) -> &str {
        &self.shortcut
    }

    /// Emits the shortcut text using the supplied interned style.
    pub fn emit(&self, writer: &mut SlotWriter, key: NodeKey, style: StyleId) {
        writer.text_styled(key, style, &self.shortcut);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Exercises typed state transitions and confirms controls emit a complete flat slot chunk.
    #[test]
    fn common_controls_emit_monorphic_slots_and_update_state() {
        let style = StyleId::DEFAULT;
        let mut writer = SlotWriter::new();
        let mut button = Button::new("Save");
        assert!(button.can_activate());
        let window = WindowId::from_raw((1_u64 << 32) | 1);
        let owner = NodeId::from_raw((1_u64 << 32) | 7);
        assert!(
            button
                .pointer_down(window, owner, PointerButton::Primary, true)
                .is_some()
        );
        assert!(button.pointer_up(PointerButton::Primary, true).clicked);
        button.emit(&mut writer, NodeKey::from_str("kit/button"), style);
        let mut checkbox = Checkbox::new("Remember");
        assert!(checkbox.toggle());
        checkbox.emit(&mut writer, NodeKey::from_str("kit/checkbox"), style);
        let switch = ToggleSwitch::new("Auto save").with_checked(true);
        switch.emit(&mut writer, NodeKey::from_str("kit/switch"), style);
        let mut radio = RadioOption::new("Light");
        assert!(radio.select());
        radio.emit(&mut writer, NodeKey::from_str("kit/radio"), style);
        assert!(writer.finish().is_ok());
    }

    /// Confirms finite normalized controls clamp endpoints and reject non-finite movement.
    #[test]
    fn splitter_and_scrollbar_keep_finite_normalized_values() {
        let splitter = Splitter::new().with_position(1.5);
        assert_eq!(splitter.position(), 1.0);
        let mut scrollbar = Scrollbar::new().with_viewport_fraction(f32::NAN);
        scrollbar.set_offset(0.75);
        assert_eq!(scrollbar.viewport_fraction(), 1.0);
        assert_eq!(scrollbar.offset(), 0.75);
    }
}
