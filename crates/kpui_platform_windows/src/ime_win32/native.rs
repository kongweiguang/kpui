// @author kongweiguang

//! Minimal IMM32 calls; ownership and session checks stay in the safe parent module.

use super::ProjectedImeRects;
use kpui_types::{DevicePx, Point};
use windows_sys::Win32::Foundation::{HWND, POINT, RECT};
use windows_sys::Win32::UI::Input::Ime::HIMC;
use windows_sys::Win32::UI::Input::Ime::{
    CANDIDATEFORM, CFS_CANDIDATEPOS, CFS_EXCLUDE, COMPOSITIONFORM, CPS_CANCEL, ImmGetContext,
    ImmNotifyIME, ImmReleaseContext, ImmSetCandidateWindow, ImmSetCompositionWindow,
    NI_COMPOSITIONSTR,
};

/// Holds one IMM context until all calls in the current UI-thread operation finish.
#[derive(Debug)]
struct ImeContext {
    hwnd: HWND,
    handle: HIMC,
}

impl ImeContext {
    /// Acquires an IMM context only for a non-null, live HWND supplied by its owning UI thread.
    fn acquire(hwnd: HWND) -> Option<Self> {
        if hwnd.is_null() {
            return None;
        }
        // SAFETY: the caller supplies the live HWND currently owned by the UI-thread window slot.
        let handle = unsafe { ImmGetContext(hwnd) };
        (!handle.is_null()).then_some(Self { hwnd, handle })
    }

    /// Requests the native IME to cancel the active composition synchronously.
    fn cancel_composition(&self) -> bool {
        // SAFETY: `handle` was acquired for `hwnd` and remains held until this context is dropped.
        unsafe { ImmNotifyIME(self.handle, NI_COMPOSITIONSTR, CPS_CANCEL, 0) != 0 }
    }

    /// Positions the candidate and composition windows using client-relative physical rectangles.
    fn set_target(&self, target: ProjectedImeRects, client_origin: Point<DevicePx>) -> bool {
        let caret = client_relative(target.caret_rect(), client_origin);
        let composition = client_relative(target.composition_rect(), client_origin);
        let candidate = CANDIDATEFORM {
            dwIndex: 0,
            dwStyle: CFS_CANDIDATEPOS,
            ptCurrentPos: POINT {
                x: caret.origin.x.0,
                y: caret.origin.y.0,
            },
            rcArea: RECT::default(),
        };
        let composition_form = COMPOSITIONFORM {
            dwStyle: CFS_EXCLUDE,
            ptCurrentPos: POINT {
                x: caret.origin.x.0,
                y: caret.origin.y.0,
            },
            rcArea: RECT {
                left: composition.origin.x.0,
                top: composition.origin.y.0,
                right: composition
                    .origin
                    .x
                    .0
                    .saturating_add(composition.size.width.0),
                bottom: composition
                    .origin
                    .y
                    .0
                    .saturating_add(composition.size.height.0),
            },
        };
        // SAFETY: both structures are initialized ABI values and remain alive for each synchronous IMM32 call.
        let candidate_ok = unsafe { ImmSetCandidateWindow(self.handle, &candidate) != 0 };
        // SAFETY: `composition_form` is initialized and IMM32 reads it synchronously while the context is held.
        let composition_ok =
            unsafe { ImmSetCompositionWindow(self.handle, &composition_form) != 0 };
        candidate_ok && composition_ok
    }
}

impl Drop for ImeContext {
    /// Releases the acquired context before returning to the UI message loop.
    fn drop(&mut self) {
        // SAFETY: this exact HWND/HIMC pair was returned by `ImmGetContext` and has not been released.
        let _ = unsafe { ImmReleaseContext(self.hwnd, self.handle) };
    }
}

/// Acquires, cancels, and releases one native context on the owning UI thread.
pub(super) fn cancel_composition(hwnd: HWND) -> bool {
    ImeContext::acquire(hwnd).is_some_and(|context| context.cancel_composition())
}

/// Acquires one native context and applies both candidate and exclusion rectangles.
pub(super) fn set_target(
    hwnd: HWND,
    target: ProjectedImeRects,
    client_origin: Point<DevicePx>,
) -> bool {
    ImeContext::acquire(hwnd).is_some_and(|context| context.set_target(target, client_origin))
}

/// Converts virtual-desktop physical pixels back to the HWND client coordinate space.
fn client_relative(
    rect: kpui_types::Rect<DevicePx>,
    origin: Point<DevicePx>,
) -> kpui_types::Rect<DevicePx> {
    kpui_types::Rect {
        origin: Point::new(
            DevicePx(rect.origin.x.0.saturating_sub(origin.x.0)),
            DevicePx(rect.origin.y.0.saturating_sub(origin.y.0)),
        ),
        size: rect.size,
    }
}
