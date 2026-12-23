// @author kongweiguang

//! Window-isolated pointer, keyboard, focus, overlay, and wheel routing state.

mod events;

use std::collections::{HashMap, HashSet, VecDeque};

use kpui_base::{
    ButtonBase, CaptureLease, ChordKeymap, FocusNavigator, FocusPolicy, FocusTarget, FocusTrap,
    OverlayStack, RouteDisposition,
};
use kpui_platform::PointerButton;
use kpui_types::{NodeId, Point, Px, WindowId};

/// One wheel event and its child-to-parent bubbling candidates.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct WheelDispatch {
    pub(crate) window: WindowId,
    pub(crate) target: NodeId,
    pub(crate) delta: Point<Px>,
    pub(crate) chain: Box<[NodeId]>,
}

#[derive(Debug, Default)]
pub(super) struct WindowInteractionState {
    hovered: Option<NodeId>,
    capture: Option<CaptureLease>,
    focused: Option<NodeId>,
    focus_visible: Option<NodeId>,
    pointer: Option<Point<Px>>,
    disabled: HashSet<NodeId>,
    buttons: HashMap<NodeId, ButtonBase>,
    focus: FocusNavigator,
    overlays: OverlayStack,
    keymap: ChordKeymap,
    ime_composing: bool,
    last_route: Option<RouteDisposition>,
}

impl WindowInteractionState {
    /// Builds the style projection from state owned by this one native window.
    fn projection(&self, window: WindowId) -> super::super::InteractionProjection {
        let focused = self
            .focus_visible
            .filter(|node| self.focused == Some(*node));
        let captured = self
            .capture
            .filter(|capture| capture.window == window)
            .map(|capture| capture.owner);
        super::super::InteractionProjection::default()
            .with_focused(focused)
            .with_hovered(self.hovered)
            .with_active(captured)
            .with_captured(captured)
    }

    /// Rejects targets outside the active modal subtree or owned by a different window.
    fn allows_node(&self, window: WindowId, node: NodeId) -> bool {
        if self.overlays.focus_trap().is_none() {
            return true;
        }
        self.focus.target(node).is_some_and(|target| {
            target.window == window && self.overlays.allows_hit_test(&target.canonical_path)
        })
    }

    /// Rejects a disabled target or a target hidden behind the active modal trap.
    pub(super) fn can_press(&self, window: WindowId, node: NodeId) -> bool {
        !self.disabled.contains(&node) && self.allows_node(window, node)
    }

    /// Starts a capture lease for one eligible interactive target.
    pub(super) fn begin_press(
        &mut self,
        window: WindowId,
        node: NodeId,
        button: PointerButton,
    ) -> bool {
        if !self.can_press(window, node) || self.capture.is_some() {
            return false;
        }
        let control = self.buttons.entry(node).or_default();
        let _ = control.set_disabled(false);
        let _ = control.set_modal_occluded(false);
        let Some(capture) = control.pointer_down(window, node, button, true) else {
            return false;
        };
        self.capture = Some(capture);
        if self.focus.focus(node).is_some() {
            self.focused = Some(node);
            self.focus_visible = None;
        }
        true
    }

    /// Updates captured containment while preserving the original capture owner.
    pub(super) fn update_capture(&mut self, window: WindowId, hit: Option<NodeId>) {
        if let Some(capture) = self.capture.filter(|capture| capture.window == window) {
            let inside = hit == Some(capture.owner) && self.can_press(window, capture.owner);
            if let Some(control) = self.buttons.get_mut(&capture.owner) {
                control.pointer_move(inside);
            }
        }
    }

    /// Cancels the current lease and resets the matching atom's pressed state.
    pub(super) fn cancel_capture(&mut self, window: WindowId) -> bool {
        let Some(capture) = self.capture.filter(|capture| capture.window == window) else {
            return false;
        };
        if let Some(button) = self.buttons.get_mut(&capture.owner) {
            let _ = button.pointer_capture_lost(window);
        }
        self.capture = None;
        true
    }

    /// Installs modal blocking and cancels a captured target hidden behind its trap.
    pub(super) fn push_modal(
        &mut self,
        window: WindowId,
        trap: FocusTrap,
        saved: Option<FocusTarget>,
    ) {
        self.overlays.push_modal(trap, saved);
        if self
            .capture
            .is_some_and(|capture| !self.allows_node(window, capture.owner))
            && let Some(capture) = self.capture
            && let Some(button) = self.buttons.get_mut(&capture.owner)
        {
            let _ = button.set_modal_occluded(true);
            let _ = self.cancel_capture(window);
        }
    }

    /// Sets disabled state and cancels a matching in-progress pointer gesture.
    pub(super) fn set_disabled(&mut self, window: WindowId, node: NodeId, disabled: bool) -> bool {
        let changed = if disabled {
            self.disabled.insert(node)
        } else {
            self.disabled.remove(&node)
        };
        let _ = self.focus.set_enabled(node, !disabled);
        if let Some(button) = self.buttons.get_mut(&node) {
            let _ = button.set_disabled(disabled);
        }
        if disabled && self.capture.is_some_and(|capture| capture.owner == node) {
            let _ = self.cancel_capture(window);
        }
        changed
    }

    /// Reports whether a pointer lease is currently active for this window.
    #[cfg(test)]
    pub(super) fn is_captured(&self, window: WindowId) -> bool {
        self.capture.is_some_and(|capture| capture.window == window)
    }

    /// Reports the retained active pseudo-class for one button node.
    #[cfg(test)]
    pub(super) fn button_is_active(&self, node: NodeId) -> bool {
        self.buttons.get(&node).is_some_and(ButtonBase::is_active)
    }

    /// Resolves a captured release against the current topmost hit and disabled state.
    pub(super) fn release(
        &mut self,
        window: WindowId,
        button: PointerButton,
        hit: Option<NodeId>,
    ) -> Option<NodeId> {
        let capture = self
            .capture
            .filter(|capture| capture.window == window && capture.button == button)?;
        let inside = hit == Some(capture.owner)
            && !self.disabled.contains(&capture.owner)
            && self.allows_node(window, capture.owner);
        let outcome = self
            .buttons
            .get_mut(&capture.owner)
            .map(|control| control.pointer_up(button, inside));
        self.capture = None;
        outcome
            .filter(|outcome| outcome.clicked)
            .map(|_| capture.owner)
    }
}

/// Interaction state partitioned by the owning generational `WindowId`.
#[derive(Debug, Default)]
pub(crate) struct InteractionRuntime {
    windows: HashMap<WindowId, WindowInteractionState>,
    wheel_dispatches: VecDeque<WheelDispatch>,
    active_window: Option<WindowId>,
}

impl InteractionRuntime {
    /// Returns the mutable state slot for one native window generation.
    #[cfg(test)]
    pub(super) fn window_state_mut(&mut self, window: WindowId) -> &mut WindowInteractionState {
        self.window_mut(window)
    }

    /// Returns the mutable state slot for one native window generation.
    fn window_mut(&mut self, window: WindowId) -> &mut WindowInteractionState {
        self.windows.entry(window).or_default()
    }

    /// Registers a stable focus target in its owning window.
    #[allow(
        dead_code,
        reason = "The runtime keeps window-local focus registration available to host integration."
    )]
    pub(crate) fn register_focus_target(
        &mut self,
        window: WindowId,
        target: FocusTarget,
        policy: FocusPolicy,
    ) -> bool {
        if target.window != window {
            return false;
        }
        self.window_mut(window).focus.register(target, policy, None);
        true
    }

    /// Pushes a modal trap and revokes any background pointer capture.
    #[allow(
        dead_code,
        reason = "The runtime keeps modal setup available to host integration."
    )]
    pub(crate) fn push_modal(
        &mut self,
        window: WindowId,
        trap: FocusTrap,
        saved: Option<FocusTarget>,
    ) {
        self.window_mut(window).push_modal(window, trap, saved);
    }

    /// Enables or disables one interaction target in one window.
    #[allow(
        dead_code,
        reason = "The runtime keeps disabled-state updates available to control integration."
    )]
    pub(crate) fn set_disabled(&mut self, window: WindowId, node: NodeId, disabled: bool) -> bool {
        self.window_mut(window).set_disabled(window, node, disabled)
    }

    /// Sets whether the window's focused text target currently owns IME composition.
    #[allow(
        dead_code,
        reason = "The platform adapter can supply composition state without a core clock dependency."
    )]
    pub(crate) fn set_ime_composing(&mut self, window: WindowId, composing: bool) {
        self.window_mut(window).ime_composing = composing;
    }

    /// Returns the current route disposition recorded for a window's latest key stroke.
    #[allow(
        dead_code,
        reason = "Host integration reads the latest per-window routing result."
    )]
    pub(crate) fn last_route(&self, window: WindowId) -> Option<RouteDisposition> {
        self.windows.get(&window)?.last_route
    }

    /// Gives a window's registered focus shortcuts to the caller for setup.
    #[allow(
        dead_code,
        reason = "Application shortcut registration is exposed on each window interaction state."
    )]
    pub(crate) fn keymap_mut(&mut self, window: WindowId) -> &mut ChordKeymap {
        &mut self.window_mut(window).keymap
    }

    /// Removes queued wheel dispatch records after a host has delivered them to scroll consumers.
    #[allow(
        dead_code,
        reason = "Wheel chain records are drained by the scroll consumer integration layer."
    )]
    pub(crate) fn take_wheel_dispatches(&mut self) -> Vec<WheelDispatch> {
        self.wheel_dispatches.drain(..).collect()
    }
}

/// Builds a cycle-safe child-to-parent route for wheel bubbling.
pub(super) fn ancestor_chain(kernel: &kpui_kernel::Kernel, target: NodeId) -> Vec<NodeId> {
    let mut chain = vec![target];
    let mut current = target;
    let max_steps = kernel.live_slot_count().saturating_add(1);
    for _ in 0..max_steps {
        let Some(view) = kernel.node(current) else {
            break;
        };
        let parent = view.parent();
        if parent == current || !parent.is_defined() || kernel.node(parent).is_none() {
            break;
        }
        chain.push(parent);
        current = parent;
    }
    chain
}
