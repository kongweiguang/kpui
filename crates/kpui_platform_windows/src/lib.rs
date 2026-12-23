// @author kongweiguang

//! Native Win32 host facade with generational lifecycle and callback isolation.

#![deny(unsafe_code)]

pub mod dib_surface;
pub mod ime_win32;
pub mod uia_bridge;

#[cfg(not(windows))]
use kpui_platform::MockPlatformHost;
#[cfg(any(windows, test))]
mod bootstrap;
#[cfg(any(windows, test))]
mod dcomp_surface;
#[cfg(any(windows, test))]
mod lifecycle;
#[cfg(any(windows, test))]
mod modal_pump;
#[allow(
    unsafe_code,
    reason = "This module is the narrow non-activating popup FFI boundary"
)]
mod popup_host;
#[cfg(any(windows, test))]
mod reentrancy;
#[cfg(any(windows, test))]
mod timers;
#[cfg(any(windows, test))]
mod titlebar;
#[cfg(any(windows, test))]
mod wnd_proc;

use kpui_platform::{
    Deadline, PlatformCommand, PlatformError, PlatformEvent, PlatformHost, WindowConfig, WindowId,
};

#[cfg(windows)]
use std::marker::PhantomData;
#[cfg(windows)]
use std::sync::{Arc, MutexGuard};

#[cfg(windows)]
pub use dcomp_surface::{DCompContent, DCompSurface};
#[cfg(windows)]
pub use titlebar::{
    CommittedHitTestSnapshot, HitTestWindowState, SurfacePath as WindowSurfacePath,
    extended_style_for_path,
};

/// Windows platform host facade; native calls stay behind the Win32 bootstrap boundary.
#[derive(Debug)]
pub struct Win32PlatformHost {
    #[cfg(windows)]
    context: Arc<wnd_proc::WndProcContext>,
    #[cfg(windows)]
    native: Result<bootstrap::NativeBootstrap, PlatformError>,
    #[cfg(windows)]
    waker: bootstrap::wake::WakeProtocol,
    #[cfg(windows)]
    pub(crate) popup_host: Result<popup_host::WindowsPopupHost, PlatformError>,
    #[cfg(windows)]
    surface_path: titlebar::SurfacePath,
    #[cfg(windows)]
    frame_latency_handle: Option<isize>,
    #[cfg(windows)]
    device_recovery: timers::DeviceRecoveryBackoff,
    #[cfg(windows)]
    _ui_thread_affinity: PhantomData<MutexGuard<'static, ()>>,
    #[cfg(not(windows))]
    headless: MockPlatformHost,
    #[cfg(not(windows))]
    pub(crate) popup_host: popup_host::HeadlessPopupHost,
}

#[cfg(windows)]
const _: fn() = || {
    fn assert_sync<T: Sync>() {}
    assert_sync::<Win32PlatformHost>();
};

impl Win32PlatformHost {
    /// Creates a CPU-DIB host and attempts to initialize its UI-thread native resources.
    #[cfg(windows)]
    #[must_use]
    pub fn new() -> Self {
        Self::new_with_surface_path(titlebar::SurfacePath::CpuDib)
    }

    /// Creates a host with a renderer-specific window style and frame wait policy.
    #[cfg(windows)]
    #[must_use]
    pub fn new_with_surface_path(surface_path: WindowSurfacePath) -> Self {
        let context = wnd_proc::WndProcContext::new();
        let native = bootstrap::NativeBootstrap::new();
        let popup_host = match native.as_ref() {
            Ok(native) => {
                popup_host::WindowsPopupHost::new(context.clone(), native.module_handle())
            }
            Err(error) => Err(*error),
        };
        Self {
            context,
            native,
            waker: bootstrap::wake::WakeProtocol::default(),
            popup_host,
            surface_path,
            frame_latency_handle: None,
            device_recovery: timers::DeviceRecoveryBackoff::default(),
            _ui_thread_affinity: PhantomData,
        }
    }

    /// Creates the deterministic fallback host when compiled on a non-Windows target.
    #[cfg(not(windows))]
    #[must_use]
    pub fn new() -> Self {
        Self {
            headless: MockPlatformHost::new(),
            popup_host: popup_host::HeadlessPopupHost::default(),
        }
    }

    /// Sets the non-owning DXGI frame-latency wait handle used only while a frame is pending.
    #[cfg(windows)]
    pub fn set_frame_latency_handle(&mut self, handle: Option<isize>) {
        self.frame_latency_handle = handle.filter(|value| *value != 0);
    }

    /// Binds work-area queries to a generation-checked window before the first popup is shown.
    #[cfg(windows)]
    pub fn set_popup_parent_window(&mut self, window: WindowId) -> Result<(), PlatformError> {
        self.native_handle(window)?;
        self.popup_host
            .as_mut()
            .map_err(|error| *error)?
            .bind_parent(window);
        Ok(())
    }

    /// Schedules a non-blocking 350/700/1400ms device recovery retry and returns its delay.
    #[cfg(windows)]
    pub fn schedule_device_recovery_retry(
        &mut self,
        window: WindowId,
    ) -> Result<u32, PlatformError> {
        let hwnd = self.native_handle(window)? as windows_sys::Win32::Foundation::HWND;
        let mut next = self.device_recovery;
        let delay = next.schedule_next().ok_or(PlatformError::BackendFailure(
            "device recovery retry budget exhausted",
        ))?;
        if !timers::set_one_shot(hwnd, timers::TIMER_DEVICE_RECOVER, delay, 50) {
            return Err(PlatformError::BackendFailure("SetCoalescableTimer failed"));
        }
        self.device_recovery = next;
        Ok(delay)
    }

    /// Clears the device recovery retry sequence after a successful surface rebuild.
    #[cfg(windows)]
    pub fn reset_device_recovery(&mut self) {
        self.device_recovery.reset();
    }

    /// Marks whether the outer runtime phase is idle for modal presentation-only reflow.
    #[cfg(windows)]
    pub fn set_runtime_idle(&self, idle: bool) {
        self.context.set_outer_phase(if idle {
            modal_pump::OuterPhase::Idle
        } else {
            modal_pump::OuterPhase::Active
        });
    }

    /// Publishes the immutable layout snapshot consumed by synchronous `WM_NCHITTEST`.
    #[cfg(windows)]
    pub fn publish_hit_test_snapshot(
        &self,
        window: WindowId,
        snapshot: CommittedHitTestSnapshot,
    ) -> Result<(), PlatformError> {
        self.context.publish_hit_test_snapshot(window, snapshot)
    }

    /// Strictly validates finite dimensions, the minimized `0x0` state, and the texture limit.
    #[must_use]
    pub fn validate_config(&self, config: &WindowConfig) -> bool {
        config.validate().is_ok()
    }

    /// Resolves a native host bootstrap or returns its initialization failure.
    #[cfg(windows)]
    fn native(&self) -> Result<&bootstrap::NativeBootstrap, PlatformError> {
        self.native.as_ref().map_err(|error| *error)
    }

    /// Removes one deferred callback event and rearms the kernel wake if more remain.
    #[cfg(windows)]
    fn pop_deferred_event(&self) -> Option<PlatformEvent> {
        self.waker.begin_drain();
        self.context.set_wake_armed(false);
        let event = self.context.pop_event();
        if self.context.has_events()
            && let Ok(native) = self.native()
        {
            self.waker.finish_drain(
                true,
                || {
                    let _ = native.set_wake_event();
                },
                || {
                    let _ = native.post_wake_message();
                },
            );
        }
        self.context.set_wake_armed(self.waker.is_armed());
        event
    }

    /// Looks up an HWND only after generation validation, returning the integer handle by value.
    #[cfg(windows)]
    fn native_handle(&self, window: WindowId) -> Result<isize, PlatformError> {
        self.context
            .arena
            .try_lock()
            .ok()
            .and_then(|arena| arena.native_handle(window).ok().flatten())
            .ok_or(PlatformError::UnknownWindow(window))
    }

    /// Returns the native handle only when the supplied window generation is still live.
    #[cfg(windows)]
    pub fn window_raw_handle(&self, window: WindowId) -> Result<isize, PlatformError> {
        self.native_handle(window)
    }
}

impl Default for Win32PlatformHost {
    fn default() -> Self {
        Self::new()
    }
}

impl PlatformHost for Win32PlatformHost {
    /// Validates the request, reserves an ID, and creates a native window without holding an arena borrow.
    #[cfg(windows)]
    fn create_window(&mut self, config: WindowConfig) -> Result<WindowId, PlatformError> {
        config.validate()?;
        let native = self.native()?;
        let id = {
            let mut arena = self
                .context
                .arena
                .try_lock()
                .map_err(|_| PlatformError::BackendFailure("window arena is reentrant"))?;
            let id = arena
                .allocate()
                .map_err(|_| PlatformError::BackendFailure("window arena exhausted"))?;
            arena
                .transition(id, lifecycle::WindowLifecycleState::Creating)
                .map_err(|_| PlatformError::BackendFailure("window lifecycle rejected creation"))?;
            id
        };
        let creation = {
            let _callback_context = self.context.install();
            native.create_window_with_path(id, &config, self.surface_path)
        };
        match creation {
            Ok(_) => {
                self.context
                    .arena
                    .try_lock()
                    .map_err(|_| PlatformError::BackendFailure("window arena is reentrant"))?
                    .transition(id, lifecycle::WindowLifecycleState::Alive)
                    .map_err(|_| {
                        PlatformError::BackendFailure("window lifecycle rejected attach")
                    })?;
                if let Ok(popup_host) = self.popup_host.as_mut() {
                    popup_host.bind_parent(id);
                }
                Ok(id)
            }
            Err(error) => {
                if let Ok(mut arena) = self.context.arena.try_lock() {
                    let _ = arena.retire_failed_create(id);
                }
                Err(error)
            }
        }
    }

    /// Creates a deterministic logical window in non-Windows test and development builds.
    #[cfg(not(windows))]
    fn create_window(&mut self, config: WindowConfig) -> Result<WindowId, PlatformError> {
        self.headless.create_window(config)
    }

    /// Waits on the kernel event and message queue, then drains normalized callbacks outside `WndProc`.
    #[cfg(windows)]
    fn next_event(&mut self, deadline: Option<Deadline>) -> Result<PlatformEvent, PlatformError> {
        if self.context.has_events() {
            return self
                .pop_deferred_event()
                .ok_or(PlatformError::BackendFailure(
                    "deferred event queue changed",
                ));
        }
        let native = self.native()?;
        let wait_result = native.wait(deadline, self.frame_latency_handle)?;
        self.waker.begin_drain();
        self.context.set_wake_armed(false);
        let quit = {
            let _callback_context = self.context.install();
            native.pump_messages()?
        };
        if quit {
            return Err(PlatformError::HostClosed);
        }
        if let Some(event) = self.context.pop_event() {
            if self.context.has_events() {
                self.waker.finish_drain(
                    true,
                    || {
                        let _ = native.set_wake_event();
                    },
                    || {
                        let _ = native.post_wake_message();
                    },
                );
            }
            self.context.set_wake_armed(self.waker.is_armed());
            return Ok(event);
        }
        self.context.set_wake_armed(self.waker.is_armed());
        match wait_result {
            bootstrap::WaitResult::Timeout => Ok(PlatformEvent::IdleTimeout),
            bootstrap::WaitResult::Wake | bootstrap::WaitResult::FrameLatency => {
                Ok(PlatformEvent::WakeRequested)
            }
            bootstrap::WaitResult::Messages => Ok(PlatformEvent::IdleTimeout),
        }
    }

    /// Returns deterministic scripted events on non-Windows targets.
    #[cfg(not(windows))]
    fn next_event(&mut self, deadline: Option<Deadline>) -> Result<PlatformEvent, PlatformError> {
        self.headless.next_event(deadline)
    }

    /// Signals the event object before a best-effort wake message on the rising latch edge.
    #[cfg(windows)]
    fn request_wakeup(&self) -> Result<(), PlatformError> {
        let native = self.native()?;
        let signal_error = std::cell::Cell::new(None);
        self.waker.produce(
            || {
                if let Err(error) = native.set_wake_event() {
                    signal_error.set(Some(error));
                }
            },
            || {
                let _ = native.post_wake_message();
            },
        );
        if let Some(error) = signal_error.get() {
            self.waker.begin_drain();
            self.context.set_wake_armed(false);
            Err(error)
        } else {
            self.context.set_wake_armed(self.waker.is_armed());
            Ok(())
        }
    }

    /// Signals the deterministic headless wake model on non-Windows targets.
    #[cfg(not(windows))]
    fn request_wakeup(&self) -> Result<(), PlatformError> {
        self.headless.request_wakeup()
    }

    /// Applies supported native title and redraw commands after validating their window generation.
    #[cfg(windows)]
    fn apply(&mut self, command: PlatformCommand) -> Result<(), PlatformError> {
        let window = command.window();
        let hwnd = match window {
            Some(id) => self.native_handle(id)?,
            None => 0,
        };
        let native = self.native()?;
        match command {
            PlatformCommand::SetTitle { title, .. } => native.set_title(hwnd, &title),
            PlatformCommand::RequestRedraw { .. } => native.request_redraw(hwnd),
            PlatformCommand::SetCursor { cursor, .. } => native.set_cursor(cursor),
            PlatformCommand::SetImeCursorArea { .. } | PlatformCommand::SetImeTarget { .. } => Err(
                PlatformError::BackendFailure("IME target bridge is not initialized"),
            ),
            PlatformCommand::SetClipboardText { .. }
            | PlatformCommand::RequestClipboardText { .. } => Err(PlatformError::BackendFailure(
                "clipboard bridge is not initialized",
            )),
            _ => Err(PlatformError::BackendFailure(
                "platform command is unsupported",
            )),
        }
    }

    /// Applies a command through the deterministic headless host on non-Windows targets.
    #[cfg(not(windows))]
    fn apply(&mut self, command: PlatformCommand) -> Result<(), PlatformError> {
        self.headless.apply(command)
    }

    /// Destroys a native window and reclaims its detached arena slot after callbacks return.
    #[cfg(windows)]
    fn close_window(&mut self, window: WindowId) -> Result<(), PlatformError> {
        self.popup_host
            .as_mut()
            .map_err(|error| *error)?
            .hide_all_for_parent(window)?;
        let native = self.native()?;
        let hwnd = {
            let mut arena = self
                .context
                .arena
                .try_lock()
                .map_err(|_| PlatformError::BackendFailure("window arena is reentrant"))?;
            match arena
                .state(window)
                .map_err(|_| PlatformError::UnknownWindow(window))?
            {
                lifecycle::WindowLifecycleState::Alive => {
                    arena
                        .transition(window, lifecycle::WindowLifecycleState::Closing)
                        .map_err(|_| PlatformError::UnknownWindow(window))?;
                    arena
                        .transition(window, lifecycle::WindowLifecycleState::Destroying)
                        .map_err(|_| PlatformError::UnknownWindow(window))?;
                }
                lifecycle::WindowLifecycleState::Closing => arena
                    .transition(window, lifecycle::WindowLifecycleState::Destroying)
                    .map_err(|_| PlatformError::UnknownWindow(window))?,
                lifecycle::WindowLifecycleState::Destroying => {}
                _ => return Err(PlatformError::UnknownWindow(window)),
            }
            arena
                .native_handle(window)
                .map_err(|_| PlatformError::UnknownWindow(window))?
                .ok_or(PlatformError::UnknownWindow(window))?
        };
        {
            let _callback_context = self.context.install();
            native.destroy_window(hwnd)?;
        }
        self.context
            .arena
            .try_lock()
            .map_err(|_| PlatformError::BackendFailure("window arena is reentrant"))?
            .reclaim_detached(window)
            .map_err(|_| PlatformError::BackendFailure("WM_NCDESTROY did not detach window"))?;
        self.context
            .push_host_event(PlatformEvent::WindowDestroyed { window });
        Ok(())
    }

    /// Closes a deterministic logical window on non-Windows targets.
    #[cfg(not(windows))]
    fn close_window(&mut self, window: WindowId) -> Result<(), PlatformError> {
        self.popup_host.hide_all_for_parent(window);
        self.headless.close_window(window)
    }
}

#[cfg(test)]
#[path = "bootstrap/tests.rs"]
mod tests;
