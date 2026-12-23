// @author kongweiguang

//! Eight-state window close handling, exit policies, and frame permit scheduling.

#![deny(unsafe_code)]

use super::runtime::{DesktopRuntime, DesktopRuntimeError, ExitPolicy, WindowCloseState};
use crate::application::Application;
use kpui_platform::{DesktopCommands, FramePermit, PlatformEvent};
use kpui_types::WindowId;

impl<A: Application, H: DesktopCommands> DesktopRuntime<A, H> {
    /// Starts the close request state without invoking application code in a platform callback.
    pub fn request_close(&mut self, window: WindowId) -> Result<(), DesktopRuntimeError> {
        let state = self.window_mut(window)?;
        if state.close_state != WindowCloseState::Alive {
            return Err(DesktopRuntimeError::InvalidCloseTransition {
                window,
                state: state.close_state,
            });
        }
        state.close_state = WindowCloseState::CloseRequested;
        Ok(())
    }

    /// Moves a requested close into the client decision phase.
    pub fn await_close_decision(&mut self, window: WindowId) -> Result<(), DesktopRuntimeError> {
        let state = self.window_mut(window)?;
        if state.close_state != WindowCloseState::CloseRequested {
            return Err(DesktopRuntimeError::InvalidCloseTransition {
                window,
                state: state.close_state,
            });
        }
        state.close_state = WindowCloseState::AwaitingDecision;
        Ok(())
    }

    /// Applies a close veto or requests native destruction after approval.
    pub fn resolve_close(
        &mut self,
        window: WindowId,
        allow: bool,
    ) -> Result<(), DesktopRuntimeError> {
        let state = self.window_mut(window)?;
        if state.close_state != WindowCloseState::AwaitingDecision {
            return Err(DesktopRuntimeError::InvalidCloseTransition {
                window,
                state: state.close_state,
            });
        }
        if !allow {
            state.close_state = WindowCloseState::Alive;
            return Ok(());
        }
        state.close_state = WindowCloseState::Closing;
        if let Err(error) = self.host.platform().close_window(window) {
            if let Some(state) = self.windows.get_mut(&window) {
                state.close_state = WindowCloseState::Alive;
            }
            return Err(DesktopRuntimeError::Platform(error));
        }
        self.frame_permits.close(window)?;
        if let Some(state) = self.windows.get_mut(&window) {
            state.close_state = WindowCloseState::NativeDestroying;
        }
        Ok(())
    }

    /// Processes close and destruction events after the outer host loop has pulled them.
    pub fn process_platform_event(
        &mut self,
        event: PlatformEvent,
    ) -> Result<(), DesktopRuntimeError> {
        match event {
            PlatformEvent::CloseRequested { window } => {
                self.request_close(window)?;
                self.await_close_decision(window)
            }
            PlatformEvent::WindowDestroyed { window } => self.finish_native_destroy(window),
            _ => Ok(()),
        }
    }

    /// Records an explicit application quit request for `ExplicitQuit` policy.
    pub fn request_quit(&mut self) {
        self.explicit_quit = true;
    }

    /// Reports whether the configured policy says the outer loop may exit.
    #[must_use]
    pub fn should_exit(&self) -> bool {
        match self.exit_policy {
            ExitPolicy::LastPrimaryWindowClosed => !self.windows.values().any(|window| {
                window.role == super::runtime::WindowRole::Primary
                    && window.close_state != WindowCloseState::Retired
            }),
            ExitPolicy::ExplicitQuit => self.explicit_quit,
        }
    }

    /// Marks the window dirty and issues its next move-only frame permit.
    pub fn request_frame(&self, window: WindowId) -> Result<FramePermit, DesktopRuntimeError> {
        self.frame_permits.mark_dirty(window)?;
        self.frame_permits.issue(window).map_err(Into::into)
    }

    /// Advances a window configuration and invalidates permits issued for its prior surface state.
    pub fn reconfigure_window(&mut self, window: WindowId) -> Result<u64, DesktopRuntimeError> {
        let state = self.live_window(window)?;
        let revision = state
            .configuration_revision
            .checked_add(1)
            .ok_or(DesktopRuntimeError::InvalidSurfaceGeneration(window))?;
        let surface = state.surface;
        self.frame_permits.reconfigure(window, surface, revision)?;
        let state = self.window_mut(window)?;
        state.configuration_revision = revision;
        Ok(revision)
    }

    /// Advances native destruction to scope retirement and removes every owned scope once.
    fn finish_native_destroy(&mut self, window: WindowId) -> Result<(), DesktopRuntimeError> {
        let state = self.window_mut(window)?;
        if state.close_state != WindowCloseState::NativeDestroying {
            return Err(DesktopRuntimeError::InvalidCloseTransition {
                window,
                state: state.close_state,
            });
        }
        state.close_state = WindowCloseState::NativeDestroyed;
        state.close_state = WindowCloseState::RetiringResources;
        loop {
            let scope = self
                .windows
                .get(&window)
                .and_then(|state| state.scopes.last().copied());
            let Some(scope) = scope else {
                break;
            };
            self.engine
                .kernel
                .unmount_scope(scope)
                .map_err(|_| DesktopRuntimeError::ScopeRetirementFailed(scope))?;
            if let Some(state) = self.windows.get_mut(&window) {
                state.scopes.pop();
            }
        }
        if let Some(state) = self.windows.get_mut(&window) {
            state.close_state = WindowCloseState::Retired;
        }
        Ok(())
    }
}
