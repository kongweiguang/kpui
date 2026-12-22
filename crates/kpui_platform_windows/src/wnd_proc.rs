// @author kongweiguang

//! Zero-user-code dispatch state, committed snapshot storage, and callback event routing.

use crate::lifecycle::WindowArena;
use crate::modal_pump::{ModalPump, OuterPhase};
use crate::reentrancy::{CallbackDepth, DeferredPlatformQueue};
use crate::timers::CaretBlinkSchedule;
use kpui_platform::{PlatformError, PlatformEvent};
use kpui_types::WindowId;
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Instant;

/// Callback state shared with one UI thread and never borrowed across an OS call.
#[derive(Debug)]
pub(crate) struct WndProcContext {
    pub(crate) arena: Mutex<WindowArena>,
    events: Mutex<DeferredPlatformQueue<PlatformEvent>>,
    hit_test_snapshots: Mutex<HashMap<WindowId, crate::titlebar::CommittedHitTestSnapshot>>,
    owned_popup_handles: Mutex<HashSet<isize>>,
    callback_depth: CallbackDepth,
    dropped_events: AtomicU64,
    owned_popup_count: AtomicUsize,
    modal_pump: Mutex<ModalPump>,
    caret_schedule: Mutex<CaretBlinkSchedule>,
    started_at: Instant,
    pending_high_surrogate: Mutex<Option<(WindowId, u16)>>,
}

impl WndProcContext {
    /// Creates fixed-capacity callback storage before any native window exists.
    pub(crate) fn new() -> Arc<Self> {
        Arc::new(Self {
            arena: Mutex::new(WindowArena::default()),
            events: Mutex::new(DeferredPlatformQueue::new(256)),
            hit_test_snapshots: Mutex::new(HashMap::new()),
            owned_popup_handles: Mutex::new(HashSet::new()),
            callback_depth: CallbackDepth::default(),
            dropped_events: AtomicU64::new(0),
            owned_popup_count: AtomicUsize::new(0),
            modal_pump: Mutex::new(ModalPump::default()),
            caret_schedule: Mutex::new(CaretBlinkSchedule::default()),
            started_at: Instant::now(),
            pending_high_surrogate: Mutex::new(None),
        })
    }

    /// Installs this context for synchronous callbacks during native calls and message dispatch.
    pub(crate) fn install(self: &Arc<Self>) -> ContextGuard {
        let previous = ACTIVE_CONTEXT.with(|active| active.replace(Some(self.clone())));
        ContextGuard { previous }
    }

    /// Removes the oldest event after the native callback has returned.
    pub(crate) fn pop_event(&self) -> Option<PlatformEvent> {
        self.events.try_lock().ok()?.pop()
    }

    /// Adds an event to the bounded queue from the outer host after native callbacks return.
    pub(crate) fn push_host_event(&self, event: PlatformEvent) {
        self.queue_event(event);
    }

    /// Returns whether a callback event remains queued.
    pub(crate) fn has_events(&self) -> bool {
        self.events.try_lock().is_ok_and(|queue| !queue.is_empty())
    }

    /// Publishes a replacement immutable hit-test snapshot outside the native callback.
    pub(crate) fn publish_hit_test_snapshot(
        &self,
        window: WindowId,
        snapshot: crate::titlebar::CommittedHitTestSnapshot,
    ) -> Result<(), PlatformError> {
        let mut snapshots = self
            .hit_test_snapshots
            .try_lock()
            .map_err(|_| PlatformError::BackendFailure("hit-test snapshots are reentrant"))?;
        snapshots.insert(window, snapshot);
        Ok(())
    }

    /// Reads the latest committed snapshot without entering layout or user code.
    fn hit_test_snapshot(
        &self,
        window: WindowId,
    ) -> Option<crate::titlebar::CommittedHitTestSnapshot> {
        self.hit_test_snapshots
            .try_lock()
            .ok()?
            .get(&window)
            .copied()
    }

    /// Adds or removes a native popup handle from the owned-window exclusion set.
    pub(crate) fn register_popup_handle(&self, hwnd: isize, visible: bool) {
        if let Ok(mut handles) = self.owned_popup_handles.try_lock() {
            if visible {
                handles.insert(hwnd);
            } else {
                handles.remove(&hwnd);
            }
        }
        if visible {
            self.owned_popup_count.fetch_add(1, Ordering::SeqCst);
        } else {
            let _ =
                self.owned_popup_count
                    .fetch_update(Ordering::SeqCst, Ordering::SeqCst, |count| {
                        count.checked_sub(1)
                    });
        }
    }

    /// Checks whether an activation target belongs to a popup owned by this host.
    fn is_owned_popup(&self, hwnd: isize) -> bool {
        self.owned_popup_handles
            .try_lock()
            .is_ok_and(|handles| handles.contains(&hwnd))
    }

    /// Returns whether an owned non-activating popup currently keeps the parent chrome active.
    fn has_owned_popups(&self) -> bool {
        self.owned_popup_count.load(Ordering::SeqCst) != 0
    }

    /// Updates outer phase and modal wake state using a nonblocking callback-safe lock.
    pub(crate) fn set_outer_phase(&self, phase: OuterPhase) {
        if let Ok(mut pump) = self.modal_pump.try_lock() {
            pump.set_outer_phase(phase);
        }
    }

    /// Mirrors the host wake latch into the modal pump's fallback check.
    pub(crate) fn set_wake_armed(&self, armed: bool) {
        if let Ok(mut pump) = self.modal_pump.try_lock() {
            pump.set_wake_armed(armed);
        }
    }

    /// Returns callback events dropped when fixed storage is full or reentered.
    #[cfg(test)]
    pub(crate) fn dropped_event_count(&self) -> u64 {
        self.dropped_events.load(Ordering::SeqCst)
    }

    /// Starts the caret inactivity clock and returns its first one-shot blink deadline.
    pub(super) fn record_caret_activity(&self) -> Option<u32> {
        let now = self
            .started_at
            .elapsed()
            .as_millis()
            .min(u128::from(u64::MAX)) as u64;
        let mut schedule = self.caret_schedule.try_lock().ok()?;
        schedule.record_activity(now);
        schedule.next_delay_ms(now)
    }

    /// Returns the next caret blink delay or stops scheduling after fifteen idle seconds.
    pub(super) fn caret_timer_fired(&self) -> Option<u32> {
        let now = self
            .started_at
            .elapsed()
            .as_millis()
            .min(u128::from(u64::MAX)) as u64;
        self.caret_schedule.try_lock().ok()?.next_delay_ms(now)
    }

    /// Takes a pending high surrogate for UTF-16 text normalization.
    pub(super) fn take_pending_high_surrogate(&self) -> Option<(WindowId, u16)> {
        self.pending_high_surrogate.try_lock().ok()?.take()
    }

    /// Stores a high surrogate until its matching low unit arrives.
    pub(super) fn set_pending_high_surrogate(&self, window: WindowId, unit: u16) {
        if let Ok(mut pending) = self.pending_high_surrogate.try_lock() {
            *pending = Some((window, unit));
        }
    }

    /// Clears a stale high surrogate before a standalone BMP character is emitted.
    pub(super) fn clear_pending_high_surrogate(&self) {
        if let Ok(mut pending) = self.pending_high_surrogate.try_lock() {
            *pending = None;
        }
    }

    /// Adds an event to the fixed FIFO, replacing the newest matching high-rate snapshot.
    pub(super) fn queue_event(&self, event: PlatformEvent) {
        let key = EventKey::from_event(&event);
        let Ok(mut queue) = self.events.try_lock() else {
            self.dropped_events.fetch_add(1, Ordering::SeqCst);
            return;
        };
        let result = if let Some(key) = key {
            queue.push_coalesced(event, |queued| EventKey::from_event(queued) == Some(key))
        } else {
            queue.push(event)
        };
        if result.is_err() {
            self.dropped_events.fetch_add(1, Ordering::SeqCst);
        }
    }
}

/// Restores the previous thread-local callback context after a native call returns.
pub(crate) struct ContextGuard {
    previous: Option<Arc<WndProcContext>>,
}

impl Drop for ContextGuard {
    fn drop(&mut self) {
        let previous = self.previous.take();
        ACTIVE_CONTEXT.with(|active| {
            active.replace(previous);
        });
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum EventKey {
    Resize(WindowId),
    Move(WindowId),
    Dpi(WindowId),
    Pointer(WindowId),
}

impl EventKey {
    /// Extracts keys only when a newer snapshot makes an older queued value obsolete.
    fn from_event(event: &PlatformEvent) -> Option<Self> {
        match event {
            PlatformEvent::Resized { window, .. } => Some(Self::Resize(*window)),
            PlatformEvent::Moved { window, .. } => Some(Self::Move(*window)),
            PlatformEvent::ScaleFactorChanged { window, .. } => Some(Self::Dpi(*window)),
            PlatformEvent::PointerMoved { window, .. } => Some(Self::Pointer(*window)),
            _ => None,
        }
    }
}

/// Identifies synchronous OS queries that must bypass user event dispatch.
pub(crate) const fn is_synchronous_snapshot_query(message: u32) -> bool {
    matches!(message, 0x0024 | 0x003d | 0x0083 | 0x0084 | 0x0288)
}

/// Classifies non-client mouse-downs that close transient popup stacks.
pub(crate) const fn is_nonclient_outside_press(message: u32) -> bool {
    matches!(message, 0x00a1 | 0x00a4 | 0x00a7)
}

/// Excludes activation changes that land on a popup owned by the same platform host.
pub(crate) const fn activation_is_outside_press(
    activation_state: u32,
    target_is_owned_popup: bool,
) -> bool {
    activation_state == 0 && !target_is_owned_popup
}

thread_local! {
    pub(super) static ACTIVE_CONTEXT: RefCell<Option<Arc<WndProcContext>>> = const { RefCell::new(None) };
}

#[cfg(windows)]
#[allow(
    unsafe_code,
    reason = "This module is the narrow Win32 callback FFI boundary"
)]
#[path = "wnd_proc/win32.rs"]
mod win32;

#[cfg(windows)]
pub(crate) use win32::window_proc;

#[cfg(not(windows))]
pub(crate) const fn classify_sync_query(_message: u32) -> bool {
    false
}
