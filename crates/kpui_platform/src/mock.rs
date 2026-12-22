// @author kongweiguang

//! Deterministic headless host and injectable wake-message failure model.

use crate::{
    CoalescedWaker, PlatformCommand, PlatformError, PlatformEvent, PlatformHost, WindowConfig,
    WindowId,
};
use core::num::NonZeroU32;
use core::sync::atomic::{AtomicU64, Ordering};
use std::collections::{HashSet, VecDeque};
use std::sync::{Arc, Mutex, MutexGuard};

/// Simulated failure returned when the native message queue has no quota left.
#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PostMessageError {
    NotEnoughQuota,
}

#[derive(Debug)]
enum PostMessageOutcome {
    Success,
    Failure(PostMessageError),
}

#[derive(Debug, Default)]
struct SignalState {
    event_signaled: bool,
    post_attempts: u64,
    post_failures: u64,
    last_error: Option<PostMessageError>,
    scripted: VecDeque<PostMessageOutcome>,
}

#[derive(Debug, Default)]
struct WindowState {
    next_index: u32,
    live: HashSet<WindowId>,
    events: VecDeque<PlatformEvent>,
}

#[derive(Debug, Default)]
struct MockState {
    waker: CoalescedWaker,
    pending_work: AtomicU64,
    drained_work: AtomicU64,
    signal: Mutex<SignalState>,
    windows: Mutex<WindowState>,
}

/// Headless deterministic `PlatformHost` with a zero-HWND wake signal model.
#[derive(Clone, Debug, Default)]
pub struct MockPlatformHost {
    shared: Arc<MockState>,
}

impl MockPlatformHost {
    /// Creates an empty headless host.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Scripts the next `count` message posts to fail with `ERROR_NOT_ENOUGH_QUOTA`.
    pub fn script_post_message_quota_failures(&self, count: usize) {
        let mut signal = lock_recover(&self.shared.signal);
        signal.scripted.extend(
            (0..count).map(|_| PostMessageOutcome::Failure(PostMessageError::NotEnoughQuota)),
        );
    }

    /// Adds mailbox work before arming and signaling the coalesced wake latch.
    pub fn enqueue_work(&self, count: usize) -> Result<(), PlatformError> {
        let count = u64::try_from(count)
            .map_err(|_| PlatformError::BackendFailure("work count overflow"))?;
        self.shared
            .pending_work
            .fetch_update(Ordering::SeqCst, Ordering::SeqCst, |pending| {
                pending.checked_add(count)
            })
            .map_err(|_| PlatformError::BackendFailure("work mailbox overflow"))?;
        self.request_wakeup()
    }

    /// Consumes one event signal, clears the latch before draining, and re-signals remaining work.
    pub fn drain_work_with_hook(&self, after_batch: impl FnOnce(&Self)) -> u64 {
        lock_recover(&self.shared.signal).event_signaled = false;
        self.shared.waker.begin_drain();
        let batch = self.shared.pending_work.swap(0, Ordering::SeqCst);
        self.shared.drained_work.fetch_add(batch, Ordering::SeqCst);
        after_batch(self);
        let mailbox_nonempty = self.shared.pending_work.load(Ordering::SeqCst) != 0;
        self.shared
            .waker
            .finish_drain_with(mailbox_nonempty, || self.signal_kernel_then_post());
        batch
    }

    /// Drains one deterministic mailbox batch without injecting an interleaving producer.
    pub fn drain_work(&self) -> u64 {
        self.drain_work_with_hook(|_| {})
    }

    /// Returns queued work that has not yet been drained.
    #[must_use]
    pub fn pending_work(&self) -> u64 {
        self.shared.pending_work.load(Ordering::SeqCst)
    }

    /// Returns the total number of work items drained by this host.
    #[must_use]
    pub fn drained_work(&self) -> u64 {
        self.shared.drained_work.load(Ordering::SeqCst)
    }

    /// Returns whether the auto-reset event model currently has a signal.
    #[must_use]
    pub fn kernel_event_signaled(&self) -> bool {
        lock_recover(&self.shared.signal).event_signaled
    }

    /// Returns whether the wake latch is armed.
    #[must_use]
    pub fn wake_armed(&self) -> bool {
        self.shared.waker.is_pending()
    }

    /// Returns the number of best-effort message posts attempted.
    #[must_use]
    pub fn post_message_attempts(&self) -> u64 {
        lock_recover(&self.shared.signal).post_attempts
    }

    /// Returns the number of simulated message posts that failed.
    #[must_use]
    pub fn post_message_failures(&self) -> u64 {
        lock_recover(&self.shared.signal).post_failures
    }

    /// Returns the last simulated post error, if a post failed.
    #[must_use]
    pub fn last_post_message_error(&self) -> Option<PostMessageError> {
        lock_recover(&self.shared.signal).last_error
    }

    /// Reports the idle wait set size; this host never owns a frame-latency handle.
    #[must_use]
    pub const fn idle_wait_handle_count(&self) -> usize {
        1
    }

    /// Reports the number of frame-latency handles owned by the headless host.
    #[must_use]
    pub const fn frame_latency_handle_count(&self) -> usize {
        0
    }

    /// Appends a normalized event for deterministic host tests.
    pub fn push_event(&self, event: PlatformEvent) {
        lock_recover(&self.shared.windows).events.push_back(event);
    }

    /// Sets the modeled kernel event before attempting the best-effort message post.
    fn signal_kernel_then_post(&self) {
        let mut state = lock_recover(&self.shared.signal);
        state.event_signaled = true;
        state.post_attempts = state.post_attempts.saturating_add(1);
        match state
            .scripted
            .pop_front()
            .unwrap_or(PostMessageOutcome::Success)
        {
            PostMessageOutcome::Success => {}
            PostMessageOutcome::Failure(error) => {
                state.post_failures = state.post_failures.saturating_add(1);
                state.last_error = Some(error);
            }
        }
    }
}

impl PlatformHost for MockPlatformHost {
    /// Validates the configuration and allocates a deterministic logical window ID.
    fn create_window(&mut self, config: WindowConfig) -> Result<WindowId, PlatformError> {
        config.validate()?;
        let mut windows = lock_recover(&self.shared.windows);
        let index = windows.next_index;
        windows.next_index = index
            .checked_add(1)
            .ok_or(PlatformError::BackendFailure("window id index exhausted"))?;
        let id = WindowId::new(index, NonZeroU32::MIN);
        windows.live.insert(id);
        Ok(id)
    }

    /// Returns queued events or a deterministic timeout event without creating an HWND.
    fn next_event(
        &mut self,
        _deadline: Option<crate::Deadline>,
    ) -> Result<PlatformEvent, PlatformError> {
        if let Some(event) = lock_recover(&self.shared.windows).events.pop_front() {
            return Ok(event);
        }
        if self.kernel_event_signaled() || self.pending_work() != 0 || self.wake_armed() {
            self.drain_work();
            return Ok(PlatformEvent::WakeRequested);
        }
        Ok(PlatformEvent::IdleTimeout)
    }

    /// Arms and signals the deterministic host's kernel-event model.
    fn request_wakeup(&self) -> Result<(), PlatformError> {
        self.shared
            .waker
            .request_wake_with(|| self.signal_kernel_then_post());
        Ok(())
    }

    /// Validates scoped commands against the live window set.
    fn apply(&mut self, command: PlatformCommand) -> Result<(), PlatformError> {
        if let Some(window) = command.window()
            && !lock_recover(&self.shared.windows).live.contains(&window)
        {
            return Err(PlatformError::UnknownWindow(window));
        }
        Ok(())
    }

    /// Removes a live window and queues the matching destruction event.
    fn close_window(&mut self, window: WindowId) -> Result<(), PlatformError> {
        let mut windows = lock_recover(&self.shared.windows);
        if !windows.live.remove(&window) {
            return Err(PlatformError::UnknownWindow(window));
        }
        windows
            .events
            .push_back(PlatformEvent::WindowDestroyed { window });
        Ok(())
    }
}

/// Recovers a poisoned mutex because host state remains structurally valid after a test panic.
fn lock_recover<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    match mutex.lock() {
        Ok(guard) => guard,
        Err(poisoned) => poisoned.into_inner(),
    }
}
