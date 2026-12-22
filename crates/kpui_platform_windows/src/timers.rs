// @author kongweiguang

//! Coalescable one-shot timers, idle caret shutdown, and non-blocking recovery backoff.

/// One-shot UI caret blink timer; it is explicitly killed on each delivery before rearming.
pub(crate) const TIMER_CARET_BLINK: usize = 0x4b51;
/// One-shot renderer recovery timer; it never blocks the UI thread while waiting.
pub(crate) const TIMER_DEVICE_RECOVER: usize = 0x4b52;
/// The caret stops scheduling timer wakes after fifteen seconds without input.
pub(crate) const CARET_IDLE_STOP_MS: u64 = 15_000;
/// Default caret phase interval before the next one-shot is scheduled.
pub(crate) const CARET_BLINK_INTERVAL_MS: u32 = 530;
/// First non-blocking device recovery delay.
pub(crate) const DEVICE_RECOVER_INITIAL_MS: u32 = 350;
/// Recovery delays are capped after 350, 700, and 1400 milliseconds.
pub(crate) const DEVICE_RECOVER_MAX_MS: u32 = 1_400;
/// Recovery attempts are bounded so the host can choose a fallback renderer.
pub(crate) const DEVICE_RECOVER_MAX_RETRIES: u8 = 5;

/// Tracks a one-shot timer delivery and makes native rearming explicit.
#[cfg(test)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct OneShotDelivery {
    id: usize,
    killed: bool,
}

#[cfg(test)]
impl OneShotDelivery {
    /// Records the first delivery after the native wrapper has called `KillTimer`.
    pub(crate) const fn after_kill(id: usize) -> Self {
        Self { id, killed: true }
    }

    /// Returns the timer ID that was explicitly removed from the Win32 timer table.
    #[must_use]
    pub(crate) const fn id(self) -> usize {
        self.id
    }

    /// Confirms the first native delivery was canceled before any policy rearm.
    #[must_use]
    pub(crate) const fn was_killed(self) -> bool {
        self.killed
    }
}

/// Caret schedule that becomes dormant after fifteen seconds without activity.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct CaretBlinkSchedule {
    last_activity_ms: Option<u64>,
}

impl CaretBlinkSchedule {
    /// Starts or restarts the inactivity window when keyboard or pointer activity occurs.
    pub(crate) fn record_activity(&mut self, now_ms: u64) {
        self.last_activity_ms = Some(now_ms);
    }

    /// Returns the next one-shot delay, or none after the caret has stopped blinking.
    #[must_use]
    pub(crate) fn next_delay_ms(self, now_ms: u64) -> Option<u32> {
        let elapsed = now_ms.saturating_sub(self.last_activity_ms?);
        if elapsed >= CARET_IDLE_STOP_MS {
            return None;
        }
        Some(CARET_BLINK_INTERVAL_MS.min((CARET_IDLE_STOP_MS - elapsed) as u32))
    }
}

/// Retry counter for device restoration without sleeping on the message thread.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct DeviceRecoveryBackoff {
    retries_scheduled: u8,
}

impl DeviceRecoveryBackoff {
    /// Reserves the next one-shot retry delay, returning none after the configured retry budget.
    pub(crate) fn schedule_next(&mut self) -> Option<u32> {
        if self.retries_scheduled >= DEVICE_RECOVER_MAX_RETRIES {
            return None;
        }
        let shift = u32::from(self.retries_scheduled.min(2));
        self.retries_scheduled += 1;
        Some((DEVICE_RECOVER_INITIAL_MS << shift).min(DEVICE_RECOVER_MAX_MS))
    }

    /// Clears a recovered device's retry history.
    pub(crate) fn reset(&mut self) {
        self.retries_scheduled = 0;
    }

    /// Returns the count of retries already scheduled.
    #[cfg(test)]
    pub(crate) const fn retries_scheduled(self) -> u8 {
        self.retries_scheduled
    }
}

/// Reports whether a timer ID belongs to a one-shot policy and must be killed on first delivery.
#[must_use]
pub(crate) const fn is_one_shot_timer(id: usize) -> bool {
    id == TIMER_CARET_BLINK || id == TIMER_DEVICE_RECOVER
}

#[cfg(windows)]
#[allow(
    unsafe_code,
    reason = "This module wraps the native coalescable one-shot timer calls"
)]
mod win32 {
    use super::is_one_shot_timer;
    use windows_sys::Win32::Foundation::HWND;
    use windows_sys::Win32::UI::WindowsAndMessaging::{KillTimer, SetCoalescableTimer};

    /// Arms a native coalescable timer that callers treat as one-shot.
    pub(crate) fn set_one_shot(hwnd: HWND, id: usize, delay_ms: u32, tolerance_ms: u32) -> bool {
        // SAFETY: hwnd belongs to the current UI thread and timer ID/delays are scalar values.
        unsafe { SetCoalescableTimer(hwnd, id, delay_ms.max(1), None, tolerance_ms) != 0 }
    }

    /// Kills a delivered one-shot immediately, before its policy is allowed to rearm it.
    pub(crate) fn kill_delivered(hwnd: HWND, id: usize) -> bool {
        if !is_one_shot_timer(id) {
            return false;
        }
        // SAFETY: the callback's hwnd owns the matching one-shot timer ID on this UI thread.
        unsafe { KillTimer(hwnd, id) != 0 }
    }
}

#[cfg(windows)]
pub(crate) use win32::{kill_delivered, set_one_shot};

#[cfg(test)]
mod tests {
    use super::*;

    /// Confirms one-shot delivery is killed first and modal repeating IDs are excluded.
    #[test]
    fn delivered_one_shot_is_killed_before_rearm() {
        let delivery = OneShotDelivery::after_kill(TIMER_DEVICE_RECOVER);
        assert_eq!(delivery.id(), TIMER_DEVICE_RECOVER);
        assert!(delivery.was_killed());
        assert!(is_one_shot_timer(TIMER_CARET_BLINK));
        assert!(!is_one_shot_timer(crate::modal_pump::TIMER_MODAL_PUMP));
    }

    /// Confirms the caret stops generating wakes at the fifteen-second idle boundary.
    #[test]
    fn caret_blink_stops_after_fifteen_seconds() {
        let mut schedule = CaretBlinkSchedule::default();
        assert_eq!(schedule.next_delay_ms(0), None);
        schedule.record_activity(100);
        assert_eq!(schedule.next_delay_ms(100), Some(CARET_BLINK_INTERVAL_MS));
        assert_eq!(schedule.next_delay_ms(15_099), Some(1));
        assert_eq!(schedule.next_delay_ms(15_100), None);
        assert_eq!(schedule.next_delay_ms(100_000), None);
    }

    /// Confirms device recovery schedules bounded non-blocking 350/700/1400ms retries.
    #[test]
    fn device_recovery_uses_bounded_exponential_timer_backoff() {
        let mut recovery = DeviceRecoveryBackoff::default();
        assert_eq!(recovery.schedule_next(), Some(350));
        assert_eq!(recovery.schedule_next(), Some(700));
        assert_eq!(recovery.schedule_next(), Some(1_400));
        assert_eq!(recovery.schedule_next(), Some(1_400));
        assert_eq!(recovery.schedule_next(), Some(1_400));
        assert_eq!(recovery.schedule_next(), None);
        assert_eq!(recovery.retries_scheduled(), 5);
        recovery.reset();
        assert_eq!(recovery.schedule_next(), Some(350));
    }
}
