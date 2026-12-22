// @author kongweiguang

//! Deadline-aware idle wait policy and race-free coalesced wake latch.

use core::sync::atomic::{AtomicBool, Ordering};

/// Event-loop deadline in monotonic milliseconds relative to runtime start.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Deadline {
    millis_from_start: u64,
}

impl Deadline {
    /// Constructs a millisecond deadline relative to runtime start.
    #[must_use]
    pub const fn from_millis(millis_from_start: u64) -> Self {
        Self { millis_from_start }
    }

    /// Returns the deadline timestamp in milliseconds.
    #[must_use]
    pub const fn millis(self) -> u64 {
        self.millis_from_start
    }
}

/// Describes whether the host is idle or waiting for an already scheduled frame.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct IdleContract {
    deadline: Option<Deadline>,
    frame_pending: bool,
}

impl IdleContract {
    /// Starts an idle wait with no deadline and no pending frame.
    #[must_use]
    pub const fn new() -> Self {
        Self {
            deadline: None,
            frame_pending: false,
        }
    }

    /// Sets the earliest deadline that should interrupt the wait.
    #[must_use]
    pub const fn with_deadline(mut self, deadline: Option<Deadline>) -> Self {
        self.deadline = deadline;
        self
    }

    /// Marks that a frame is pending and may use a bounded frame-latency wait.
    #[must_use]
    pub const fn with_frame_pending(mut self, frame_pending: bool) -> Self {
        self.frame_pending = frame_pending;
        self
    }

    /// Returns the scheduled deadline, if one exists.
    #[must_use]
    pub const fn deadline(self) -> Option<Deadline> {
        self.deadline
    }

    /// Returns whether frame work is pending.
    #[must_use]
    pub const fn frame_pending(self) -> bool {
        self.frame_pending
    }

    /// Returns the wait timeout; frame waits are always capped at 100ms.
    #[must_use]
    pub fn timeout_millis(self, now_millis: u64) -> Option<u32> {
        let deadline_timeout = self.deadline.map(|deadline| {
            deadline
                .millis()
                .saturating_sub(now_millis)
                .min(u64::from(u32::MAX)) as u32
        });
        if self.frame_pending {
            Some(deadline_timeout.unwrap_or(100).min(100))
        } else {
            deadline_timeout
        }
    }

    /// Returns the number of native handles required by this wait mode.
    #[must_use]
    pub const fn wait_handle_count(self) -> usize {
        if self.frame_pending { 2 } else { 1 }
    }

    /// Reports whether a renderer latency handle belongs in the wait set.
    #[must_use]
    pub const fn includes_frame_latency_handle(self) -> bool {
        self.frame_pending
    }
}

/// Edge-latched wake protocol; the host hook signals its kernel event before posting a message.
#[derive(Debug, Default)]
pub struct CoalescedWaker {
    wake_armed: AtomicBool,
}

impl CoalescedWaker {
    /// Creates a latch with no pending wake request.
    #[must_use]
    pub const fn new() -> Self {
        Self {
            wake_armed: AtomicBool::new(false),
        }
    }

    /// Arms the latch and returns true only to the producer that observes the rising edge.
    #[inline]
    pub fn request_wake(&self) -> bool {
        !self.wake_armed.swap(true, Ordering::SeqCst)
    }

    /// Runs a host-provided signaler on the rising edge after arming the latch.
    #[inline]
    pub fn request_wake_with(&self, signal: impl FnOnce()) -> bool {
        let newly_armed = self.request_wake();
        if newly_armed {
            signal();
        }
        newly_armed
    }

    /// Clears the latch before a consumer begins draining its mailbox.
    #[inline]
    pub fn begin_drain(&self) {
        self.wake_armed.store(false, Ordering::SeqCst);
    }

    /// Rearms and signals when a mailbox remains nonempty after a drain pass.
    #[inline]
    pub fn finish_drain_with(&self, mailbox_nonempty: bool, signal: impl FnOnce()) -> bool {
        if mailbox_nonempty && !self.wake_armed.swap(true, Ordering::SeqCst) {
            signal();
            true
        } else {
            false
        }
    }

    /// Consumes and clears a pending latch, preserving the legacy source-level operation.
    #[inline]
    pub fn take_wake(&self) -> bool {
        self.wake_armed.swap(false, Ordering::SeqCst)
    }

    /// Checks whether a wake request is armed.
    #[inline]
    #[must_use]
    pub fn is_pending(&self) -> bool {
        self.wake_armed.load(Ordering::SeqCst)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Verifies the latch signals only once per drain cycle and can be rearmed for remaining work.
    #[test]
    fn coalesced_waker_hooks_rising_edge_and_rearms_after_drain() {
        let waker = CoalescedWaker::new();
        let signals = AtomicBool::new(false);
        assert!(waker.request_wake_with(|| signals.store(true, Ordering::SeqCst)));
        assert!(!waker.request_wake_with(|| panic!("coalesced wake signaled twice")));
        assert!(signals.load(Ordering::SeqCst));
        waker.begin_drain();
        assert!(waker.finish_drain_with(true, || signals.store(false, Ordering::SeqCst)));
        assert!(waker.is_pending());
        assert!(waker.take_wake());
    }

    /// Verifies idle deadlines saturate and idle waits omit frame-latency handles.
    #[test]
    fn idle_contract_keeps_idle_waits_deadline_aware_without_latency_handles() {
        let idle = IdleContract::new();
        assert_eq!(idle.timeout_millis(0), None);
        assert!(!idle.includes_frame_latency_handle());
        let scheduled = idle.with_deadline(Some(Deadline::from_millis(250)));
        assert_eq!(scheduled.timeout_millis(100), Some(150));
        assert_eq!(scheduled.timeout_millis(300), Some(0));
        let frame = scheduled.with_frame_pending(true);
        assert!(frame.includes_frame_latency_handle());
        assert_eq!(frame.wait_handle_count(), 2);
        assert_eq!(frame.timeout_millis(0), Some(100));
        assert_eq!(frame.timeout_millis(200), Some(50));
        assert_eq!(idle.wait_handle_count(), 1);
    }
}
