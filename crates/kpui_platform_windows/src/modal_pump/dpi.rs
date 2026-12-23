// @author kongweiguang

#![allow(
    unsafe_code,
    reason = "This module owns DPI callback reads and suggested-window-rectangle FFI"
)]

//! DPI and physical client extent normalization for the native modal resize pump.

use crate::lifecycle::{WindowArena, WindowLifecycleState};
use crate::modal_pump::ModalPump;
use crate::wnd_proc::WndProcContext;
use kpui_platform::PlatformEvent;
use kpui_types::{ScaleFactor, WindowId};
use std::ptr;
use std::sync::Mutex;
use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows_sys::Win32::UI::HiDpi::GetDpiForWindow;
use windows_sys::Win32::UI::WindowsAndMessaging::{SWP_NOACTIVATE, SWP_NOZORDER, SetWindowPos};

/// Converts physical dimensions and their DPI into one normalized resize event.
pub(crate) fn queue_extent_with_scale(
    context: &WndProcContext,
    window: WindowId,
    width: u32,
    height: u32,
    scale_factor: ScaleFactor,
) {
    if width == 0 || height == 0 {
        context.queue_event(PlatformEvent::ScaleFactorChanged {
            window,
            scale_factor,
        });
        context.queue_event(PlatformEvent::Minimized { window });
        return;
    }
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

/// Queues window close intent without running application code in the native callback.
pub(crate) fn queue_window_close(
    context: &WndProcContext,
    arena: &Mutex<WindowArena>,
    window: WindowId,
) -> LRESULT {
    if let Ok(mut arena) = arena.try_lock() {
        let _ = arena.transition(window, WindowLifecycleState::Closing);
    }
    context.queue_event(PlatformEvent::CloseRequested { window });
    0
}

/// Applies the suggested native rectangle and retains final DPI with modal resize state.
pub(crate) fn queue_dpi(
    context: &WndProcContext,
    hwnd: HWND,
    window: WindowId,
    wparam: WPARAM,
    lparam: LPARAM,
    modal_pump: &Mutex<ModalPump>,
) -> LRESULT {
    apply_suggested_dpi_rect(hwnd, lparam);
    let dpi = (wparam & 0xffff) as f64;
    if let Ok(scale_factor) = ScaleFactor::new(dpi / 96.0) {
        if let Ok(mut pump) = modal_pump.try_lock()
            && pump.is_active()
        {
            pump.observe_scale_factor(scale_factor);
        } else {
            context.queue_event(PlatformEvent::ScaleFactorChanged {
                window,
                scale_factor,
            });
        }
    }
    0
}

/// Applies the system's suggested frame rectangle without running application code.
fn apply_suggested_dpi_rect(hwnd: HWND, lparam: LPARAM) {
    if lparam == 0 {
        return;
    }
    // SAFETY: WM_DPICHANGED supplies a live read-only RECT pointer in lParam for this callback.
    let rect = unsafe { *(lparam as *const RECT) };
    let width = rect.right.saturating_sub(rect.left);
    let height = rect.bottom.saturating_sub(rect.top);
    if width <= 0 || height <= 0 {
        return;
    }
    // SAFETY: hwnd is the live callback target and the copied rectangle is valid for this synchronous call.
    let _ = unsafe {
        SetWindowPos(
            hwnd,
            ptr::null_mut(),
            rect.left,
            rect.top,
            width,
            height,
            SWP_NOACTIVATE | SWP_NOZORDER,
        )
    };
}

/// Returns the current HWND DPI with a safe standard-scale fallback.
pub(crate) fn scale_factor_for_window(hwnd: HWND) -> ScaleFactor {
    // SAFETY: hwnd is the live callback target supplied by Windows.
    let dpi = unsafe { GetDpiForWindow(hwnd) };
    ScaleFactor::new(f64::from(dpi) / 96.0).unwrap_or(ScaleFactor::STANDARD_1X)
}
