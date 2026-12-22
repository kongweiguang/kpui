// @author kongweiguang

//! Win32 callback routing for titlebar snapshots, modal resize, and normalized input.

use super::{
    ACTIVE_CONTEXT, WndProcContext, activation_is_outside_press, is_nonclient_outside_press,
    is_synchronous_snapshot_query,
};
use crate::bootstrap::WAKE_MESSAGE;
use crate::lifecycle::WindowLifecycleState;
use crate::modal_pump::{MODAL_PUMP_PERIOD_MS, TIMER_MODAL_PUMP};
use crate::{modal_pump::ModalTick, timers};
use kpui_platform::{PlatformEvent, PointerButton};
use kpui_types::{DevicePx, Point, ScaleFactor, WindowId};
use std::ptr;
use windows_sys::Win32::Foundation::{GetLastError, HWND, LPARAM, LRESULT, SetLastError, WPARAM};
use windows_sys::Win32::Graphics::Gdi::InvalidateRect;
use windows_sys::Win32::UI::HiDpi::GetDpiForWindow;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CREATESTRUCTW, DefWindowProcW, GWLP_USERDATA, GetWindowLongPtrW, HTCLIENT, KillTimer,
    SIZE_MINIMIZED, SetTimer, SetWindowLongPtrW, WA_INACTIVE, WM_ACTIVATE, WM_ACTIVATEAPP,
    WM_CANCELMODE, WM_CAPTURECHANGED, WM_CHAR, WM_CLOSE, WM_DPICHANGED, WM_ENTERSIZEMOVE,
    WM_EXITSIZEMOVE, WM_FONTCHANGE, WM_IME_ENDCOMPOSITION, WM_IME_STARTCOMPOSITION, WM_KEYDOWN,
    WM_KEYUP, WM_KILLFOCUS, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MBUTTONDOWN, WM_MBUTTONUP,
    WM_MOUSEMOVE, WM_MOVE, WM_NCACTIVATE, WM_NCCALCSIZE, WM_NCDESTROY, WM_NCHITTEST,
    WM_NCLBUTTONDOWN, WM_NCMBUTTONDOWN, WM_NCRBUTTONDOWN, WM_RBUTTONDOWN, WM_RBUTTONUP,
    WM_SETFOCUS, WM_SIZE, WM_TIMER,
};

const WM_MOUSELEAVE: u32 = 0x02a3;

/// Top-level callback that only reads committed snapshots and queues bounded events.
///
/// # Safety
/// Windows supplies the HWND and message payloads. The only payload pointer read here is the
/// live `CREATESTRUCTW` passed synchronously during `WM_NCCREATE`.
pub(crate) unsafe extern "system" fn window_proc(
    hwnd: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    let context =
        ACTIVE_CONTEXT.with(|active| active.try_borrow().ok().and_then(|slot| slot.clone()));
    let Some(context) = context else {
        // SAFETY: forwarding untouched callback arguments to the system default procedure is valid.
        return unsafe { DefWindowProcW(hwnd, message, wparam, lparam) };
    };
    let Ok(_boundary) = crate::reentrancy::CallbackBoundary::enter(&context.callback_depth) else {
        // SAFETY: state is untouched when callback depth is exhausted.
        return unsafe { DefWindowProcW(hwnd, message, wparam, lparam) };
    };
    if message == windows_sys::Win32::UI::WindowsAndMessaging::WM_NCCREATE {
        return attach_during_create(&context, hwnd, lparam);
    }
    if message == WM_NCDESTROY {
        detach_during_destroy(&context, hwnd);
        // SAFETY: default cleanup runs after the platform clears its integer user-data slot.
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
        // SAFETY: message-only windows and unassociated HWNDs keep default Win32 behavior.
        return unsafe { DefWindowProcW(hwnd, message, wparam, lparam) };
    };
    if (is_synchronous_snapshot_query(message)
        || message == WM_NCCALCSIZE
        || message == WM_NCHITTEST)
        && let Some(result) = route_snapshot_query(&context, hwnd, message, wparam, lparam, window)
    {
        return result;
    }
    if let Some(result) = route_message(&context, hwnd, message, wparam, lparam, window) {
        return result;
    }
    // SAFETY: unhandled messages pass through without user callbacks or held arena borrows.
    unsafe { DefWindowProcW(hwnd, message, wparam, lparam) }
}

/// Associates a packed generation ID with the HWND during `WM_NCCREATE`.
fn attach_during_create(context: &WndProcContext, hwnd: HWND, lparam: LPARAM) -> LRESULT {
    if lparam == 0 {
        return 1;
    }
    // SAFETY: Windows supplies a live CREATESTRUCTW pointer during synchronous window creation.
    let create_data = unsafe { (*(lparam as *const CREATESTRUCTW)).lpCreateParams };
    let raw = create_data as usize as u64;
    let id = WindowId::from_raw(raw);
    if !id.is_defined() {
        return 0;
    }
    // SAFETY: setting last error before the pointer-sized setter distinguishes a stored zero result.
    unsafe { SetLastError(0) };
    // SAFETY: hwnd is the live creation target and the user-data value is a packed integer ID.
    let previous = unsafe { SetWindowLongPtrW(hwnd, GWLP_USERDATA, raw as isize) };
    // SAFETY: reads the error from the immediately preceding setter.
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

/// Clears the integer user-data value and detaches exactly once at `WM_NCDESTROY`.
fn detach_during_destroy(context: &WndProcContext, hwnd: HWND) {
    // SAFETY: hwnd remains valid while Windows delivers WM_NCDESTROY.
    let raw = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) } as u64;
    if raw == 0 {
        return;
    }
    // SAFETY: clearing this HWND's integer user-data slot is valid during final destruction.
    unsafe { SetLastError(0) };
    // SAFETY: hwnd is still alive in WM_NCDESTROY and the slot contains no owning pointer.
    let _ = unsafe { SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0) };
    if let Ok(mut arena) = context.arena.try_lock() {
        let _ = arena.detach_after_nc_destroy(WindowId::from_raw(raw));
    }
}

/// Routes synchronous titlebar queries using committed geometry only.
fn route_snapshot_query(
    context: &WndProcContext,
    hwnd: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
    window: WindowId,
) -> Option<LRESULT> {
    if message == WM_NCCALCSIZE {
        // SAFETY: this branch is reached only for the live WM_NCCALCSIZE callback and validates its pointer.
        return unsafe { crate::titlebar::handle_nccalcsize(hwnd, wparam, lparam) };
    }
    if message == WM_NCHITTEST {
        let snapshot = context.hit_test_snapshot(window);
        let point = physical_point_from_lparam(lparam);
        return Some(snapshot.map_or(HTCLIENT as LRESULT, |value| {
            value.hit_test(point) as LRESULT
        }));
    }
    if is_synchronous_snapshot_query(message) {
        return None;
    }
    None
}

/// Routes state transitions and input without invoking reducers or component drivers.
fn route_message(
    context: &WndProcContext,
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
        WM_ENTERSIZEMOVE => Some(enter_size_move(context, hwnd)),
        WM_EXITSIZEMOVE => Some(exit_size_move(context, hwnd, window)),
        WM_SIZE => Some(queue_size(context, hwnd, window, wparam, lparam)),
        WM_TIMER => route_timer(context, hwnd, wparam),
        WM_DPICHANGED => Some(queue_dpi(context, window, wparam)),
        WM_MOVE => Some(queue_move(context, window, lparam)),
        WM_MOUSEMOVE => {
            arm_caret_timer(context, hwnd);
            Some(queue_pointer(context, window, lparam))
        }
        WM_LBUTTONDOWN | WM_LBUTTONUP => {
            arm_caret_timer(context, hwnd);
            Some(queue_pointer_button(
                context,
                window,
                PointerButton::Primary,
                message == WM_LBUTTONDOWN,
                lparam,
            ))
        }
        WM_RBUTTONDOWN | WM_RBUTTONUP => {
            arm_caret_timer(context, hwnd);
            Some(queue_pointer_button(
                context,
                window,
                PointerButton::Secondary,
                message == WM_RBUTTONDOWN,
                lparam,
            ))
        }
        WM_MBUTTONDOWN | WM_MBUTTONUP => {
            arm_caret_timer(context, hwnd);
            Some(queue_pointer_button(
                context,
                window,
                PointerButton::Middle,
                message == WM_MBUTTONDOWN,
                lparam,
            ))
        }
        WM_MOUSELEAVE => Some(queue_pointer_left(context, window)),
        WM_CAPTURECHANGED => Some(queue_capture_lost(context, window)),
        WM_SETFOCUS | WM_KILLFOCUS => Some(queue_focus(context, window, message == WM_SETFOCUS)),
        WM_ACTIVATE => Some(queue_activate(context, window, wparam, lparam)),
        WM_ACTIVATEAPP => Some(queue_activate_app(context, window, wparam)),
        WM_CANCELMODE => Some(queue_cancel_mode(context)),
        WM_NCLBUTTONDOWN | WM_NCRBUTTONDOWN | WM_NCMBUTTONDOWN
            if is_nonclient_outside_press(message) =>
        {
            context.queue_event(PlatformEvent::OutsidePress);
            None
        }
        WM_NCACTIVATE if wparam == 0 && context.has_owned_popups() => Some(1),
        WM_KEYDOWN | WM_KEYUP => {
            arm_caret_timer(context, hwnd);
            Some(queue_key(context, window, message, wparam))
        }
        WM_CHAR => {
            arm_caret_timer(context, hwnd);
            Some(queue_char(context, window, wparam))
        }
        WM_IME_STARTCOMPOSITION | WM_IME_ENDCOMPOSITION => {
            context.queue_event(PlatformEvent::ImeComposition {
                window,
                composition: String::new(),
            });
            Some(0)
        }
        _ => None,
    }
}

/// Starts the repeating four-millisecond timer used only by the native modal resize loop.
fn enter_size_move(context: &WndProcContext, hwnd: HWND) -> LRESULT {
    if let Ok(mut pump) = context.modal_pump.try_lock() {
        pump.enter_size_move();
    }
    // SAFETY: hwnd is the live UI-thread window and this dedicated timer intentionally repeats until WM_EXITSIZEMOVE.
    let _ = unsafe { SetTimer(hwnd, TIMER_MODAL_PUMP, MODAL_PUMP_PERIOD_MS, None) };
    0
}

/// Stops the repeating modal timer and publishes only the final coalesced extent.
fn exit_size_move(context: &WndProcContext, hwnd: HWND, window: WindowId) -> LRESULT {
    // SAFETY: this callback owns the modal timer ID and immediately cancels it on exit.
    let _ = unsafe { KillTimer(hwnd, TIMER_MODAL_PUMP) };
    let extent = context
        .modal_pump
        .try_lock()
        .ok()
        .and_then(|mut pump| pump.exit_size_move());
    if let Some((width, height)) = extent {
        queue_extent(context, hwnd, window, width, height);
    }
    0
}

/// Coalesces modal `WM_SIZE` targets and leaves all application work outside this callback.
fn queue_size(
    context: &WndProcContext,
    hwnd: HWND,
    window: WindowId,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if wparam as u32 == SIZE_MINIMIZED {
        if let Ok(mut pump) = context.modal_pump.try_lock()
            && pump.is_active()
        {
            pump.observe_size(0, 0);
            return 0;
        }
        context.queue_event(PlatformEvent::Minimized { window });
        return 0;
    }
    let packed = lparam as u32;
    let width = packed & 0xffff;
    let height = (packed >> 16) & 0xffff;
    if let Ok(mut pump) = context.modal_pump.try_lock()
        && pump.is_active()
    {
        pump.observe_size(width, height);
        return 0;
    }
    queue_extent(context, hwnd, window, width, height);
    0
}

/// Converts a coalesced device-pixel extent into one normalized logical resize event.
fn queue_extent(context: &WndProcContext, hwnd: HWND, window: WindowId, width: u32, height: u32) {
    if width == 0 || height == 0 {
        context.queue_event(PlatformEvent::Minimized { window });
        return;
    }
    let scale_factor = scale_factor_for_window(hwnd);
    let scale = scale_factor.value() as f32;
    context.queue_event(PlatformEvent::Resized {
        window,
        size: kpui_types::Size::new(
            kpui_types::Px(width as f32 / scale),
            kpui_types::Px(height as f32 / scale),
        ),
        scale_factor,
    });
}

/// Routes the modal repeating timer and kills one-shot timers before processing their policy.
fn route_timer(context: &WndProcContext, hwnd: HWND, timer_id: usize) -> Option<LRESULT> {
    if timer_id == TIMER_MODAL_PUMP {
        let tick = context.modal_pump.try_lock().ok()?.timer_tick()?;
        apply_modal_tick(context, hwnd, tick);
        return Some(0);
    }
    if !timers::is_one_shot_timer(timer_id) {
        return None;
    }
    let _ = timers::kill_delivered(hwnd, timer_id);
    if timer_id == timers::TIMER_CARET_BLINK {
        if let Some(delay) = context.caret_timer_fired() {
            let _ = timers::set_one_shot(hwnd, timers::TIMER_CARET_BLINK, delay, 40);
        }
    } else if timer_id == timers::TIMER_DEVICE_RECOVER {
        context.queue_event(PlatformEvent::WakeRequested);
    }
    Some(0)
}

/// Arms or restarts the next coalescable caret blink one-shot after activity.
fn arm_caret_timer(context: &WndProcContext, hwnd: HWND) {
    if let Some(delay) = context.record_caret_activity() {
        let _ = timers::set_one_shot(hwnd, timers::TIMER_CARET_BLINK, delay, 40);
    }
}

/// Requests only a presentation refresh and carries wake fallback work to the outer event loop.
fn apply_modal_tick(context: &WndProcContext, hwnd: HWND, tick: ModalTick) {
    if tick.extent.is_some() {
        // SAFETY: a null rectangle invalidates the live window client area for presentation after this callback.
        let _ = unsafe { InvalidateRect(hwnd, ptr::null(), 0) };
    }
    if tick.wake_pending {
        context.queue_event(PlatformEvent::WakeRequested);
    }
}

/// Queues a DPI snapshot without dereferencing the suggested-frame pointer.
fn queue_dpi(context: &WndProcContext, window: WindowId, wparam: WPARAM) -> LRESULT {
    let dpi = (wparam & 0xffff) as f64;
    if let Ok(scale_factor) = ScaleFactor::new(dpi / 96.0) {
        context.queue_event(PlatformEvent::ScaleFactorChanged {
            window,
            scale_factor,
        });
    }
    0
}

/// Queues the latest move snapshot after decoding signed client coordinates.
fn queue_move(context: &WndProcContext, window: WindowId, lparam: LPARAM) -> LRESULT {
    context.queue_event(PlatformEvent::Moved {
        window,
        position: input::point_from_lparam(lparam),
    });
    0
}

/// Routes foreground deactivation while ignoring activation transitions onto an owned popup.
fn queue_activate(
    context: &WndProcContext,
    window: WindowId,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    let state = (wparam & 0xffff) as u32;
    if activation_is_outside_press(state, context.is_owned_popup(lparam)) {
        context.queue_event(PlatformEvent::OutsidePress);
    }
    queue_focus(context, window, state != WA_INACTIVE)
}

/// Synthesizes an outside press when the application loses foreground activation.
fn queue_activate_app(context: &WndProcContext, _window: WindowId, active: WPARAM) -> LRESULT {
    if active == 0 {
        context.queue_event(PlatformEvent::OutsidePress);
    }
    0
}

/// Synthesizes an outside press for native mode cancellation without a global hook.
fn queue_cancel_mode(context: &WndProcContext) -> LRESULT {
    context.queue_event(PlatformEvent::OutsidePress);
    0
}

/// Queues normalized pointer movement through bounded input helpers.
fn queue_pointer(context: &WndProcContext, window: WindowId, lparam: LPARAM) -> LRESULT {
    input::queue_pointer(context, window, lparam);
    0
}

/// Queues normalized pointer-button state through bounded input helpers.
fn queue_pointer_button(
    context: &WndProcContext,
    window: WindowId,
    button: PointerButton,
    pressed: bool,
    lparam: LPARAM,
) -> LRESULT {
    input::queue_pointer_button(context, window, button, pressed, lparam);
    0
}

/// Queues pointer departure through bounded input helpers.
fn queue_pointer_left(context: &WndProcContext, window: WindowId) -> LRESULT {
    input::queue_pointer_left(context, window);
    0
}

/// Queues capture loss through bounded input helpers.
fn queue_capture_lost(context: &WndProcContext, window: WindowId) -> LRESULT {
    input::queue_capture_lost(context, window);
    0
}

/// Queues focus state through bounded input helpers.
fn queue_focus(context: &WndProcContext, window: WindowId, focused: bool) -> LRESULT {
    input::queue_focus(context, window, focused);
    0
}

/// Queues a key edge without running action bindings in the native callback.
fn queue_key(context: &WndProcContext, window: WindowId, message: u32, wparam: WPARAM) -> LRESULT {
    input::queue_key(context, window, wparam, message == WM_KEYDOWN);
    0
}

/// Queues one UTF-16 character or a validated surrogate-pair scalar.
fn queue_char(context: &WndProcContext, window: WindowId, wparam: WPARAM) -> LRESULT {
    input::queue_char(context, window, wparam);
    0
}

/// Returns the current HWND DPI with a safe standard-scale fallback.
fn scale_factor_for_window(hwnd: HWND) -> ScaleFactor {
    // SAFETY: hwnd is the live callback target supplied by Windows.
    let dpi = unsafe { GetDpiForWindow(hwnd) };
    ScaleFactor::new(f64::from(dpi) / 96.0).unwrap_or(ScaleFactor::STANDARD_1X)
}

/// Decodes the signed screen-physical point packed in an `lParam` pair.
fn physical_point_from_lparam(lparam: LPARAM) -> Point<DevicePx> {
    let packed = lparam as u32;
    Point::new(
        DevicePx((packed as u16 as i16) as i32),
        DevicePx(((packed >> 16) as u16 as i16) as i32),
    )
}

/// Reads only the integer `WindowId` encoded in the HWND user-data slot.
fn window_id(hwnd: HWND) -> Option<WindowId> {
    // SAFETY: this reads the callback HWND's integer user-data while it is alive.
    let raw = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) } as u64;
    let id = WindowId::from_raw(raw);
    id.is_defined().then_some(id)
}

#[path = "input.rs"]
mod input;

#[cfg(test)]
mod tests {
    use super::*;

    /// Confirms synchronous snapshot messages bypass deferred input routing.
    #[test]
    fn synchronous_queries_are_classified_before_async_input() {
        for message in [0x0024, 0x003d, 0x0083, 0x0084, 0x0288] {
            assert!(is_synchronous_snapshot_query(message));
        }
        assert!(!is_synchronous_snapshot_query(0x0200));
    }
}
