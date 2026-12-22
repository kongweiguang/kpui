// @author kongweiguang

//! Native no-activate popup windows and physical multi-monitor placement.

use super::{MA_NOACTIVATE_RESULT, PopupIdAllocator};
use crate::wnd_proc::WndProcContext;
use kpui_platform::{
    MonitorWorkArea, PlatformError, PlatformPopupHost, PopupFrame, PopupId, PopupPlacementMode,
    solve_popup_placement,
};
use kpui_types::{DevicePx, Point, Px, Rect, ScaleFactor, Size, WindowId};
use std::collections::HashMap;
use std::mem::size_of;
use std::ptr;
use std::sync::Arc;
use windows_sys::Win32::Foundation::{
    ERROR_CLASS_ALREADY_EXISTS, GetLastError, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM,
};
use windows_sys::Win32::Graphics::Gdi::{
    GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromPoint,
};
use windows_sys::Win32::UI::HiDpi::GetDpiForWindow;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, RegisterClassW, SW_HIDE, SW_SHOWNOACTIVATE, SWP_NOACTIVATE,
    SWP_NOZORDER, SetWindowPos, ShowWindow, WM_MOUSEACTIVATE, WNDCLASSW, WS_EX_NOACTIVATE,
    WS_EX_NOREDIRECTIONBITMAP, WS_EX_TOOLWINDOW, WS_POPUP,
};

const POPUP_CLASS_NAME: &[u16] = &[75, 80, 85, 73, 95, 80, 111, 112, 117, 112, 0];

#[derive(Clone, Copy, Debug)]
struct NativePopup {
    hwnd: isize,
    frame: PopupFrame,
}

/// Owns non-activating popup HWNDs associated with validated parent `WindowId`s.
#[derive(Debug)]
pub(crate) struct WindowsPopupHost {
    context: Arc<WndProcContext>,
    module: isize,
    ids: PopupIdAllocator,
    popups: HashMap<PopupId, NativePopup>,
    active_parent: Option<WindowId>,
}

impl WindowsPopupHost {
    /// Registers the popup class without retaining raw pointers in `GWLP_USERDATA`.
    pub(crate) fn new(context: Arc<WndProcContext>, module: isize) -> Result<Self, PlatformError> {
        register_popup_class(module)?;
        Ok(Self {
            context,
            module,
            ids: PopupIdAllocator::default(),
            popups: HashMap::new(),
            active_parent: None,
        })
    }

    /// Binds room queries to one generation-checked parent before a popup is shown.
    pub(crate) fn bind_parent(&mut self, parent: WindowId) {
        self.active_parent = Some(parent);
    }

    /// Hides every popup owned by a window before the parent HWND is destroyed.
    pub(crate) fn hide_all_for_parent(&mut self, parent: WindowId) -> Result<(), PlatformError> {
        let ids: Vec<_> = self
            .popups
            .iter()
            .filter_map(|(id, popup)| (popup.frame.parent() == parent).then_some(*id))
            .collect();
        for id in ids {
            self.hide_popup(id)?;
        }
        Ok(())
    }

    /// Resolves the generation-checked parent HWND without holding the arena lock across Win32 calls.
    fn parent_hwnd(&self, parent: WindowId) -> Result<HWND, PlatformError> {
        self.context
            .arena
            .try_lock()
            .ok()
            .and_then(|arena| arena.native_handle(parent).ok().flatten())
            .map(|hwnd| hwnd as HWND)
            .ok_or(PlatformError::UnknownWindow(parent))
    }

    /// Converts a parent-client anchor into screen-physical coordinates at the parent DPI.
    fn screen_anchor(
        &self,
        parent: WindowId,
        anchor: Rect<Px>,
    ) -> Result<Rect<DevicePx>, PlatformError> {
        if !anchor.is_valid_finite() {
            return Err(PlatformError::BackendFailure("popup anchor is invalid"));
        }
        let hwnd = self.parent_hwnd(parent)?;
        // SAFETY: hwnd is a validated live parent window on this UI thread.
        let dpi = unsafe { GetDpiForWindow(hwnd) };
        let scale = ScaleFactor::new(f64::from(dpi) / 96.0)
            .map_err(|_| PlatformError::BackendFailure("parent DPI is invalid"))?;
        let mut local = scale.snap_rect_to_device(anchor).map_err(|_| {
            PlatformError::BackendFailure("popup anchor exceeds screen coordinates")
        })?;
        let mut origin = POINT {
            x: local.origin.x.0,
            y: local.origin.y.0,
        };
        // SAFETY: origin is writable stack storage and hwnd is a live window-client coordinate space.
        if unsafe { windows_sys::Win32::Graphics::Gdi::ClientToScreen(hwnd, &mut origin) } == 0 {
            return Err(PlatformError::BackendFailure("ClientToScreen failed"));
        }
        local.origin = Point::new(DevicePx(origin.x), DevicePx(origin.y));
        Ok(local)
    }

    /// Queries the monitor work area and effective scale at a virtual-desktop point.
    fn monitor_at(&self, point: Point<DevicePx>) -> Option<MonitorWorkArea> {
        let native_point = POINT {
            x: point.x.0,
            y: point.y.0,
        };
        // SAFETY: MONITOR_DEFAULTTONEAREST accepts a by-value point, including negative coordinates.
        let monitor = unsafe { MonitorFromPoint(native_point, MONITOR_DEFAULTTONEAREST) };
        if monitor.is_null() {
            return None;
        }
        let mut info = MONITORINFO {
            cbSize: size_of::<MONITORINFO>() as u32,
            rcMonitor: RECT::default(),
            rcWork: RECT::default(),
            dwFlags: 0,
        };
        // SAFETY: info is a writable SDK-sized MONITORINFO and monitor is the returned live HMONITOR.
        if unsafe { GetMonitorInfoW(monitor, &mut info) } == 0 {
            return None;
        }
        let mut dpi_x = 0_u32;
        let mut dpi_y = 0_u32;
        // SAFETY: both DPI output pointers are writable for this synchronous Shcore query.
        if unsafe { GetDpiForMonitor(monitor as isize, 0, &mut dpi_x, &mut dpi_y) } < 0 {
            return None;
        }
        let scale = ScaleFactor::new(f64::from(dpi_x) / 96.0).ok()?;
        let work = info.rcWork;
        MonitorWorkArea::new(
            Rect {
                origin: Point::new(DevicePx(work.left), DevicePx(work.top)),
                size: Size::new(
                    DevicePx(work.right.saturating_sub(work.left)),
                    DevicePx(work.bottom.saturating_sub(work.top)),
                ),
            },
            scale,
        )
    }

    /// Computes the actual screen-physical popup rectangle for one parent-client frame.
    fn placement(&self, frame: PopupFrame) -> Result<Rect<DevicePx>, PlatformError> {
        let anchor = self.screen_anchor(frame.parent(), frame.anchor_in_window())?;
        let monitor = self
            .monitor_at(anchor.origin)
            .ok_or(PlatformError::BackendFailure(
                "no bounded monitor work area",
            ))?;
        solve_popup_placement(anchor, frame.content_size(), monitor)
            .map(|solution| solution.screen_rect())
            .ok_or(PlatformError::BackendFailure(
                "popup placement geometry is invalid",
            ))
    }

    /// Converts physical monitor work area to parent-client logical coordinates.
    fn logical_work_area(&self, parent: WindowId, anchor: Point<Px>) -> Option<Rect<Px>> {
        let client_anchor = Rect::from_xywh(anchor.x.0, anchor.y.0, 0.0, 0.0);
        let physical_anchor = self.screen_anchor(parent, client_anchor).ok()?;
        let monitor = self.monitor_at(physical_anchor.origin)?;
        let parent_hwnd = self.parent_hwnd(parent).ok()?;
        // SAFETY: parent_hwnd was generation-validated immediately before the DPI query.
        let dpi = unsafe { GetDpiForWindow(parent_hwnd) };
        let parent_scale = ScaleFactor::new(f64::from(dpi) / 96.0).ok()?.value() as f32;
        let mut client_origin = POINT { x: 0, y: 0 };
        // SAFETY: client_origin is writable storage and denotes the parent client origin.
        if unsafe {
            windows_sys::Win32::Graphics::Gdi::ClientToScreen(parent_hwnd, &mut client_origin)
        } == 0
        {
            return None;
        }
        let work = monitor.rect();
        let x = (i64::from(work.origin.x.0) - i64::from(client_origin.x)) as f32 / parent_scale;
        let y = (i64::from(work.origin.y.0) - i64::from(client_origin.y)) as f32 / parent_scale;
        Some(Rect::from_xywh(
            x,
            y,
            work.size.width.0 as f32 / parent_scale,
            work.size.height.0 as f32 / parent_scale,
        ))
    }
}

impl PlatformPopupHost for WindowsPopupHost {
    /// Returns independent non-activating popup surfaces for desktop Windows.
    fn placement_mode(&self) -> PopupPlacementMode {
        PopupPlacementMode::BeyondWindowSurface
    }

    /// Queries the work area around the most recently selected parent-client anchor.
    fn available_screen_room(&self, anchor_in_window: Point<Px>) -> Option<Rect<Px>> {
        self.logical_work_area(self.active_parent?, anchor_in_window)
    }

    /// Creates an owned `WS_POPUP` window and shows it without activating the parent or popup.
    fn show_popup(&mut self, frame: PopupFrame) -> Result<PopupId, PlatformError> {
        let parent = self.parent_hwnd(frame.parent())?;
        let rect = self.placement(frame)?;
        let id = self.ids.allocate()?;
        let title = [0_u16];
        let class = POPUP_CLASS_NAME;
        let ex_style = WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW | WS_EX_NOREDIRECTIONBITMAP;
        // SAFETY: class/title are nul-terminated static storage and parent is a validated live owner HWND.
        let hwnd = unsafe {
            CreateWindowExW(
                ex_style,
                class.as_ptr(),
                title.as_ptr(),
                WS_POPUP,
                rect.origin.x.0,
                rect.origin.y.0,
                rect.size.width.0,
                rect.size.height.0,
                parent,
                ptr::null_mut(),
                self.module as _,
                ptr::null(),
            )
        };
        if hwnd.is_null() {
            return Err(PlatformError::BackendFailure(
                "popup CreateWindowExW failed",
            ));
        }
        self.context.register_popup_handle(hwnd as isize, true);
        self.active_parent = Some(frame.parent());
        self.popups.insert(
            id,
            NativePopup {
                hwnd: hwnd as isize,
                frame,
            },
        );
        // SAFETY: the popup has WS_EX_NOACTIVATE and is shown with the explicit no-activate command.
        let _ = unsafe { ShowWindow(hwnd, SW_SHOWNOACTIVATE) };
        Ok(id)
    }

    /// Updates the popup's position and size without changing activation or Z-order policy.
    fn update_popup(&mut self, id: PopupId, frame: PopupFrame) -> Result<(), PlatformError> {
        let popup = self
            .popups
            .get(&id)
            .copied()
            .ok_or(PlatformError::UnknownPopup(id))?;
        if popup.frame.parent() != frame.parent() {
            return Err(PlatformError::BackendFailure(
                "popup parent cannot change after creation",
            ));
        }
        let rect = self.placement(frame)?;
        // SAFETY: popup HWND is owned by this host and SetWindowPos uses scalar screen-physical bounds.
        let positioned = unsafe {
            SetWindowPos(
                popup.hwnd as HWND,
                ptr::null_mut(),
                rect.origin.x.0,
                rect.origin.y.0,
                rect.size.width.0,
                rect.size.height.0,
                SWP_NOACTIVATE | SWP_NOZORDER,
            )
        };
        if positioned == 0 {
            return Err(PlatformError::BackendFailure("popup SetWindowPos failed"));
        }
        if let Some(entry) = self.popups.get_mut(&id) {
            entry.frame = frame;
        }
        self.active_parent = Some(frame.parent());
        Ok(())
    }

    /// Hides and destroys an owned popup, then removes it from the non-client exclusion set.
    fn hide_popup(&mut self, id: PopupId) -> Result<(), PlatformError> {
        let popup = self
            .popups
            .get(&id)
            .copied()
            .ok_or(PlatformError::UnknownPopup(id))?;
        // SAFETY: both calls run on the owning UI thread for a host-owned live popup HWND.
        let _ = unsafe { ShowWindow(popup.hwnd as HWND, SW_HIDE) };
        // SAFETY: this host owns the popup HWND and destroys it exactly once after hiding.
        if unsafe { windows_sys::Win32::UI::WindowsAndMessaging::DestroyWindow(popup.hwnd as HWND) }
            == 0
        {
            return Err(PlatformError::BackendFailure("popup DestroyWindow failed"));
        }
        self.popups.remove(&id);
        self.context.register_popup_handle(popup.hwnd, false);
        Ok(())
    }
}

/// Registers the non-activating popup class once per process.
fn register_popup_class(module: isize) -> Result<(), PlatformError> {
    let class = WNDCLASSW {
        style: 0,
        lpfnWndProc: Some(popup_window_proc),
        cbClsExtra: 0,
        cbWndExtra: 0,
        hInstance: module as _,
        hIcon: ptr::null_mut(),
        hCursor: ptr::null_mut(),
        hbrBackground: ptr::null_mut(),
        lpszMenuName: ptr::null(),
        lpszClassName: POPUP_CLASS_NAME.as_ptr(),
    };
    // SAFETY: the class descriptor and static nul-terminated name remain valid through registration.
    if unsafe { RegisterClassW(&class) } != 0 {
        return Ok(());
    }
    // SAFETY: retrieves the error from the immediately preceding RegisterClassW call.
    if unsafe { GetLastError() } == ERROR_CLASS_ALREADY_EXISTS {
        Ok(())
    } else {
        Err(PlatformError::BackendFailure("popup RegisterClassW failed"))
    }
}

/// Answers popup activation synchronously so the editor keeps keyboard focus.
///
/// # Safety
/// Windows provides the live popup HWND and message values for this callback.
unsafe extern "system" fn popup_window_proc(
    hwnd: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if message == WM_MOUSEACTIVATE {
        return MA_NOACTIVATE_RESULT;
    }
    // SAFETY: untouched parameters are forwarded to the system default procedure.
    unsafe { DefWindowProcW(hwnd, message, wparam, lparam) }
}

#[link(name = "shcore")]
unsafe extern "system" {
    fn GetDpiForMonitor(monitor: isize, dpi_type: i32, dpi_x: *mut u32, dpi_y: *mut u32) -> i32;
}
