// @author kongweiguang

//! Capture-safe semantic interaction atoms without visual styling or platform accessibility dependencies.

use kpui_platform::PointerButton;
use kpui_types::{NodeId, WindowId};

mod controls;

pub use controls::{CheckboxBase, CheckboxState, MenuItemBase, SplitterBase, TabBase, ToggleBase};

/// Platform-neutral accessible role for a semantic control.
#[non_exhaustive]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SemanticRole {
    /// Generic content without a specialized interaction role.
    #[default]
    Generic,
    /// Activatable command control.
    Button,
    /// Pressed or unpressed toggle control.
    ToggleButton,
    /// Binary or mixed check control.
    Checkbox,
    /// Selectable page or view tab.
    Tab,
    /// Menu container.
    Menu,
    /// Activatable menu entry.
    MenuItem,
    /// Dialog surface.
    Dialog,
    /// Anchored non-modal surface.
    Popover,
    /// Non-interactive transient hint.
    Tooltip,
    /// Text input control.
    TextInput,
    /// Splitter or separator control.
    Splitter,
    /// List navigation container.
    List,
    /// Tree navigation container.
    Tree,
}

/// Compact state bits that can be mapped to platform accessibility semantics.
#[repr(transparent)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct AccessibleStates(u16);

impl AccessibleStates {
    /// Disabled interaction state.
    pub const DISABLED: Self = Self(1 << 0);
    /// Pointer press is active.
    pub const ACTIVE: Self = Self(1 << 1);
    /// Keyboard focus is present.
    pub const FOCUSED: Self = Self(1 << 2);
    /// Item is selected.
    pub const SELECTED: Self = Self(1 << 3);
    /// Checkbox or toggle is checked.
    pub const CHECKED: Self = Self(1 << 4);
    /// Checkbox has a mixed value.
    pub const MIXED: Self = Self(1 << 5);
    /// Item can receive focus.
    pub const FOCUSABLE: Self = Self(1 << 6);

    /// Returns whether all bits in `state` are active.
    #[must_use]
    pub const fn contains(self, state: Self) -> bool {
        self.0 & state.0 == state.0
    }

    /// Idempotently enables or disables state bits.
    #[must_use]
    pub const fn with(self, state: Self, enabled: bool) -> Self {
        if enabled {
            Self(self.0 | state.0)
        } else {
            Self(self.0 & !state.0)
        }
    }
}

/// Computed accessible identity and state for diagnostics and platform adapters.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AccessibleMeta {
    /// Semantic role independent of the host platform.
    pub role: SemanticRole,
    /// Computed name after label and content resolution.
    pub computed_name: String,
    /// Current state bits.
    pub states: AccessibleStates,
    /// Logical node intended to receive keyboard focus, if any.
    pub focus_target: Option<NodeId>,
}

impl AccessibleMeta {
    /// Creates metadata with a computed name and no state flags.
    #[must_use]
    pub fn new(role: SemanticRole, computed_name: impl Into<String>) -> Self {
        Self {
            role,
            computed_name: computed_name.into(),
            states: AccessibleStates::default(),
            focus_target: None,
        }
    }

    /// Sets one accessibility state idempotently.
    #[must_use]
    pub const fn with_state(mut self, state: AccessibleStates, enabled: bool) -> Self {
        self.states = self.states.with(state, enabled);
        self
    }

    /// Associates a logical focus target for reachability diagnostics.
    #[must_use]
    pub const fn with_focus_target(mut self, target: Option<NodeId>) -> Self {
        self.focus_target = target;
        self
    }
}

/// Pointer capture ownership granted when an interaction begins.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CaptureLease {
    /// Window that owns the pointer stream.
    pub window: WindowId,
    /// Node that owns the captured interaction.
    pub owner: NodeId,
    /// Button that started the interaction.
    pub button: PointerButton,
}

/// Observable result from an atom pointer transition.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PointerOutcome {
    /// Capture lease that was acquired or released by this transition.
    pub capture: Option<CaptureLease>,
    /// Whether the interaction ended with a release.
    pub released: bool,
    /// Whether `on_click` should be dispatched exactly once.
    pub clicked: bool,
    /// Whether an active interaction was cancelled.
    pub cancelled: bool,
}

#[derive(Clone, Copy, Debug)]
struct PressState {
    capture: CaptureLease,
    inside: bool,
}

/// Button behavior with explicit pointer capture and immediate cancellation.
#[derive(Clone, Debug, Default)]
pub struct ButtonBase {
    disabled: bool,
    modal_occluded: bool,
    hovered: bool,
    focused: bool,
    press: Option<PressState>,
}

impl ButtonBase {
    /// Creates an enabled button with no active pointer gesture.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Starts a pointer gesture and returns its capture lease when the hit is eligible.
    pub fn pointer_down(
        &mut self,
        window: WindowId,
        owner: NodeId,
        button: PointerButton,
        inside: bool,
    ) -> Option<CaptureLease> {
        if self.disabled || self.modal_occluded || !inside || self.press.is_some() {
            return None;
        }
        let capture = CaptureLease {
            window,
            owner,
            button,
        };
        self.press = Some(PressState {
            capture,
            inside: true,
        });
        Some(capture)
    }

    /// Tracks pointer containment while preserving the original capture owner.
    pub fn pointer_move(&mut self, inside: bool) {
        self.hovered = inside;
        if let Some(press) = &mut self.press {
            press.inside = inside;
        }
    }

    /// Releases a matching captured button and activates only for an inside release.
    pub fn pointer_up(&mut self, button: PointerButton, inside: bool) -> PointerOutcome {
        let Some(press) = self.press else {
            return PointerOutcome::default();
        };
        if press.capture.button != button {
            return PointerOutcome::default();
        }
        self.press = None;
        let clicked = press.inside && inside && !self.disabled && !self.modal_occluded;
        PointerOutcome {
            capture: Some(press.capture),
            released: true,
            clicked,
            cancelled: !clicked,
        }
    }

    /// Cancels capture if the host reports loss for the owning window.
    pub fn pointer_capture_lost(&mut self, window: WindowId) -> PointerOutcome {
        if self
            .press
            .is_some_and(|press| press.capture.window == window)
        {
            self.cancel_active()
        } else {
            PointerOutcome::default()
        }
    }

    /// Sets disabled state and immediately cancels a press when disabling.
    pub fn set_disabled(&mut self, disabled: bool) -> PointerOutcome {
        self.disabled = disabled;
        if disabled {
            self.cancel_active()
        } else {
            PointerOutcome::default()
        }
    }

    /// Marks modal occlusion and cancels capture before the background can activate.
    pub fn set_modal_occluded(&mut self, occluded: bool) -> PointerOutcome {
        self.modal_occluded = occluded;
        if occluded {
            self.cancel_active()
        } else {
            PointerOutcome::default()
        }
    }

    /// Cancels capture when the owning node leaves the retained tree.
    pub fn unmount(&mut self, owner: NodeId) -> PointerOutcome {
        if self.press.is_some_and(|press| press.capture.owner == owner) {
            self.cancel_active()
        } else {
            PointerOutcome::default()
        }
    }

    /// Updates keyboard focus state without changing pointer capture.
    pub fn set_focused(&mut self, focused: bool) {
        self.focused = focused;
    }

    /// Returns whether a captured press is active.
    #[must_use]
    pub const fn is_active(&self) -> bool {
        self.press.is_some()
    }

    /// Returns whether the control is disabled.
    #[must_use]
    pub const fn is_disabled(&self) -> bool {
        self.disabled
    }

    /// Returns the current hover state, including while disabled.
    #[must_use]
    pub const fn is_hovered(&self) -> bool {
        self.hovered
    }

    /// Returns semantic metadata for the current button state.
    #[must_use]
    pub fn accessible_meta(&self, computed_name: impl Into<String>) -> AccessibleMeta {
        self.accessible_meta_for(
            SemanticRole::Button,
            computed_name,
            AccessibleStates::default(),
        )
    }

    /// Combines shared pointer states with one atom's semantic state bits.
    pub(super) fn accessible_meta_for(
        &self,
        role: SemanticRole,
        computed_name: impl Into<String>,
        states: AccessibleStates,
    ) -> AccessibleMeta {
        AccessibleMeta {
            role,
            computed_name: computed_name.into(),
            states: states
                .with(AccessibleStates::DISABLED, self.disabled)
                .with(AccessibleStates::ACTIVE, self.is_active())
                .with(AccessibleStates::FOCUSED, self.focused)
                .with(AccessibleStates::FOCUSABLE, !self.disabled),
            focus_target: None,
        }
    }

    /// Clears an active press and returns its lease as a cancellation outcome.
    fn cancel_active(&mut self) -> PointerOutcome {
        let Some(press) = self.press.take() else {
            return PointerOutcome::default();
        };
        PointerOutcome {
            capture: Some(press.capture),
            released: false,
            clicked: false,
            cancelled: true,
        }
    }
}
