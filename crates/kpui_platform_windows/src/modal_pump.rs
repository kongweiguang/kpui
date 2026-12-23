// @author kongweiguang

//! Interactive resize timer state and presentation-only modal reflow decisions.

use kpui_types::ScaleFactor;

#[cfg(windows)]
mod dpi;
#[cfg(windows)]
pub(crate) use dpi::{
    queue_dpi, queue_extent_with_scale, queue_window_close, scale_factor_for_window,
};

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
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct ModalTick {
    pub(crate) extent: Option<(u32, u32)>,
    pub(crate) scale_factor: Option<ScaleFactor>,
    pub(crate) wake_pending: bool,
}

/// Final coalesced target delivered after the nested move/size loop returns.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct ModalTarget {
    pub(crate) extent: Option<(u32, u32)>,
    pub(crate) scale_factor: Option<ScaleFactor>,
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
    pending_reflow_scale_factor: Option<ScaleFactor>,
    latest_scale_factor: Option<ScaleFactor>,
    wake_armed: bool,
    presentation_reflows: u64,
}

impl ModalPump {
    /// Enters resize mode and resets both per-drag extent slots.
    pub(crate) fn enter_size_move(&mut self) {
        self.in_interactive_resize = true;
        self.pending_reflow_extent = None;
        self.latest_extent = None;
        self.pending_reflow_scale_factor = None;
        self.latest_scale_factor = None;
    }

    /// Stores a target extent without running layout, paint, or application callbacks.
    pub(crate) fn observe_size(&mut self, width: u32, height: u32) {
        if self.in_interactive_resize {
            self.pending_reflow_extent = Some((width, height));
            self.latest_extent = Some((width, height));
        }
    }

    /// Retains the newest DPI independently so a coalesced size cannot restore an older scale.
    pub(crate) fn observe_scale_factor(&mut self, scale_factor: ScaleFactor) {
        if self.in_interactive_resize {
            self.pending_reflow_scale_factor = Some(scale_factor);
            self.latest_scale_factor = Some(scale_factor);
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
        let (extent, scale_factor) = if self.outer_phase == OuterPhase::Idle {
            (
                self.pending_reflow_extent.take(),
                self.pending_reflow_scale_factor.take(),
            )
        } else {
            (None, None)
        };
        if extent.is_some() || scale_factor.is_some() {
            self.presentation_reflows = self.presentation_reflows.saturating_add(1);
        }
        Some(ModalTick {
            extent,
            scale_factor,
            wake_pending,
        })
    }

    /// Leaves resize mode and returns the final observed extent and DPI for outer-loop delivery.
    pub(crate) fn exit_size_move(&mut self) -> Option<ModalTarget> {
        self.in_interactive_resize = false;
        self.pending_reflow_extent = None;
        self.pending_reflow_scale_factor = None;
        let target = ModalTarget {
            extent: self.latest_extent.take(),
            scale_factor: self.latest_scale_factor.take(),
        };
        (target.extent.is_some() || target.scale_factor.is_some()).then_some(target)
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
        assert_eq!(
            pump.exit_size_move(),
            Some(ModalTarget {
                extent: Some((1_280, 768)),
                scale_factor: None,
            })
        );
        assert_eq!(pump.exit_size_move(), None);
        assert!(!pump.is_active());
        assert_eq!(pump.timer_tick(), None);
        pump.enter_size_move();
        assert_eq!(pump.exit_size_move(), None);
    }

    /// Verifies a modal `WM_SIZE/WM_DPICHANGED` sequence keeps both final values after a timer tick.
    #[test]
    fn modal_size_and_dpi_sequence_preserves_final_extent_and_scale() {
        let mut pump = ModalPump::default();
        let initial_scale = ScaleFactor::new(1.25).unwrap();
        let final_scale = ScaleFactor::new(1.5).unwrap();
        pump.enter_size_move();
        pump.observe_size(1_280, 720);
        pump.observe_scale_factor(initial_scale);
        let intermediate = pump.timer_tick().unwrap();
        assert_eq!(intermediate.extent, Some((1_280, 720)));
        assert_eq!(intermediate.scale_factor, Some(initial_scale));

        // WM_DPICHANGED may precede the final WM_SIZE generated by its suggested rectangle.
        pump.observe_scale_factor(final_scale);
        pump.observe_size(1_440, 900);
        let final_tick = pump.timer_tick().unwrap();
        assert_eq!(final_tick.extent, Some((1_440, 900)));
        assert_eq!(final_tick.scale_factor, Some(final_scale));
        assert_eq!(
            pump.exit_size_move(),
            Some(ModalTarget {
                extent: Some((1_440, 900)),
                scale_factor: Some(final_scale),
            })
        );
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
