// @author kongweiguang

//! Zero-user-code Win32 dispatch bridge and bounded callback event routing.

use crate::lifecycle::WindowArena;
use crate::reentrancy::{CallbackBoundary, CallbackDepth, DeferredPlatformQueue};
use kpui_platform::PlatformEvent;
use std::cell::RefCell;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

/// Callback state shared with one UI thread and never borrowed across an OS call.
#[derive(Debug)]
pub(crate) struct WndProcContext {
    pub(crate) arena: Mutex<WindowArena>,
    events: Mutex<DeferredPlatformQueue<PlatformEvent>>,
    callback_depth: CallbackDepth,
    dropped_events: AtomicU64,
    pending_high_surrogate: Mutex<Option<(kpui_platform::WindowId, u16)>>,
}

impl WndProcContext {
    /// Creates the window arena and reserves callback queue storage before window creation.
    pub(crate) fn new() -> Arc<Self> {
        Arc::new(Self {
            arena: Mutex::new(WindowArena::default()),
            events: Mutex::new(DeferredPlatformQueue::new(256)),
            callback_depth: CallbackDepth::default(),
            dropped_events: AtomicU64::new(0),
            pending_high_surrogate: Mutex::new(None),
        })
    }

    /// Installs this context for synchronous callbacks during Win32 calls and message dispatch.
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

    /// Returns events dropped because the fixed callback queue was full or reentered.
    #[cfg(test)]
    pub(crate) fn dropped_event_count(&self) -> u64 {
        self.dropped_events.load(Ordering::SeqCst)
    }

    /// Takes and clears a pending high surrogate for UTF-16 text normalization.
    fn take_pending_high_surrogate(&self) -> Option<(kpui_platform::WindowId, u16)> {
        self.pending_high_surrogate.try_lock().ok()?.take()
    }

    /// Stores a pending high surrogate for its source window.
    fn set_pending_high_surrogate(&self, window: kpui_platform::WindowId, unit: u16) {
        if let Ok(mut pending) = self.pending_high_surrogate.try_lock() {
            *pending = Some((window, unit));
        }
    }

    /// Clears a stale high surrogate before emitting a standalone BMP character.
    fn clear_pending_high_surrogate(&self) {
        if let Ok(mut pending) = self.pending_high_surrogate.try_lock() {
            *pending = None;
        }
    }

    /// Adds an event to the bounded FIFO, replacing the latest matching high-rate snapshot.
    fn queue_event(&self, event: PlatformEvent) {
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
    Resize(kpui_platform::WindowId),
    Move(kpui_platform::WindowId),
    Dpi(kpui_platform::WindowId),
    Pointer(kpui_platform::WindowId),
}

impl EventKey {
    /// Extracts a coalescing key only for events whose newest snapshot supersedes older data.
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

/// Classifies OS queries that must return synchronously without entering the input queue.
pub(crate) const fn is_synchronous_snapshot_query(message: u32) -> bool {
    matches!(message, 0x0024 | 0x003d | 0x0083 | 0x0084 | 0x0288)
}

thread_local! {
    static ACTIVE_CONTEXT: RefCell<Option<Arc<WndProcContext>>> = const { RefCell::new(None) };
}

#[cfg(windows)]
#[allow(
    unsafe_code,
    reason = "This module is the minimal Win32 callback FFI boundary"
)]
mod win32 {
    use super::{ACTIVE_CONTEXT, CallbackBoundary, PlatformEvent, is_synchronous_snapshot_query};
    use crate::bootstrap::WAKE_MESSAGE;
    use crate::lifecycle::WindowLifecycleState;
    use kpui_platform::PointerButton;
    use kpui_types::{Point, Px, ScaleFactor, Size, WindowId};
    use windows_sys::Win32::Foundation::{
        GetLastError, HWND, LPARAM, LRESULT, SetLastError, WPARAM,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        CREATESTRUCTW, DefWindowProcW, GWLP_USERDATA, GetWindowLongPtrW, KillTimer, SIZE_MINIMIZED,
        SetWindowLongPtrW, WM_CAPTURECHANGED, WM_CHAR, WM_CLOSE, WM_DPICHANGED, WM_FONTCHANGE,
        WM_IME_ENDCOMPOSITION, WM_IME_STARTCOMPOSITION, WM_KEYDOWN, WM_KEYUP, WM_KILLFOCUS,
        WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MBUTTONDOWN, WM_MBUTTONUP, WM_MOUSEMOVE, WM_MOVE,
        WM_NCCREATE, WM_NCDESTROY, WM_RBUTTONDOWN, WM_RBUTTONUP, WM_SETFOCUS, WM_SIZE, WM_TIMER,
    };

    const WM_MOUSELEAVE: u32 = 0x02a3;

    /// Top-level window callback that routes only snapshots and bounded normalized events.
    ///
    /// # Safety
    /// Windows supplies the HWND and message payloads; pointer payloads are read only for the
    /// `WM_NCCREATE` structure owned by the synchronous `CreateWindowExW` call.
    pub(crate) unsafe extern "system" fn window_proc(
        hwnd: HWND,
        message: u32,
        wparam: WPARAM,
        lparam: LPARAM,
    ) -> LRESULT {
        let context =
            ACTIVE_CONTEXT.with(|active| active.try_borrow().ok().and_then(|slot| slot.clone()));
        let Some(context) = context else {
            // SAFETY: forwarding untouched parameters to the operating system default procedure is valid for this callback.
            return unsafe { DefWindowProcW(hwnd, message, wparam, lparam) };
        };
        let Ok(_boundary) = CallbackBoundary::enter(&context.callback_depth) else {
            // SAFETY: no host state is touched when callback depth is exhausted.
            return unsafe { DefWindowProcW(hwnd, message, wparam, lparam) };
        };
        if message == WM_NCCREATE {
            return attach_during_create(&context, hwnd, lparam);
        }
        if message == WM_NCDESTROY {
            detach_during_destroy(&context, hwnd);
            // SAFETY: default cleanup must run after the platform cleared its own user data.
            return unsafe { DefWindowProcW(hwnd, message, wparam, lparam) };
        }
        if is_synchronous_snapshot_query(message) {
            // SAFETY: system snapshot queries bypass the async queue and return immediately through Win32.
            return unsafe { DefWindowProcW(hwnd, message, wparam, lparam) };
        }
        if message == WAKE_MESSAGE {
            context.queue_event(PlatformEvent::WakeRequested);
            return 0;
        }
        if message == WM_FONTCHANGE {
            context.queue_event(PlatformEvent::FontCollectionChanged);
            return 0;
        }
        let Some(window) = window_id(hwnd) else {
            // SAFETY: message-only wake windows and unassociated handles use normal Win32 behavior.
            return unsafe { DefWindowProcW(hwnd, message, wparam, lparam) };
        };
        if let Some(result) = route_message(&context, hwnd, message, wparam, lparam, window) {
            return result;
        }
        // SAFETY: unhandled messages are passed through with no user callback or mutable arena borrow.
        unsafe { DefWindowProcW(hwnd, message, wparam, lparam) }
    }

    /// Associates the generation ID with the HWND during `WM_NCCREATE`.
    fn attach_during_create(
        context: &super::WndProcContext,
        hwnd: HWND,
        lparam: LPARAM,
    ) -> LRESULT {
        if lparam == 0 {
            return 1;
        }
        // SAFETY: Windows passes a live CREATESTRUCTW pointer in WM_NCCREATE for this synchronous creation callback.
        let create_data = unsafe { (*(lparam as *const CREATESTRUCTW)).lpCreateParams };
        let raw = create_data as usize as u64;
        let id = WindowId::from_raw(raw);
        if !id.is_defined() {
            return 0;
        }
        // SAFETY: the window is in WM_NCCREATE and the ID is stored as an integer, never as an owned pointer.
        unsafe { SetLastError(0) };
        // SAFETY: hwnd is the live creation target and the integer fits GWLP_USERDATA on the 64-bit target.
        let previous = unsafe { SetWindowLongPtrW(hwnd, GWLP_USERDATA, raw as isize) };
        // SAFETY: GetLastError reads the error for the immediately preceding setter call.
        let error = unsafe { GetLastError() };
        if previous == 0 && error != 0 {
            return 0;
        }
        let attached = context
            .arena
            .try_lock()
            .ok()
            .and_then(|mut arena| arena.attach(id, hwnd as isize).ok())
            .is_some();
        if attached { 1 } else { 0 }
    }

    /// Clears `GWLP_USERDATA` and detaches the arena slot exactly once at `WM_NCDESTROY`.
    fn detach_during_destroy(context: &super::WndProcContext, hwnd: HWND) {
        // SAFETY: hwnd is in WM_NCDESTROY and still identifies the slot being detached.
        let raw = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) } as u64;
        if raw == 0 {
            return;
        }
        // SAFETY: `hwnd` is in WM_NCDESTROY and this callback is the sole native detach point.
        unsafe { SetLastError(0) };
        // SAFETY: clearing the integer user-data slot is valid while the HWND is being destroyed.
        let _ = unsafe { SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0) };
        if let Ok(mut arena) = context.arena.try_lock() {
            let _ = arena.detach_after_nc_destroy(WindowId::from_raw(raw));
        }
    }

    /// Routes asynchronous messages to a bounded queue and synchronous queries to `DefWindowProcW`.
    fn route_message(
        context: &super::WndProcContext,
        hwnd: HWND,
        message: u32,
        wparam: WPARAM,
        lparam: LPARAM,
        window: WindowId,
    ) -> Option<LRESULT> {
        match message {
            WM_CLOSE => {
                if let Ok(mut arena) = context.arena.try_lock() {
                    let _ = arena.transition(window, WindowLifecycleState::Closing);
                }
                context.queue_event(PlatformEvent::CloseRequested { window });
                Some(0)
            }
            WM_SIZE => Some(queue_size(context, hwnd, window, wparam, lparam)),
            WM_DPICHANGED => Some(queue_dpi(context, window, wparam)),
            WM_MOVE => Some(queue_move(context, window, lparam)),
            WM_MOUSEMOVE => Some(queue_pointer(context, window, lparam)),
            WM_LBUTTONDOWN | WM_LBUTTONUP => Some(queue_pointer_button(
                context,
                window,
                PointerButton::Primary,
                message == WM_LBUTTONDOWN,
                lparam,
            )),
            WM_RBUTTONDOWN | WM_RBUTTONUP => Some(queue_pointer_button(
                context,
                window,
                PointerButton::Secondary,
                message == WM_RBUTTONDOWN,
                lparam,
            )),
            WM_MBUTTONDOWN | WM_MBUTTONUP => Some(queue_pointer_button(
                context,
                window,
                PointerButton::Middle,
                message == WM_MBUTTONDOWN,
                lparam,
            )),
            WM_MOUSELEAVE => Some(queue_pointer_left(context, window)),
            WM_CAPTURECHANGED => Some(queue_capture_lost(context, window)),
            WM_SETFOCUS | WM_KILLFOCUS => {
                Some(queue_focus(context, window, message == WM_SETFOCUS))
            }
            WM_KEYDOWN | WM_KEYUP => Some(queue_key(context, window, message, wparam)),
            WM_CHAR => Some(queue_char(context, window, wparam)),
            WM_IME_STARTCOMPOSITION | WM_IME_ENDCOMPOSITION => {
                context.queue_event(PlatformEvent::ImeComposition {
                    window,
                    composition: String::new(),
                });
                Some(0)
            }
            WM_TIMER => {
                // SAFETY: one-shot timer IDs are killed at first delivery on their owning HWND.
                let _ = unsafe { KillTimer(hwnd, wparam) };
                Some(0)
            }
            _ => None,
        }
    }

    /// Coalesces resize notifications and leaves backing-size validation to the host layer.
    fn queue_size(
        context: &super::WndProcContext,
        hwnd: HWND,
        window: WindowId,
        wparam: WPARAM,
        lparam: LPARAM,
    ) -> LRESULT {
        if wparam as u32 == SIZE_MINIMIZED {
            context.queue_event(PlatformEvent::Minimized { window });
            return 0;
        }
        let width_px = (lparam as u32 & 0xffff) as f32;
        let height_px = ((lparam as u32 >> 16) & 0xffff) as f32;
        let scale_factor = scale_factor_for_window(hwnd);
        let scale = scale_factor.value() as f32;
        context.queue_event(PlatformEvent::Resized {
            window,
            size: Size::new(Px(width_px / scale), Px(height_px / scale)),
            scale_factor,
        });
        0
    }

    /// Reads the current window DPI and falls back to standard scale on an invalid result.
    fn scale_factor_for_window(hwnd: HWND) -> ScaleFactor {
        // SAFETY: hwnd is the live callback target provided by Windows.
        let dpi = unsafe { windows_sys::Win32::UI::HiDpi::GetDpiForWindow(hwnd) };
        match ScaleFactor::new(f64::from(dpi) / 96.0) {
            Ok(scale_factor) => scale_factor,
            Err(_) => ScaleFactor::STANDARD_1X,
        }
    }

    /// Queues a valid DPI scale factor without dereferencing the suggested-frame pointer.
    fn queue_dpi(context: &super::WndProcContext, window: WindowId, wparam: WPARAM) -> LRESULT {
        let dpi = (wparam & 0xffff) as f64;
        if let Ok(scale_factor) = ScaleFactor::new(dpi / 96.0) {
            context.queue_event(PlatformEvent::ScaleFactorChanged {
                window,
                scale_factor,
            });
        }
        0
    }

    /// Converts signed 16-bit client movement coordinates to logical points.
    fn queue_move(context: &super::WndProcContext, window: WindowId, lparam: LPARAM) -> LRESULT {
        context.queue_event(PlatformEvent::Moved {
            window,
            position: point_from_lparam(lparam),
        });
        0
    }

    /// Coalesces pointer position snapshots until the outer loop drains the queue.
    fn queue_pointer(context: &super::WndProcContext, window: WindowId, lparam: LPARAM) -> LRESULT {
        context.queue_event(PlatformEvent::PointerMoved {
            window,
            position: point_from_lparam(lparam),
        });
        0
    }

    /// Queues a pointer button event with signed client coordinates.
    fn queue_pointer_button(
        context: &super::WndProcContext,
        window: WindowId,
        button: PointerButton,
        pressed: bool,
        lparam: LPARAM,
    ) -> LRESULT {
        context.queue_event(PlatformEvent::PointerButton {
            window,
            button,
            pressed,
            position: point_from_lparam(lparam),
        });
        0
    }

    /// Queues pointer departure without invoking application code.
    fn queue_pointer_left(context: &super::WndProcContext, window: WindowId) -> LRESULT {
        context.queue_event(PlatformEvent::PointerLeft { window });
        0
    }

    /// Converts packed signed client coordinates to a logical point.
    fn point_from_lparam(lparam: LPARAM) -> Point<Px> {
        let packed = lparam as u32;
        Point::new(
            Px((packed as u16 as i16) as f32),
            Px(((packed >> 16) as u16 as i16) as f32),
        )
    }

    /// Adds capture-loss lifecycle information to the deferred queue.
    fn queue_capture_lost(context: &super::WndProcContext, window: WindowId) -> LRESULT {
        context.queue_event(PlatformEvent::PointerCaptureLost { window });
        0
    }

    /// Queues focus state for the application loop.
    fn queue_focus(context: &super::WndProcContext, window: WindowId, focused: bool) -> LRESULT {
        context.queue_event(PlatformEvent::Focused { window, focused });
        0
    }

    /// Queues normalized virtual-key state without invoking application code.
    fn queue_key(
        context: &super::WndProcContext,
        window: WindowId,
        message: u32,
        wparam: WPARAM,
    ) -> LRESULT {
        context.queue_event(PlatformEvent::KeyInput {
            window,
            virtual_key: wparam as u32,
            pressed: message == WM_KEYDOWN,
            modifiers: 0,
        });
        0
    }

    /// Reassembles UTF-16 surrogate pairs so non-BMP text is not lost in `WM_CHAR` dispatch.
    fn queue_char(context: &super::WndProcContext, window: WindowId, wparam: WPARAM) -> LRESULT {
        let unit = wparam as u16;
        if (0xd800..=0xdbff).contains(&unit) {
            context.set_pending_high_surrogate(window, unit);
            return 0;
        }
        let codepoint = if (0xdc00..=0xdfff).contains(&unit) {
            let Some((owner, high)) = context.take_pending_high_surrogate() else {
                return 0;
            };
            if owner != window {
                return 0;
            }
            0x1_0000 + (u32::from(high - 0xd800) << 10) + u32::from(unit - 0xdc00)
        } else {
            context.clear_pending_high_surrogate();
            u32::from(unit)
        };
        if let Some(character) = char::from_u32(codepoint) {
            context.queue_event(PlatformEvent::TextInput {
                window,
                text: character.to_string(),
            });
        }
        0
    }

    /// Reads the integer handle identity from the native window user-data slot.
    fn window_id(hwnd: HWND) -> Option<WindowId> {
        // SAFETY: the API reads this callback HWND's integer user-data slot while the HWND is alive.
        let raw = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) } as u64;
        let id = WindowId::from_raw(raw);
        id.is_defined().then_some(id)
    }
}

#[cfg(windows)]
pub(crate) use win32::window_proc;

#[cfg(not(windows))]
pub(crate) const fn classify_sync_query(_message: u32) -> bool {
    false
}
