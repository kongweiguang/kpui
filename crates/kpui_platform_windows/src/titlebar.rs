// @author kongweiguang

//! Frameless Win32 chrome, committed hit-test snapshots, and GPU surface style selection.

use kpui_types::{DevicePx, Point, Rect};

const WS_EX_NOREDIRECTIONBITMAP_VALUE: u32 = 0x0020_0000;
const RESIZE_BORDER_PX: i64 = 5;
const HTCLIENT_VALUE: i32 = 1;
const HTCAPTION_VALUE: i32 = 2;
const HTMAXBUTTON_VALUE: i32 = 9;
const HTLEFT_VALUE: i32 = 10;
const HTRIGHT_VALUE: i32 = 11;
const HTTOP_VALUE: i32 = 12;
const HTTOPLEFT_VALUE: i32 = 13;
const HTTOPRIGHT_VALUE: i32 = 14;
const HTBOTTOM_VALUE: i32 = 15;
const HTBOTTOMLEFT_VALUE: i32 = 16;
const HTBOTTOMRIGHT_VALUE: i32 = 17;

/// Selects the native backing path when composing top-level extended styles.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SurfacePath {
    GpuComposition,
    CpuDib,
}

/// Adds the no-redirection flag only when a GPU composition surface owns presentation.
#[must_use]
pub const fn extended_style_for_path(base: u32, path: SurfacePath) -> u32 {
    match path {
        SurfacePath::GpuComposition => base | WS_EX_NOREDIRECTIONBITMAP_VALUE,
        SurfacePath::CpuDib => base & !WS_EX_NOREDIRECTIONBITMAP_VALUE,
    }
}

/// Identifies committed window constraints for non-client hit testing.
#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HitTestWindowState {
    Fixed,
    Resizable,
    Maximized,
}

/// Last committed geometry required for synchronous non-client hit testing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CommittedHitTestSnapshot {
    window_rect: Rect<DevicePx>,
    titlebar_rect: Rect<DevicePx>,
    maximize_button_rect: Rect<DevicePx>,
    window_state: HitTestWindowState,
}

impl CommittedHitTestSnapshot {
    /// Builds an immutable screen-physical snapshot for `WM_NCHITTEST`.
    #[must_use]
    pub const fn new(
        window_rect: Rect<DevicePx>,
        titlebar_rect: Rect<DevicePx>,
        maximize_button_rect: Rect<DevicePx>,
        window_state: HitTestWindowState,
    ) -> Self {
        Self {
            window_rect,
            titlebar_rect,
            maximize_button_rect,
            window_state,
        }
    }

    /// Returns the Win32 hit-test code without querying mutable layout state.
    #[must_use]
    pub fn hit_test(self, point: Point<DevicePx>) -> i32 {
        if contains(self.maximize_button_rect, point) {
            return HTMAXBUTTON_VALUE;
        }
        if self.window_state == HitTestWindowState::Resizable
            && let Some(code) = resize_hit_test(self.window_rect, point)
        {
            return code;
        }
        if contains(self.titlebar_rect, point) {
            HTCAPTION_VALUE
        } else {
            HTCLIENT_VALUE
        }
    }
}

/// Computes maximized non-client insets from queried pixel results, not metric identifiers.
#[must_use]
pub(crate) const fn maximized_frame_insets(
    frame_x_px: i32,
    frame_y_px: i32,
    padded_border_px: i32,
) -> (i32, i32) {
    (
        frame_x_px.saturating_add(padded_border_px),
        frame_y_px.saturating_add(padded_border_px),
    )
}

/// Tests half-open physical rectangle containment using widened edge arithmetic.
fn contains(rect: Rect<DevicePx>, point: Point<DevicePx>) -> bool {
    let x = i64::from(point.x.0);
    let y = i64::from(point.y.0);
    let left = i64::from(rect.origin.x.0);
    let top = i64::from(rect.origin.y.0);
    let right = left + i64::from(rect.size.width.0);
    let bottom = top + i64::from(rect.size.height.0);
    x >= left && x < right && y >= top && y < bottom
}

/// Classifies five-pixel resize borders and corners for a restored window.
fn resize_hit_test(rect: Rect<DevicePx>, point: Point<DevicePx>) -> Option<i32> {
    let left = i64::from(rect.origin.x.0);
    let top = i64::from(rect.origin.y.0);
    let right = left + i64::from(rect.size.width.0);
    let bottom = top + i64::from(rect.size.height.0);
    let x = i64::from(point.x.0);
    let y = i64::from(point.y.0);
    let near_left = x >= left && x < left + RESIZE_BORDER_PX;
    let near_right = x < right && x >= right - RESIZE_BORDER_PX;
    let near_top = y >= top && y < top + RESIZE_BORDER_PX;
    let near_bottom = y < bottom && y >= bottom - RESIZE_BORDER_PX;
    match (near_left, near_right, near_top, near_bottom) {
        (true, _, true, _) => Some(HTTOPLEFT_VALUE),
        (_, true, true, _) => Some(HTTOPRIGHT_VALUE),
        (true, _, _, true) => Some(HTBOTTOMLEFT_VALUE),
        (_, true, _, true) => Some(HTBOTTOMRIGHT_VALUE),
        (true, _, _, _) => Some(HTLEFT_VALUE),
        (_, true, _, _) => Some(HTRIGHT_VALUE),
        (_, _, true, _) => Some(HTTOP_VALUE),
        (_, _, _, true) => Some(HTBOTTOM_VALUE),
        _ => None,
    }
}

#[cfg(windows)]
#[allow(
    unsafe_code,
    reason = "This module owns the narrow DWM and NCCALCSIZE Win32 boundary"
)]
mod win32 {
    use super::{SurfacePath, extended_style_for_path, maximized_frame_insets};
    use std::mem::size_of;
    use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT};
    use windows_sys::Win32::Graphics::Dwm::{
        DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_ROUND, DwmExtendFrameIntoClientArea,
        DwmSetWindowAttribute,
    };
    use windows_sys::Win32::UI::Controls::MARGINS;
    use windows_sys::Win32::UI::HiDpi::{GetDpiForWindow, GetSystemMetricsForDpi};
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        IsZoomed, NCCALCSIZE_PARAMS, SM_CXPADDEDBORDER, SM_CXSIZEFRAME, SM_CYSIZEFRAME,
    };

    /// Applies rounded DWM corners and preserves a one-pixel glass strip above client content.
    pub(crate) fn apply_window_chrome(hwnd: HWND) -> Result<(), &'static str> {
        let corner = DWMWCP_ROUND;
        // SAFETY: `corner` is a live four-byte enum value for the duration of the DWM call.
        let corner_status = unsafe {
            DwmSetWindowAttribute(
                hwnd,
                DWMWA_WINDOW_CORNER_PREFERENCE as u32,
                (&raw const corner).cast(),
                size_of::<i32>() as u32,
            )
        };
        if corner_status < 0 {
            return Err("DwmSetWindowAttribute failed");
        }
        let margins = MARGINS {
            cxLeftWidth: 0,
            cxRightWidth: 0,
            cyTopHeight: 1,
            cyBottomHeight: 0,
        };
        // SAFETY: `margins` matches the SDK MARGINS layout and remains live for the synchronous call.
        let frame_status = unsafe { DwmExtendFrameIntoClientArea(hwnd, &margins) };
        if frame_status < 0 {
            Err("DwmExtendFrameIntoClientArea failed")
        } else {
            Ok(())
        }
    }

    /// Returns a renderer-specific extended style for native window creation.
    pub(crate) const fn window_extended_style(path: SurfacePath) -> u32 {
        extended_style_for_path(0, path)
    }

    /// Adjusts only the maximized client rectangle using the two independently queried metrics.
    /// # Safety
    /// `hwnd` must be the live HWND for a `WM_NCCALCSIZE` callback and nonzero `lparam` must point to its writable `NCCALCSIZE_PARAMS`.
    pub(crate) unsafe fn handle_nccalcsize(
        hwnd: HWND,
        wparam: usize,
        lparam: LPARAM,
    ) -> Option<LRESULT> {
        if wparam == 0 || lparam == 0 {
            return None;
        }
        // SAFETY: the caller invokes this only for WM_NCCALCSIZE with TRUE and a live NCCALCSIZE_PARAMS pointer.
        if unsafe { IsZoomed(hwnd) } == 0 {
            return None;
        }
        // SAFETY: WM_NCCALCSIZE with TRUE supplies a writable NCCALCSIZE_PARAMS for this callback.
        let params = unsafe { &mut *(lparam as *mut NCCALCSIZE_PARAMS) };
        // SAFETY: hwnd is the live message target and DPI metrics are queried as separate indices.
        let dpi = unsafe { GetDpiForWindow(hwnd) };
        // SAFETY: both calls query metric values for the current live window DPI.
        let padded = unsafe { GetSystemMetricsForDpi(SM_CXPADDEDBORDER, dpi) };
        // SAFETY: both calls query metric values for the current live window DPI.
        let frame_x = unsafe { GetSystemMetricsForDpi(SM_CXSIZEFRAME, dpi) };
        // SAFETY: both calls query metric values for the current live window DPI.
        let frame_y = unsafe { GetSystemMetricsForDpi(SM_CYSIZEFRAME, dpi) };
        let (inset_x, inset_y) = maximized_frame_insets(frame_x, frame_y, padded);
        let rect = &mut params.rgrc[0];
        rect.left = rect.left.saturating_add(inset_x);
        rect.right = rect.right.saturating_sub(inset_x);
        rect.top = rect.top.saturating_add(inset_y);
        rect.bottom = rect.bottom.saturating_sub(inset_y);
        Some(0)
    }
}

#[cfg(windows)]
pub(crate) use win32::{apply_window_chrome, handle_nccalcsize, window_extended_style};

#[cfg(test)]
mod tests {
    use super::*;
    use kpui_types::Size;

    /// Confirms maximized borders add metric results after querying each metric separately.
    #[test]
    fn maximized_insets_add_pixel_results_without_combining_metric_indices() {
        assert_eq!(maximized_frame_insets(8, 10, 3), (11, 13));
        assert_eq!(maximized_frame_insets(i32::MAX, 1, 2), (i32::MAX, 3));
    }

    /// Confirms Snap Layouts, caption, five-pixel resize edges, and client regions use the committed snapshot.
    #[test]
    fn hit_test_snapshot_routes_snap_caption_borders_and_client() {
        let snapshot = CommittedHitTestSnapshot::new(
            Rect {
                origin: Point::new(DevicePx(-100), DevicePx(40)),
                size: Size::new(DevicePx(800), DevicePx(600)),
            },
            Rect {
                origin: Point::new(DevicePx(-100), DevicePx(40)),
                size: Size::new(DevicePx(800), DevicePx(40)),
            },
            Rect {
                origin: Point::new(DevicePx(620), DevicePx(45)),
                size: Size::new(DevicePx(50), DevicePx(30)),
            },
            HitTestWindowState::Resizable,
        );
        assert_eq!(
            snapshot.hit_test(Point::new(DevicePx(630), DevicePx(50))),
            9
        );
        assert_eq!(snapshot.hit_test(Point::new(DevicePx(0), DevicePx(60))), 2);
        assert_eq!(
            snapshot.hit_test(Point::new(DevicePx(-98), DevicePx(300))),
            10
        );
        assert_eq!(snapshot.hit_test(Point::new(DevicePx(0), DevicePx(200))), 1);
    }

    /// Confirms CPU DIB creation never inherits the GPU-only no-redirection style flag.
    #[test]
    fn no_redirection_style_is_gpu_only() {
        assert_eq!(extended_style_for_path(0x100, SurfacePath::CpuDib), 0x100);
        assert_eq!(
            extended_style_for_path(0x100, SurfacePath::GpuComposition),
            0x0020_0100
        );
    }
}
