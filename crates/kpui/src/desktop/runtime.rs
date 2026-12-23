// @author kongweiguang

//! Window records, scope ownership, and cross-window transfer validation.

#![deny(unsafe_code)]

use super::EngineCore;
use crate::application::Application;
use crate::runtime::RuntimeError;
use kpui_kernel::TransferRequest;
use kpui_platform::{
    DesktopCommands, FramePermitBook, FramePermitError, PlatformError, WindowConfig,
};
use kpui_types::{NodeId, ScopeId, SurfaceId, WindowId};
use std::collections::HashMap;

/// Primary and auxiliary window classes used by exit policy evaluation.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WindowRole {
    /// A window whose last close may end the process under the default policy.
    Primary,
    /// A supporting window that does not keep the process alive by itself.
    Auxiliary,
}

/// Process exit condition evaluated after every completed window close.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ExitPolicy {
    /// Exit after the final primary window reaches `Retired`.
    LastPrimaryWindowClosed,
    /// Exit only after the client explicitly requests process shutdown.
    ExplicitQuit,
}

/// Ordered close lifecycle for one desktop window generation.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WindowCloseState {
    /// Window accepts input and frame permits.
    Alive,
    /// A native or application close request has arrived.
    CloseRequested,
    /// The client is deciding whether to allow close.
    AwaitingDecision,
    /// The approved close is being prepared.
    Closing,
    /// Native destruction has been requested and awaits acknowledgement.
    NativeDestroying,
    /// Native destruction completed and logical scopes can be retired.
    NativeDestroyed,
    /// Kernel scopes and per-window resources are being retired.
    RetiringResources,
    /// Native and logical resources have been retired.
    Retired,
}

/// Window-specific ownership, close state, surface identity, and configuration revision.
#[derive(Debug)]
pub struct WindowState {
    pub(super) id: WindowId,
    pub(super) surface: SurfaceId,
    pub(super) role: WindowRole,
    pub(super) close_state: WindowCloseState,
    pub(super) configuration_revision: u64,
    pub(super) scopes: Vec<ScopeId>,
}

impl WindowState {
    /// Returns the exact window generation.
    #[must_use]
    pub const fn id(&self) -> WindowId {
        self.id
    }

    /// Returns the surface generation assigned to this window.
    #[must_use]
    pub const fn surface(&self) -> SurfaceId {
        self.surface
    }

    /// Returns whether this window is primary or auxiliary.
    #[must_use]
    pub const fn role(&self) -> WindowRole {
        self.role
    }

    /// Returns the current state in the eight-stage close protocol.
    #[must_use]
    pub const fn close_state(&self) -> WindowCloseState {
        self.close_state
    }

    /// Returns the active native surface configuration revision.
    #[must_use]
    pub const fn configuration_revision(&self) -> u64 {
        self.configuration_revision
    }

    /// Returns scopes currently owned by this window's logical tree.
    #[must_use]
    pub fn scopes(&self) -> &[ScopeId] {
        &self.scopes
    }
}

/// Desktop runtime failures at the platform, close, or scope ownership boundary.
#[derive(Debug)]
#[non_exhaustive]
pub enum DesktopRuntimeError {
    /// Native window command failed.
    Platform(PlatformError),
    /// Shared engine registration or kernel work failed.
    Runtime(RuntimeError),
    /// The requested window generation is unknown.
    UnknownWindow(WindowId),
    /// The window is no longer accepting operations.
    WindowNotAlive(WindowId),
    /// The close request does not match the current protocol state.
    InvalidCloseTransition {
        window: WindowId,
        state: WindowCloseState,
    },
    /// A scope is already owned by another window.
    ScopeAlreadyOwned(ScopeId),
    /// The source window does not own the requested scope.
    ScopeNotOwned { window: WindowId, scope: ScopeId },
    /// The source or destination mount node is not owned by its named window.
    TransferNodeOutsideWindow { window: WindowId, node: NodeId },
    /// Scope ownership was internally inconsistent during retirement.
    ScopeRetirementFailed(ScopeId),
    /// A window generation could not be represented as a surface generation.
    InvalidSurfaceGeneration(WindowId),
    /// Frame permit scheduling rejected the requested token operation.
    FramePermit(FramePermitError),
    /// The runtime could not reserve ownership storage before an atomic transfer.
    AllocationFailed,
}

impl From<PlatformError> for DesktopRuntimeError {
    fn from(error: PlatformError) -> Self {
        Self::Platform(error)
    }
}

impl From<RuntimeError> for DesktopRuntimeError {
    fn from(error: RuntimeError) -> Self {
        Self::Runtime(error)
    }
}

impl From<FramePermitError> for DesktopRuntimeError {
    fn from(error: FramePermitError) -> Self {
        Self::FramePermit(error)
    }
}

impl core::fmt::Display for DesktopRuntimeError {
    fn fmt(&self, formatter: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        write!(formatter, "desktop runtime operation failed: {self:?}")
    }
}

impl core::error::Error for DesktopRuntimeError {}

/// Multi-window host and shared engine owner with explicit close and transfer protocols.
pub struct DesktopRuntime<A: Application, H: DesktopCommands> {
    pub(super) engine: EngineCore<A>,
    pub(super) host: H,
    pub(super) windows: HashMap<WindowId, WindowState>,
    pub(super) frame_permits: FramePermitBook,
    pub(super) exit_policy: ExitPolicy,
    pub(super) explicit_quit: bool,
}

impl<A: Application, H: DesktopCommands + core::fmt::Debug> core::fmt::Debug
    for DesktopRuntime<A, H>
{
    fn fmt(&self, formatter: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        formatter
            .debug_struct("DesktopRuntime")
            .field("engine", &self.engine)
            .field("host", &self.host)
            .field("window_count", &self.windows.len())
            .field("exit_policy", &self.exit_policy)
            .finish_non_exhaustive()
    }
}

impl<A: Application, H: DesktopCommands> DesktopRuntime<A, H> {
    /// Creates one shared application engine and an empty window registry.
    pub fn new(
        application: A,
        host: H,
        exit_policy: ExitPolicy,
    ) -> Result<Self, DesktopRuntimeError> {
        Ok(Self {
            engine: EngineCore::new(application)?,
            host,
            windows: HashMap::new(),
            frame_permits: FramePermitBook::new(),
            exit_policy,
            explicit_quit: false,
        })
    }

    /// Creates a native window with one registry-owned root scope.
    pub fn create_window(
        &mut self,
        config: WindowConfig,
        role: WindowRole,
    ) -> Result<WindowId, DesktopRuntimeError> {
        let id = self.host.platform().create_window(config)?;
        let root_scope = match self.engine.create_scope() {
            Ok(scope) => scope,
            Err(error) => {
                let _ = self.host.platform().close_window(id);
                return Err(DesktopRuntimeError::Runtime(error));
            }
        };
        let Some(generation) = core::num::NonZeroU32::new(id.generation()) else {
            let _ = self.host.platform().close_window(id);
            let _ = self.engine.kernel.unmount_scope(root_scope);
            return Err(DesktopRuntimeError::InvalidSurfaceGeneration(id));
        };
        let surface = SurfaceId::new(id.index(), generation);
        if let Err(error) = self.frame_permits.register(id, surface, 0) {
            let _ = self.host.platform().close_window(id);
            let _ = self.engine.kernel.unmount_scope(root_scope);
            return Err(DesktopRuntimeError::FramePermit(error));
        }
        self.windows.insert(
            id,
            WindowState {
                id,
                surface,
                role,
                close_state: WindowCloseState::Alive,
                configuration_revision: 0,
                scopes: vec![root_scope],
            },
        );
        Ok(id)
    }

    /// Adds an existing live scope to exactly one window's ownership set.
    pub fn associate_scope(
        &mut self,
        window: WindowId,
        scope: ScopeId,
    ) -> Result<(), DesktopRuntimeError> {
        if self.engine.kernel.scope(scope).is_none() {
            return Err(DesktopRuntimeError::ScopeNotOwned { window, scope });
        }
        if self
            .windows
            .values()
            .any(|state| state.scopes.contains(&scope))
        {
            return Err(DesktopRuntimeError::ScopeAlreadyOwned(scope));
        }
        let state = self.live_window_mut(window)?;
        state
            .scopes
            .try_reserve(1)
            .map_err(|_| DesktopRuntimeError::AllocationFailed)?;
        state.scopes.push(scope);
        Ok(())
    }

    /// Atomically transfers one mounted scope and then updates its unique window owner.
    pub fn transfer_scope(
        &mut self,
        source_window: WindowId,
        destination_window: WindowId,
        request: TransferRequest,
    ) -> Result<(), DesktopRuntimeError> {
        if source_window == destination_window {
            return Err(DesktopRuntimeError::ScopeNotOwned {
                window: source_window,
                scope: request.child(),
            });
        }
        let source = self.live_window(source_window)?;
        if !source.scopes.contains(&request.child()) {
            return Err(DesktopRuntimeError::ScopeNotOwned {
                window: source_window,
                scope: request.child(),
            });
        }
        let Some(source_node_scope) = self
            .engine
            .kernel
            .node(request.expected_source())
            .map(|node| node.scope())
        else {
            return Err(DesktopRuntimeError::TransferNodeOutsideWindow {
                window: source_window,
                node: request.expected_source(),
            });
        };
        if !source.scopes.contains(&source_node_scope) {
            return Err(DesktopRuntimeError::TransferNodeOutsideWindow {
                window: source_window,
                node: request.expected_source(),
            });
        }
        let destination = self.live_window(destination_window)?;
        if destination.scopes.contains(&request.child()) {
            return Err(DesktopRuntimeError::ScopeAlreadyOwned(request.child()));
        }
        let Some(destination_node_scope) = self
            .engine
            .kernel
            .node(request.destination())
            .map(|node| node.scope())
        else {
            return Err(DesktopRuntimeError::TransferNodeOutsideWindow {
                window: destination_window,
                node: request.destination(),
            });
        };
        if !destination.scopes.contains(&destination_node_scope) {
            return Err(DesktopRuntimeError::TransferNodeOutsideWindow {
                window: destination_window,
                node: request.destination(),
            });
        }
        self.windows
            .get_mut(&destination_window)
            .ok_or(DesktopRuntimeError::UnknownWindow(destination_window))?
            .scopes
            .try_reserve(1)
            .map_err(|_| DesktopRuntimeError::AllocationFailed)?;
        self.engine.transfer_scope(request)?;
        let source = self
            .windows
            .get_mut(&source_window)
            .ok_or(DesktopRuntimeError::UnknownWindow(source_window))?;
        source.scopes.retain(|scope| *scope != request.child());
        self.windows
            .get_mut(&destination_window)
            .ok_or(DesktopRuntimeError::UnknownWindow(destination_window))?
            .scopes
            .push(request.child());
        Ok(())
    }

    /// Returns the shared engine used by every registered window.
    #[must_use]
    pub const fn engine(&self) -> &EngineCore<A> {
        &self.engine
    }

    /// Returns mutable access to the shared engine for coordinated frame and emit work.
    pub fn engine_mut(&mut self) -> &mut EngineCore<A> {
        &mut self.engine
    }

    /// Returns the host for the outer loop, which alone owns event pulling.
    pub fn host_mut(&mut self) -> &mut H {
        &mut self.host
    }

    /// Returns immutable state for a known window generation.
    #[must_use]
    pub fn window(&self, window: WindowId) -> Option<&WindowState> {
        self.windows.get(&window)
    }

    /// Returns the configured process exit policy.
    #[must_use]
    pub const fn exit_policy(&self) -> ExitPolicy {
        self.exit_policy
    }

    /// Looks up any known window generation.
    pub(super) fn window_mut(
        &mut self,
        window: WindowId,
    ) -> Result<&mut WindowState, DesktopRuntimeError> {
        self.windows
            .get_mut(&window)
            .ok_or(DesktopRuntimeError::UnknownWindow(window))
    }

    /// Looks up a live window eligible for command and ownership operations.
    pub(super) fn live_window(
        &self,
        window: WindowId,
    ) -> Result<&WindowState, DesktopRuntimeError> {
        let state = self
            .windows
            .get(&window)
            .ok_or(DesktopRuntimeError::UnknownWindow(window))?;
        if state.close_state != WindowCloseState::Alive {
            return Err(DesktopRuntimeError::WindowNotAlive(window));
        }
        Ok(state)
    }

    /// Looks up a mutable live window eligible for command and ownership operations.
    pub(super) fn live_window_mut(
        &mut self,
        window: WindowId,
    ) -> Result<&mut WindowState, DesktopRuntimeError> {
        let state = self.window_mut(window)?;
        if state.close_state != WindowCloseState::Alive {
            return Err(DesktopRuntimeError::WindowNotAlive(window));
        }
        Ok(state)
    }
}
