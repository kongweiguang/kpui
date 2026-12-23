// @author kongweiguang

//! Single-owner desktop command sessions that keep the native event pump outside callbacks.

#![deny(unsafe_code)]

use crate::{
    MockPlatformHost, PlatformCommand, PlatformError, PlatformEvent, PlatformHost,
    PlatformPopupHost, PopupFrame, PopupId, PopupPlacementMode, WindowConfig, WindowId,
};
use core::fmt;
use core::sync::atomic::{AtomicBool, Ordering};
use kpui_types::{Point, Px, Rect};
use std::sync::Arc;

/// Thread-safe coalesced wake callback that can be cloned by worker threads.
#[derive(Clone)]
pub struct WakeHandle {
    pending: Arc<AtomicBool>,
    signal: Option<Arc<dyn Fn() + Send + Sync>>,
}

impl fmt::Debug for WakeHandle {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("WakeHandle")
            .field("pending", &self.is_pending())
            .field("has_signal", &self.signal.is_some())
            .finish()
    }
}

impl Default for WakeHandle {
    fn default() -> Self {
        Self::new()
    }
}

impl WakeHandle {
    /// Creates a wake handle with no platform callback for deterministic hosts.
    #[must_use]
    pub fn new() -> Self {
        Self {
            pending: Arc::new(AtomicBool::new(false)),
            signal: None,
        }
    }

    /// Creates a wake handle whose rising edge signals a host-owned thread-safe event.
    #[must_use]
    pub fn with_signal(signal: impl Fn() + Send + Sync + 'static) -> Self {
        Self {
            pending: Arc::new(AtomicBool::new(false)),
            signal: Some(Arc::new(signal)),
        }
    }

    /// Arms the wake latch and signals the host once until a consumer clears it.
    pub fn wake(&self) -> bool {
        let newly_pending = !self.pending.swap(true, Ordering::SeqCst);
        if newly_pending && let Some(signal) = &self.signal {
            signal();
        }
        newly_pending
    }

    /// Clears and returns the pending wake latch before a consumer drains work.
    pub fn take(&self) -> bool {
        self.pending.swap(false, Ordering::SeqCst)
    }

    /// Reports whether a worker has requested a wake since the last drain.
    #[must_use]
    pub fn is_pending(&self) -> bool {
        self.pending.load(Ordering::SeqCst)
    }
}

/// Unified mutable command access for platform and popup hosts sharing one native owner.
pub trait DesktopCommands {
    /// Returns the single mutable platform host capability.
    fn platform(&mut self) -> &mut dyn PlatformHost;

    /// Returns popup commands when the platform host provides a separate popup capability.
    fn popup(&mut self) -> Option<&mut dyn PlatformPopupHost>;
}

/// Callback-scoped host capability that cannot recursively pull the next platform event.
pub struct HostSession<'a> {
    commands: &'a mut dyn DesktopCommands,
    wake: &'a WakeHandle,
}

impl fmt::Debug for HostSession<'_> {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("HostSession")
            .field("wake_pending", &self.wake.is_pending())
            .finish_non_exhaustive()
    }
}

impl<'a> HostSession<'a> {
    /// Borrows a command host and a wake handle for one client callback.
    #[must_use]
    pub fn new(commands: &'a mut dyn DesktopCommands, wake: &'a WakeHandle) -> Self {
        Self { commands, wake }
    }

    /// Applies a platform command without exposing event-pump methods to the callback.
    pub fn apply(&mut self, command: PlatformCommand) -> Result<(), PlatformError> {
        self.commands.platform().apply(command)
    }

    /// Creates a native window through the active platform command owner.
    pub fn create_window(&mut self, config: WindowConfig) -> Result<WindowId, PlatformError> {
        self.commands.platform().create_window(config)
    }

    /// Requests native destruction for one window generation.
    pub fn close_window(&mut self, window: WindowId) -> Result<(), PlatformError> {
        self.commands.platform().close_window(window)
    }

    /// Returns the popup placement mode when popup commands are available.
    #[must_use]
    pub fn popup_placement_mode(&mut self) -> Option<PopupPlacementMode> {
        self.commands.popup().map(|popup| popup.placement_mode())
    }

    /// Queries the available popup work area without retaining a second mutable host borrow.
    #[must_use]
    pub fn available_screen_room(&mut self, anchor: Point<Px>) -> Option<Rect<Px>> {
        self.commands
            .popup()
            .and_then(|popup| popup.available_screen_room(anchor))
    }

    /// Shows a popup using the platform's one mutable popup capability.
    pub fn show_popup(&mut self, frame: PopupFrame) -> Result<PopupId, PlatformError> {
        self.commands
            .popup()
            .ok_or(PlatformError::BackendFailure("popup host unavailable"))?
            .show_popup(frame)
    }

    /// Updates a popup through the platform's one mutable popup capability.
    pub fn update_popup(&mut self, id: PopupId, frame: PopupFrame) -> Result<(), PlatformError> {
        self.commands
            .popup()
            .ok_or(PlatformError::BackendFailure("popup host unavailable"))?
            .update_popup(id, frame)
    }

    /// Hides a popup through the platform's one mutable popup capability.
    pub fn hide_popup(&mut self, id: PopupId) -> Result<(), PlatformError> {
        self.commands
            .popup()
            .ok_or(PlatformError::BackendFailure("popup host unavailable"))?
            .hide_popup(id)
    }

    /// Signals a worker-safe wake request without reentering the native message pump.
    pub fn wake(&self) -> bool {
        self.wake.wake()
    }

    /// Clones the wake handle for work scheduled beyond this callback's lifetime.
    #[must_use]
    pub fn wake_handle(&self) -> WakeHandle {
        self.wake.clone()
    }
}

/// Controls whether the client asks the outer event loop to continue or exit.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LoopControl {
    /// Return to the outer host event loop.
    Continue,
    /// Exit the outer host event loop after the callback returns.
    Exit,
}

/// Client callbacks run with command access and a linear permit for frame-ready work.
pub trait DesktopClient {
    /// Error type chosen by the application integrating the desktop loop.
    type Error;

    /// Dispatches one already-pulled event without allowing another event-pump pull.
    fn dispatch(
        &mut self,
        host: &mut HostSession<'_>,
        event: PlatformEvent,
    ) -> Result<LoopControl, Self::Error>;

    /// Handles one frame-ready notification with its move-only presentation permit.
    fn frame_ready(
        &mut self,
        host: &mut HostSession<'_>,
        permit: crate::FramePermit,
    ) -> Result<LoopControl, Self::Error>;
}

impl DesktopCommands for MockPlatformHost {
    /// Uses the mock host as its only mutable platform command capability.
    fn platform(&mut self) -> &mut dyn PlatformHost {
        self
    }

    /// The deterministic mock host has no native popup capability.
    fn popup(&mut self) -> Option<&mut dyn PlatformPopupHost> {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::FramePermitBook;
    use core::num::NonZeroU32;
    use std::sync::atomic::{AtomicUsize, Ordering as AtomicOrdering};

    /// A callback can issue commands and worker wakes without receiving the raw event pump.
    #[test]
    fn host_session_applies_commands_and_coalesces_wakes() {
        let mut host = MockPlatformHost::new();
        let config = WindowConfig::new("session", kpui_types::Size::new(Px(200.0), Px(120.0)));
        let window = host
            .create_window(config)
            .expect("window should be created");
        let calls = Arc::new(AtomicUsize::new(0));
        let callback_calls = Arc::clone(&calls);
        let wake = WakeHandle::with_signal(move || {
            callback_calls.fetch_add(1, AtomicOrdering::SeqCst);
        });
        {
            let mut session = HostSession::new(&mut host, &wake);
            session
                .apply(PlatformCommand::RequestRedraw { window })
                .expect("live window should accept redraw");
            assert!(session.wake());
            assert!(!session.wake());
            let _clone = session.wake_handle();
        }
        assert_eq!(calls.load(AtomicOrdering::SeqCst), 1);
        assert!(wake.take());
    }

    /// The required `DesktopClient` frame callback accepts the move-only permit by value.
    #[test]
    fn desktop_client_contract_uses_move_only_permits() {
        struct Client;

        impl DesktopClient for Client {
            type Error = PlatformError;

            fn dispatch(
                &mut self,
                _host: &mut HostSession<'_>,
                _event: PlatformEvent,
            ) -> Result<LoopControl, Self::Error> {
                Ok(LoopControl::Continue)
            }

            fn frame_ready(
                &mut self,
                _host: &mut HostSession<'_>,
                permit: crate::FramePermit,
            ) -> Result<LoopControl, Self::Error> {
                permit.present().map_err(|_| PlatformError::HostClosed)?;
                Ok(LoopControl::Continue)
            }
        }

        fn assert_send_sync<T: Send + Sync>() {}
        assert_send_sync::<WakeHandle>();
        let mut host = MockPlatformHost::new();
        let config = WindowConfig::new(
            "desktop-client",
            kpui_types::Size::new(Px(200.0), Px(120.0)),
        );
        let window = host
            .create_window(config)
            .expect("window should be created");
        let surface = crate::SurfaceId::new(
            window.index(),
            NonZeroU32::new(window.generation()).expect("valid window generation"),
        );
        let permits = FramePermitBook::new();
        permits
            .register(window, surface, 0)
            .expect("window should register");
        let permit = permits.issue(window).expect("frame permit should issue");
        let wake = WakeHandle::new();
        let mut client = Client;
        let mut session = HostSession::new(&mut host, &wake);
        assert_eq!(
            client.frame_ready(&mut session, permit),
            Ok(LoopControl::Continue)
        );
        assert!(!permits.is_dirty(window));
    }
}
