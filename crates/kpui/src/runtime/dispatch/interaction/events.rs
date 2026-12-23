// @author kongweiguang

//! Event transitions for the window-scoped interaction runtime.

use kpui_base::{EscapeOutcome, FocusDirection, KeyContextFlags, KeyStroke, RouteDisposition};
use kpui_platform::{PlatformEvent, PointerButton};
use kpui_types::{NodeId, Point, Px, WindowId};

use super::super::{AppRuntime, RuntimeError};
use super::{InteractionRuntime, WheelDispatch, WindowInteractionState, ancestor_chain};
use crate::{Application, host::RuntimeHost};

const SHIFT_MODIFIER: u16 = 1;
const TAB_KEY: u32 = 9;
const ESCAPE_KEY: u32 = 27;
const MAX_PENDING_WHEEL_DISPATCHES: usize = 64;

impl InteractionRuntime {
    /// Applies one normalized event and commits a click only after a matching captured release.
    pub(in crate::runtime::dispatch) fn handle_event<A: Application, H: RuntimeHost>(
        &mut self,
        runtime: &mut AppRuntime<A, H>,
        event: PlatformEvent,
        now_ms: u64,
    ) -> Result<(), RuntimeError> {
        let (window, changed, activated) = match event {
            PlatformEvent::PointerMoved { window, position } => (
                Some(window),
                self.pointer_moved(runtime, window, position),
                None,
            ),
            PlatformEvent::PointerButton {
                window,
                button,
                pressed,
                position,
            } => {
                let (changed, activated) =
                    self.pointer_button(runtime, window, button, pressed, position);
                (Some(window), changed, activated)
            }
            PlatformEvent::PointerLeft { window } => {
                (Some(window), self.pointer_left(window), None)
            }
            PlatformEvent::PointerCaptureLost { window } => {
                (Some(window), self.capture_lost(window), None)
            }
            PlatformEvent::PointerWheel { window, delta } => {
                self.pointer_wheel(runtime, window, delta);
                (Some(window), false, None)
            }
            PlatformEvent::Focused { window, focused } => {
                (Some(window), self.focus_changed(window, focused), None)
            }
            PlatformEvent::KeyInput {
                window,
                virtual_key,
                pressed,
                modifiers,
            } => (
                Some(window),
                self.key_input(window, virtual_key, pressed, modifiers, now_ms),
                None,
            ),
            PlatformEvent::OutsidePress => {
                let window = self.active_window;
                (window, self.dismiss_outside(), None)
            }
            PlatformEvent::ImeComposition {
                window,
                composition,
            } => {
                self.window_mut(window).ime_composing = !composition.is_empty();
                (Some(window), false, None)
            }
            PlatformEvent::WindowDestroyed { window } => {
                self.windows.remove(&window);
                if self.active_window == Some(window) {
                    self.active_window = None;
                }
                (None, false, None)
            }
            _ => (None, false, None),
        };

        if let Some(window) = window {
            self.active_window = Some(window);
        }
        if let Some(node) = activated {
            runtime.activate_node(node)?;
        }
        if changed && let Some(window) = window {
            let projection = self
                .windows
                .get(&window)
                .map_or_else(Default::default, |state| state.projection(window));
            runtime.rebuild_interaction_frame(projection)?;
            runtime.host.present(&runtime.frame_plan)?;
        }
        Ok(())
    }

    /// Advances chord deadlines without reading a wall clock inside the keymap.
    pub(in crate::runtime::dispatch) fn tick_keymaps(&mut self, now_ms: u64) {
        for state in self.windows.values_mut() {
            if state.ime_composing {
                continue;
            }
            let disposition = state.keymap.tick_route(now_ms);
            if disposition != RouteDisposition::Continue {
                state.last_route = Some(disposition);
            }
        }
    }

    /// Updates per-window hover and captured inside/outside state from the reverse hit index.
    fn pointer_moved<A: Application, H: RuntimeHost>(
        &mut self,
        runtime: &AppRuntime<A, H>,
        window: WindowId,
        position: Point<Px>,
    ) -> bool {
        let hit = runtime
            .frame_pipeline
            .hit_test(position, runtime.host.scale_factor());
        let state = self.window_mut(window);
        state.pointer = Some(position);
        let hovered = hit.filter(|node| state.allows_node(window, *node));
        let changed = state.hovered != hovered;
        state.hovered = hovered;
        state.update_capture(window, hit);
        changed
    }

    /// Pairs a press with its matching release and rejects disabled or modal-blocked targets.
    fn pointer_button<A: Application, H: RuntimeHost>(
        &mut self,
        runtime: &AppRuntime<A, H>,
        window: WindowId,
        button: PointerButton,
        pressed: bool,
        position: Point<Px>,
    ) -> (bool, Option<NodeId>) {
        let hit = runtime
            .frame_pipeline
            .hit_test(position, runtime.host.scale_factor());
        let state = self.window_mut(window);
        state.pointer = Some(position);
        let hovered = hit.filter(|node| state.allows_node(window, *node));
        let mut changed = state.hovered != hovered;
        state.hovered = hovered;
        if pressed {
            changed |= state.focus_visible.take().is_some();
            let can_capture = button == PointerButton::Primary
                && hit.is_some_and(|node| {
                    runtime.has_action_binding(node) && state.can_press(window, node)
                });
            if can_capture && let Some(node) = hit {
                changed |= state.begin_press(window, node, button);
            }
            return (changed, None);
        }
        let had_capture = state
            .capture
            .is_some_and(|capture| capture.window == window && capture.button == button);
        let activated = state.release(window, button, hit);
        (changed || had_capture, activated)
    }

    /// Clears hover on pointer departure while retaining a captured gesture until release.
    fn pointer_left(&mut self, window: WindowId) -> bool {
        let state = self.window_mut(window);
        let changed = state.hovered.take().is_some();
        state.update_capture(window, None);
        changed
    }

    /// Cancels the active button atom when native capture is lost.
    fn capture_lost(&mut self, window: WindowId) -> bool {
        self.window_mut(window).cancel_capture(window)
    }

    /// Adds the target and its parent chain to the pending wheel dispatch list.
    fn pointer_wheel<A: Application, H: RuntimeHost>(
        &mut self,
        runtime: &AppRuntime<A, H>,
        window: WindowId,
        delta: Point<Px>,
    ) {
        let Some(position) = self.windows.get(&window).and_then(|state| state.pointer) else {
            return;
        };
        let Some(target) = runtime
            .frame_pipeline
            .hit_test(position, runtime.host.scale_factor())
        else {
            return;
        };
        if !self
            .windows
            .get(&window)
            .is_some_and(|state| state.allows_node(window, target))
        {
            return;
        }
        let chain = ancestor_chain(&runtime.kernel, target);
        if self.wheel_dispatches.len() == MAX_PENDING_WHEEL_DISPATCHES {
            let _ = self.wheel_dispatches.pop_front();
        }
        self.wheel_dispatches.push_back(WheelDispatch {
            window,
            target,
            delta,
            chain: chain.into_boxed_slice(),
        });
    }

    /// Clears focus-visible and capture state when a window loses native focus.
    fn focus_changed(&mut self, window: WindowId, focused: bool) -> bool {
        if focused {
            return false;
        }
        let state = self.window_mut(window);
        let _ = state.cancel_capture(window);
        state.focus_visible = None;
        state.focused = None;
        state.focus.clear_focus();
        true
    }

    /// Routes Tab, Escape, IME-owned keys, and shortcut strokes in window-local order.
    fn key_input(
        &mut self,
        window: WindowId,
        virtual_key: u32,
        pressed: bool,
        modifiers: u16,
        now_ms: u64,
    ) -> bool {
        if !pressed {
            return false;
        }
        let state = self.window_mut(window);
        let context = state
            .overlays
            .context_flags()
            .with(KeyContextFlags::IME_COMPOSING, state.ime_composing);
        if state.ime_composing {
            state.last_route = Some(state.keymap.route_stroke(
                KeyStroke::new(virtual_key, modifiers),
                context,
                now_ms,
            ));
            return false;
        }
        if virtual_key == TAB_KEY {
            let direction = if modifiers & SHIFT_MODIFIER != 0 {
                FocusDirection::Backward
            } else {
                FocusDirection::Forward
            };
            let trap = state.overlays.focus_trap().cloned();
            let Some(target) = state.focus.tab(direction, trap.as_ref()) else {
                state.last_route = Some(RouteDisposition::Consumed);
                return false;
            };
            state.focused = Some(target.live_node);
            state.focus_visible = Some(target.live_node);
            state.last_route = Some(RouteDisposition::Consumed);
            return true;
        }
        if virtual_key == ESCAPE_KEY && modifiers == 0 {
            return handle_escape(state, window, context);
        }
        state.last_route = Some(state.keymap.route_stroke(
            KeyStroke::new(virtual_key, modifiers),
            context,
            now_ms,
        ));
        false
    }

    /// Dismisses one outside-sensitive overlay in the most recently active native window.
    fn dismiss_outside(&mut self) -> bool {
        let Some(window) = self.active_window else {
            return false;
        };
        self.windows.get_mut(&window).is_some_and(|state| {
            matches!(
                state.overlays.outside_press(),
                kpui_base::OutsidePressOutcome::Dismissed(_)
            )
        })
    }
}

/// Applies Escape to the top overlay and validates any restored focus after it closes.
fn handle_escape(
    state: &mut WindowInteractionState,
    window: WindowId,
    context: KeyContextFlags,
) -> bool {
    match state.overlays.handle_escape(context) {
        EscapeOutcome::CancelIme => {
            state.last_route = Some(RouteDisposition::Consumed);
            false
        }
        EscapeOutcome::Dismissed { restore_focus, .. } => {
            if let Some(saved) = restore_focus
                && let Some(target) = state.focus.restore(&saved, window, &state.overlays)
            {
                state.focused = Some(target.live_node);
                state.focus_visible = Some(target.live_node);
            }
            state.last_route = Some(RouteDisposition::Consumed);
            true
        }
        EscapeOutcome::Unhandled => {
            state.last_route = Some(RouteDisposition::Continue);
            false
        }
    }
}
