// @author kongweiguang

//! Interactive resize timer state and presentation-only modal reflow decisions.

/// Repeating timer ID reserved for the nested Win32 move/size modal loop.
pub(crate) const TIMER_MODAL_PUMP: usize = 0x4b50;
/// The modal pump checks for coalesced size and wake state at 250Hz.
pub(crate) const MODAL_PUMP_PERIOD_MS: u32 = 4;

/// Host phase snapshot used to keep resize reflow outside active runtime work.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum OuterPhase {
    #[default]
    Idle,
    Active,
}

/// Latest coalesced extent and presentation-only work selected by one modal timer tick.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct ModalTick {
    pub(crate) extent: Option<(u32, u32)>,
    pub(crate) wake_pending: bool,
}

/// State for the nested `WM_ENTERSIZEMOVE` through `WM_EXITSIZEMOVE` interval.
///
/// Tracks intermediate reflow consumption separately from the final outer-loop extent so a timer
/// tick firing right before `WM_EXITSIZEMOVE` never drops the final resize notification.
#[derive(Clone, Debug, Default)]
pub(crate) struct ModalPump {
    in_interactive_resize: bool,
    outer_phase: OuterPhase,
    pending_reflow_extent: Option<(u32, u32)>,
    latest_extent: Option<(u32, u32)>,
    wake_armed: bool,
    presentation_reflows: u64,
}

impl ModalPump {
    /// Enters resize mode and resets both per-drag extent slots.
    pub(crate) fn enter_size_move(&mut self) {
        self.in_interactive_resize = true;
        self.pending_reflow_extent = None;
        self.latest_extent = None;
    }

    /// Stores a target extent without running layout, paint, or application callbacks.
    pub(crate) fn observe_size(&mut self, width: u32, height: u32) {
        if self.in_interactive_resize {
            self.pending_reflow_extent = Some((width, height));
            self.latest_extent = Some((width, height));
        }
    }

    /// Marks whether the outer runtime is at the only permitted presentation reflow safe point.
    pub(crate) fn set_outer_phase(&mut self, phase: OuterPhase) {
        self.outer_phase = phase;
    }

    /// Mirrors the host wake latch so the modal timer can detect a failed queue post.
    pub(crate) fn set_wake_armed(&mut self, armed: bool) {
        self.wake_armed = armed;
    }

    /// Applies a presentation-only reflow decision when the outer phase is idle.
    pub(crate) fn timer_tick(&mut self) -> Option<ModalTick> {
        if !self.in_interactive_resize {
            return None;
        }
        let wake_pending = self.wake_armed;
        let extent = if self.outer_phase == OuterPhase::Idle {
            self.pending_reflow_extent.take()
        } else {
            None
        };
        if extent.is_some() {
            self.presentation_reflows = self.presentation_reflows.saturating_add(1);
        }
        Some(ModalTick {
            extent,
            wake_pending,
        })
    }

    /// Leaves resize mode and returns the final observed extent for outer-loop delivery.
    pub(crate) fn exit_size_move(&mut self) -> Option<(u32, u32)> {
        self.in_interactive_resize = false;
        self.pending_reflow_extent = None;
        self.latest_extent.take()
    }

    /// Returns whether an interactive resize timer is still active.
    pub(crate) const fn is_active(&self) -> bool {
        self.in_interactive_resize
    }

    /// Returns presentation reflows without exposing a user-code execution hook.
    #[cfg(test)]
    pub(crate) const fn presentation_reflows(&self) -> u64 {
        self.presentation_reflows
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Runs the enter/size/timer/exit protocol and proves the callback path has no user-code hook.
    #[test]
    fn modal_pump_coalesces_presentation_only_reflow_and_kills_on_exit() {
        let mut pump = ModalPump::default();
        pump.enter_size_move();
        assert!(pump.is_active());
        pump.observe_size(800, 600);
        pump.observe_size(1_024, 768);
        let tick = pump.timer_tick().unwrap();
        assert_eq!(tick.extent, Some((1_024, 768)));
        assert_eq!(pump.presentation_reflows(), 1);
        assert_eq!(pump.timer_tick().unwrap().extent, None);
        pump.observe_size(1_280, 768);
        pump.set_outer_phase(OuterPhase::Active);
        assert_eq!(pump.timer_tick().unwrap().extent, None);
        assert_eq!(pump.presentation_reflows(), 1);
        pump.set_outer_phase(OuterPhase::Idle);
        pump.set_wake_armed(true);
        let wake_tick = pump.timer_tick().unwrap();
        assert!(wake_tick.wake_pending);
        assert_eq!(wake_tick.extent, Some((1_280, 768)));
        // Final extent must survive intermediate reflow ticks so the outer runtime still resizes.
        assert_eq!(pump.exit_size_move(), Some((1_280, 768)));
        assert_eq!(pump.exit_size_move(), None);
        assert!(!pump.is_active());
        assert_eq!(pump.timer_tick(), None);
        pump.enter_size_move();
        assert_eq!(pump.exit_size_move(), None);
    }

    /// Confirms the timer remains repeating across modal ticks until the exit transition.
    #[test]
    fn modal_timer_lifetime_matches_interactive_resize_state() {
        let mut pump = ModalPump::default();
        assert_eq!(TIMER_MODAL_PUMP, 0x4b50);
        assert_eq!(MODAL_PUMP_PERIOD_MS, 4);
        assert!(pump.timer_tick().is_none());
        pump.enter_size_move();
        assert!(pump.timer_tick().is_some());
        assert!(pump.timer_tick().is_some());
        pump.exit_size_move();
        assert!(pump.timer_tick().is_none());
    }
}
