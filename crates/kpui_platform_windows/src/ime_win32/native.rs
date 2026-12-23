// @author kongweiguang

//! Minimal IMM32 calls; ownership and session checks stay in the safe parent module.

use super::ProjectedImeRects;
use kpui_types::{DevicePx, Point};
use std::ptr;
use windows_sys::Win32::Foundation::{HWND, POINT, RECT};
use windows_sys::Win32::Graphics::Gdi::ClientToScreen;
use windows_sys::Win32::UI::Input::Ime::{
    CANDIDATEFORM, CFS_CANDIDATEPOS, CFS_EXCLUDE, COMPOSITIONFORM, CPS_CANCEL, GCS_COMPSTR,
    GCS_CURSORPOS, GCS_RESULTSTR, HIMC, ImmGetCompositionStringW, ImmGetContext, ImmNotifyIME,
    ImmReleaseContext, ImmSetCandidateWindow, ImmSetCompositionWindow, NI_COMPOSITIONSTR,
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

    /// Reads only composition fields selected by the current IMM32 notification flags.
    fn read_composition(
        &self,
        flags: u32,
    ) -> Result<NativeCompositionUpdate, CompositionReadError> {
        let preedit = if flags & GCS_COMPSTR != 0 {
            Some(self.read_string(GCS_COMPSTR)?)
        } else {
            None
        };
        let result = if flags & GCS_RESULTSTR != 0 {
            Some(self.read_string(GCS_RESULTSTR)?)
        } else {
            None
        };
        let cursor_utf16 = if flags & GCS_CURSORPOS != 0 {
            // SAFETY: IMM32 accepts a null output buffer for the scalar cursor-position query.
            let cursor =
                unsafe { ImmGetCompositionStringW(self.handle, GCS_CURSORPOS, ptr::null_mut(), 0) };
            if cursor < 0 {
                return Err(CompositionReadError::Imm32Failure);
            }
            Some(cursor as usize)
        } else {
            None
        };
        Ok(NativeCompositionUpdate {
            preedit,
            result,
            cursor_utf16,
        })
    }

    /// Copies one length-delimited IMM32 UTF-16 string into bounded owned storage.
    fn read_string(&self, index: u32) -> Result<String, CompositionReadError> {
        // SAFETY: IMM32 accepts a null buffer for the required byte-length query.
        let byte_len = unsafe { ImmGetCompositionStringW(self.handle, index, ptr::null_mut(), 0) };
        if byte_len < 0 || byte_len as usize > MAX_COMPOSITION_BYTES || byte_len % 2 != 0 {
            return Err(CompositionReadError::Imm32Failure);
        }
        let unit_count = byte_len as usize / 2;
        let mut units = Vec::new();
        units
            .try_reserve_exact(unit_count)
            .map_err(|_| CompositionReadError::AllocationFailed)?;
        units.resize(unit_count, 0_u16);
        if byte_len != 0 {
            // SAFETY: the reserved UTF-16 vector has exactly byte_len writable bytes.
            let copied = unsafe {
                ImmGetCompositionStringW(
                    self.handle,
                    index,
                    units.as_mut_ptr().cast(),
                    byte_len as u32,
                )
            };
            if copied != byte_len {
                return Err(CompositionReadError::Imm32Failure);
            }
        }
        decode_imm_utf16(&units)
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

/// One bounded composition update copied out of the native IMM32 context.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(super) struct NativeCompositionUpdate {
    pub(super) preedit: Option<String>,
    pub(super) result: Option<String>,
    pub(super) cursor_utf16: Option<usize>,
}

/// Native composition read errors that keep malformed input out of platform events.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum CompositionReadError {
    Imm32Failure,
    AllocationFailed,
    InvalidUtf16,
}

const MAX_COMPOSITION_BYTES: usize = 128 * 1024;

/// Reads composition fields while the HWND's IMM context is held by RAII.
pub(super) fn read_composition(
    hwnd: HWND,
    flags: u32,
) -> Result<NativeCompositionUpdate, CompositionReadError> {
    ImeContext::acquire(hwnd)
        .ok_or(CompositionReadError::Imm32Failure)?
        .read_composition(flags)
}

/// Returns the current client origin in physical virtual-desktop coordinates.
pub(super) fn client_screen_origin(hwnd: HWND) -> Option<Point<DevicePx>> {
    let mut origin = POINT { x: 0, y: 0 };
    // SAFETY: the live window and writable point belong to the current UI-thread callback.
    (unsafe { ClientToScreen(hwnd, &mut origin) } != 0)
        .then_some(Point::new(DevicePx(origin.x), DevicePx(origin.y)))
}

/// Decodes length-delimited IMM32 text without accepting unpaired UTF-16 surrogates.
fn decode_imm_utf16(units: &[u16]) -> Result<String, CompositionReadError> {
    let capacity = units
        .len()
        .checked_mul(3)
        .filter(|bytes| *bytes <= MAX_COMPOSITION_BYTES)
        .ok_or(CompositionReadError::AllocationFailed)?;
    let mut text = String::new();
    text.try_reserve_exact(capacity)
        .map_err(|_| CompositionReadError::AllocationFailed)?;
    for decoded in char::decode_utf16(units.iter().copied()) {
        text.push(decoded.map_err(|_| CompositionReadError::InvalidUtf16)?);
    }
    Ok(text)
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
