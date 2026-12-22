// @author kongweiguang

//! Win32 DPI setup, class registration, hidden wake window, and idle wait set.

pub(crate) mod wake;

#[cfg(windows)]
#[allow(
    unsafe_code,
    reason = "This module is the Win32 window and message-pump FFI boundary"
)]
mod win32 {
    use super::wake::WakeEvent;
    use crate::dcomp_surface::FrameWaitSet;
    use crate::titlebar::{self, SurfacePath};
    use crate::wnd_proc::window_proc;
    use kpui_platform::{
        CursorIcon, Deadline, IdleContract, PlatformError, WindowConfig, WindowId,
    };
    use std::ptr;
    use std::time::Instant;
    use windows_sys::Win32::Foundation::{
        ERROR_CLASS_ALREADY_EXISTS, GetLastError, HINSTANCE, HWND,
    };
    use windows_sys::Win32::Graphics::Gdi::InvalidateRect;
    use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows_sys::Win32::UI::HiDpi::{
        DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetProcessDpiAwarenessContext,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        CW_USEDEFAULT, CreateWindowExW, DestroyWindow, DispatchMessageW, HWND_MESSAGE, IDC_ARROW,
        IDC_HAND, IDC_IBEAM, IDC_NO, IDC_SIZENESW, IDC_SIZENS, IDC_SIZENWSE, IDC_SIZEWE, IDC_WAIT,
        LoadCursorW, MSG, MsgWaitForMultipleObjectsEx, PM_REMOVE, PeekMessageW, PostMessageW,
        QS_ALLINPUT, RegisterClassW, SW_MINIMIZE, SW_SHOW, SetCursor, SetWindowTextW, ShowWindow,
        TranslateMessage, WM_APP, WM_QUIT, WNDCLASSW, WS_OVERLAPPEDWINDOW,
    };

    pub(crate) const WAKE_MESSAGE: u32 = WM_APP + 0x37;
    const CLASS_NAME: &[u16] = &[75, 80, 85, 73, 95, 87, 105, 110, 100, 111, 119, 0];
    const WAKE_CLASS_NAME: &[u16] = &[75, 80, 85, 73, 95, 87, 97, 107, 101, 0];
    const MWMO_INPUTAVAILABLE: u32 = 0x0004;
    const INFINITE: u32 = u32::MAX;

    /// Owns the hidden message-only window and automatic-reset kernel event.
    #[derive(Debug)]
    pub(crate) struct NativeBootstrap {
        wake_event: WakeEvent,
        wake_window: isize,
        module: isize,
        started_at: Instant,
    }

    impl NativeBootstrap {
        /// Creates the kernel event and message-only window after requesting `PMv2` awareness.
        pub(crate) fn new() -> Result<Self, PlatformError> {
            // SAFETY: the documented PMv2 pseudo-handle is process-wide and requires no borrowed memory.
            let _ = unsafe {
                SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2)
            };
            // SAFETY: null selects the current executable module for class and window registration.
            let module = unsafe { GetModuleHandleW(ptr::null()) };
            if module.is_null() {
                return Err(PlatformError::BackendFailure("GetModuleHandleW failed"));
            }
            register_class(module, WAKE_CLASS_NAME)?;
            register_class(module, CLASS_NAME)?;
            let wake_event = WakeEvent::new().map_err(PlatformError::BackendFailure)?;
            let empty_title = [0u16];
            let wake_window = create_window_handle(WindowCreateParams {
                class: WindowClass {
                    module,
                    name: WAKE_CLASS_NAME,
                },
                title: &empty_title,
                style: 0,
                extended_style: 0,
                position: (0, 0),
                size: (0, 0),
                parent: HWND_MESSAGE,
                create_data: ptr::null(),
            })?;
            Ok(Self {
                wake_event,
                wake_window: wake_window as isize,
                module: module as isize,
                started_at: Instant::now(),
            })
        }

        /// Returns the process module used to register host-owned window classes.
        pub(crate) const fn module_handle(&self) -> isize {
            self.module
        }

        /// Creates a top-level window with a renderer-specific extended style.
        pub(crate) fn create_window_with_path(
            &self,
            id: WindowId,
            config: &WindowConfig,
            path: SurfacePath,
        ) -> Result<isize, PlatformError> {
            let size = config.initial_size();
            let width = size.width.0.max(1.0).round() as i32;
            let height = size.height.0.max(1.0).round() as i32;
            let title = wide_string(config.title());
            let create_data = id.raw() as usize as *const core::ffi::c_void;
            let hwnd = create_window_handle(WindowCreateParams {
                class: WindowClass {
                    module: self.module as HINSTANCE,
                    name: CLASS_NAME,
                },
                title: &title,
                style: WS_OVERLAPPEDWINDOW,
                extended_style: titlebar::window_extended_style(path),
                position: (CW_USEDEFAULT, CW_USEDEFAULT),
                size: (width, height),
                parent: ptr::null_mut(),
                create_data,
            })?;
            let _ = titlebar::apply_window_chrome(hwnd);
            // SAFETY: hwnd is live and belongs to this UI thread after CreateWindowExW returned.
            let _ = unsafe {
                ShowWindow(
                    hwnd,
                    if config.is_minimized() {
                        SW_MINIMIZE
                    } else {
                        SW_SHOW
                    },
                )
            };
            Ok(hwnd as isize)
        }

        /// Sets a native title using a temporary nul-terminated UTF-16 buffer.
        pub(crate) fn set_title(&self, hwnd: isize, title: &str) -> Result<(), PlatformError> {
            let title = wide_string(title);
            // SAFETY: hwnd is validated by the host and title storage remains live during the call.
            let succeeded = unsafe { SetWindowTextW(hwnd as HWND, title.as_ptr()) };
            if succeeded == 0 {
                Err(PlatformError::BackendFailure("SetWindowTextW failed"))
            } else {
                Ok(())
            }
        }

        /// Applies a system cursor on the window's owning UI thread.
        pub(crate) fn set_cursor(&self, cursor: CursorIcon) -> Result<(), PlatformError> {
            let resource = match cursor {
                CursorIcon::Default => Some(IDC_ARROW),
                CursorIcon::Pointer | CursorIcon::Grab | CursorIcon::Grabbing => Some(IDC_HAND),
                CursorIcon::Text => Some(IDC_IBEAM),
                CursorIcon::EwResize => Some(IDC_SIZEWE),
                CursorIcon::NsResize => Some(IDC_SIZENS),
                CursorIcon::NeswResize => Some(IDC_SIZENESW),
                CursorIcon::NwseResize => Some(IDC_SIZENWSE),
                CursorIcon::NotAllowed => Some(IDC_NO),
                CursorIcon::Wait => Some(IDC_WAIT),
                CursorIcon::Hidden => None,
                _ => Some(IDC_ARROW),
            };
            let handle = if let Some(resource) = resource {
                // SAFETY: system cursor resources are static integer resources and null selects the system resource table.
                let handle = unsafe { LoadCursorW(ptr::null_mut(), resource) };
                if handle.is_null() {
                    return Err(PlatformError::BackendFailure("LoadCursorW failed"));
                }
                handle
            } else {
                ptr::null_mut()
            };
            // SAFETY: the cursor handle is a loaded system cursor or null to hide it.
            let _previous = unsafe { SetCursor(handle) };
            Ok(())
        }

        /// Requests a client-area redraw without dispatching application code.
        pub(crate) fn request_redraw(&self, hwnd: isize) -> Result<(), PlatformError> {
            // SAFETY: hwnd is validated by the host; a null rectangle invalidates the whole client area.
            let succeeded = unsafe { InvalidateRect(hwnd as HWND, ptr::null(), 0) };
            if succeeded == 0 {
                Err(PlatformError::BackendFailure("InvalidateRect failed"))
            } else {
                Ok(())
            }
        }

        /// Sets the auto-reset event in the idle wait set.
        pub(crate) fn set_wake_event(&self) -> Result<(), PlatformError> {
            self.wake_event.set().map_err(PlatformError::BackendFailure)
        }

        /// Attempts to post a queue message after the kernel event has been signaled.
        pub(crate) fn post_wake_message(&self) -> bool {
            // SAFETY: the message-only wake window remains alive during the host call.
            unsafe { PostMessageW(self.wake_window as HWND, WAKE_MESSAGE, 0, 0) != 0 }
        }

        /// Waits on the wake event and optional frame handle, then on the UI thread input queue.
        pub(crate) fn wait(
            &self,
            deadline: Option<Deadline>,
            frame_latency_handle: Option<isize>,
        ) -> Result<WaitResult, PlatformError> {
            let now = self
                .started_at
                .elapsed()
                .as_millis()
                .min(u128::from(u64::MAX)) as u64;
            let contract = IdleContract::new()
                .with_deadline(deadline)
                .with_frame_pending(frame_latency_handle.is_some());
            let wake = self.wake_event.raw_handle();
            let frame_wait = FrameWaitSet::new(wake as isize, frame_latency_handle);
            let mut handles = [wake; 2];
            for (index, handle) in frame_wait.handles().iter().copied().enumerate() {
                handles[index] = handle as HWND;
            }
            let timeout = if frame_wait.frame_pending() {
                contract
                    .timeout_millis(now)
                    .unwrap_or(100)
                    .min(frame_wait.timeout_ms().unwrap_or(100))
            } else {
                contract.timeout_millis(now).unwrap_or(INFINITE)
            };
            // SAFETY: idle waits expose only wake_event; pending-frame waits add the live frame latency handle.
            let result = unsafe {
                MsgWaitForMultipleObjectsEx(
                    frame_wait.handles().len() as u32,
                    handles.as_ptr(),
                    timeout,
                    QS_ALLINPUT,
                    MWMO_INPUTAVAILABLE,
                )
            };
            match result {
                0 => Ok(WaitResult::Wake),
                1 if frame_wait.frame_pending() => Ok(WaitResult::FrameLatency),
                value if value == frame_wait.handles().len() as u32 => Ok(WaitResult::Messages),
                value if value == INFINITE => {
                    Err(PlatformError::BackendFailure("message wait failed"))
                }
                _ => Ok(WaitResult::Timeout),
            }
        }

        /// Pumps queued messages without an arena borrow held across `DispatchMessageW`.
        pub(crate) fn pump_messages(&self) -> Result<bool, PlatformError> {
            let mut message = MSG::default();
            loop {
                // SAFETY: message is writable stack storage and null HWND selects this UI thread queue.
                let available =
                    unsafe { PeekMessageW(&mut message, ptr::null_mut(), 0, 0, PM_REMOVE) };
                if available == 0 {
                    return Ok(false);
                }
                if message.message == WM_QUIT {
                    return Ok(true);
                }
                // SAFETY: the removed message is valid for synchronous translation and dispatch.
                let _ = unsafe { TranslateMessage(&message) };
                // SAFETY: dispatch invokes the zero-user-code platform WndProc on this UI thread.
                let _ = unsafe { DispatchMessageW(&message) };
            }
        }

        /// Destroys a native window on the thread that created it.
        pub(crate) fn destroy_window(&self, hwnd: isize) -> Result<(), PlatformError> {
            // SAFETY: callers pass a live host-owned HWND on its creating UI thread.
            let destroyed = unsafe { DestroyWindow(hwnd as HWND) };
            if destroyed == 0 {
                Err(PlatformError::BackendFailure("DestroyWindow failed"))
            } else {
                Ok(())
            }
        }
    }

    impl Drop for NativeBootstrap {
        fn drop(&mut self) {
            if self.wake_window != 0 {
                // SAFETY: this bootstrap uniquely owns its message-only window and is !Send via its host context.
                let _ = unsafe { DestroyWindow(self.wake_window as HWND) };
            }
        }
    }

    /// Result of one native idle wait before any input messages are dispatched.
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub(crate) enum WaitResult {
        Wake,
        FrameLatency,
        Messages,
        Timeout,
    }

    /// Registers a class, accepting only a success or the expected already-registered result.
    fn register_class(module: HINSTANCE, name: &[u16]) -> Result<(), PlatformError> {
        let class = WNDCLASSW {
            style: 0,
            lpfnWndProc: Some(window_proc),
            cbClsExtra: 0,
            cbWndExtra: 0,
            hInstance: module,
            hIcon: ptr::null_mut(),
            hCursor: ptr::null_mut(),
            hbrBackground: ptr::null_mut(),
            lpszMenuName: ptr::null(),
            lpszClassName: name.as_ptr(),
        };
        // SAFETY: the descriptor and nul-terminated class name live through the synchronous registration call.
        let atom = unsafe { RegisterClassW(&class) };
        if atom != 0 {
            return Ok(());
        }
        // SAFETY: GetLastError reads this thread's error from the immediately preceding class registration.
        let error = unsafe { GetLastError() };
        if error == ERROR_CLASS_ALREADY_EXISTS {
            Ok(())
        } else {
            Err(PlatformError::BackendFailure("RegisterClassW failed"))
        }
    }

    struct WindowClass<'a> {
        module: HINSTANCE,
        name: &'a [u16],
    }

    struct WindowCreateParams<'a> {
        class: WindowClass<'a>,
        title: &'a [u16],
        style: u32,
        extended_style: u32,
        position: (i32, i32),
        size: (i32, i32),
        parent: HWND,
        create_data: *const core::ffi::c_void,
    }

    /// Creates a Win32 window with explicit owner and creation payload.
    fn create_window_handle(params: WindowCreateParams<'_>) -> Result<HWND, PlatformError> {
        // SAFETY: both strings are nul-terminated and all pointers remain valid for the synchronous call.
        let hwnd = unsafe {
            CreateWindowExW(
                params.extended_style,
                params.class.name.as_ptr(),
                params.title.as_ptr(),
                params.style,
                params.position.0,
                params.position.1,
                params.size.0,
                params.size.1,
                params.parent,
                ptr::null_mut(),
                params.class.module,
                params.create_data,
            )
        };
        if hwnd.is_null() {
            Err(PlatformError::BackendFailure("CreateWindowExW failed"))
        } else {
            Ok(hwnd)
        }
    }

    /// Encodes a Rust string as a nul-terminated UTF-16 sequence.
    fn wide_string(text: &str) -> Vec<u16> {
        text.encode_utf16().chain(core::iter::once(0)).collect()
    }
}

#[cfg(windows)]
pub(crate) use win32::{NativeBootstrap, WAKE_MESSAGE, WaitResult};

#[cfg(not(windows))]
#[derive(Debug)]
pub(crate) struct NativeBootstrap;
