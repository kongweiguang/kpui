// @author kongweiguang

//! Shared runtime host boundaries and feature-isolated concrete adapters.

#[cfg(feature = "cpu")]
pub mod cpu;
#[cfg(all(windows, feature = "gpu"))]
mod gpu;
pub mod headless;
#[cfg(all(windows, feature = "desktop"))]
pub mod windows;

#[cfg(feature = "cpu")]
pub use cpu::CpuRuntimeHost;
pub use headless::HeadlessHost;
#[cfg(all(windows, feature = "desktop"))]
pub use windows::WindowsRuntimeHost;

use core::fmt;

use kpui_platform::{PlatformError, PlatformEvent, PlatformHost};
use kpui_render::RenderError;
use kpui_scene::FramePlan;
use kpui_text::TextBackend;
use kpui_types::{Px, ScaleFactor, Size};

/// Host capability summary consumed by callers before selecting optional paths.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct HostCapabilities {
    /// The host can create windows and deliver normalized events.
    pub platform_events: bool,
    /// The host supplies a native or portable shaping backend.
    pub text_shaping: bool,
    /// The host can submit frame plans to a renderer.
    pub frame_presentation: bool,
}

/// Failure at a platform or rendering boundary.
#[derive(Debug)]
#[non_exhaustive]
pub enum HostError {
    /// A native or deterministic platform operation failed.
    Platform(PlatformError),
    /// A frame could not be prepared, submitted, or completed.
    Render(RenderError),
}

impl fmt::Display for HostError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Platform(error) => write!(formatter, "platform host: {error}"),
            Self::Render(error) => write!(formatter, "render host: {error}"),
        }
    }
}

impl core::error::Error for HostError {}

impl From<PlatformError> for HostError {
    fn from(error: PlatformError) -> Self {
        Self::Platform(error)
    }
}

impl From<RenderError> for HostError {
    fn from(error: RenderError) -> Self {
        Self::Render(error)
    }
}

/// Runtime host contract that supplies window, text, and frame-presentation capabilities.
pub trait RuntimeHost: fmt::Debug {
    /// Returns the current logical viewport used by the layout pass.
    fn viewport(&self) -> Size<Px>;

    /// Returns the current shared-edge scale factor.
    fn scale_factor(&self) -> ScaleFactor;

    /// Returns the platform event host when this target has one.
    fn platform_host(&mut self) -> Option<&mut dyn PlatformHost> {
        None
    }

    /// Returns the selected text backend, if text shaping is available.
    fn text_backend(&self) -> Option<&dyn TextBackend> {
        None
    }

    /// Presents the retained frame plan through the host's render adapter.
    fn present(&mut self, _plan: &FramePlan) -> Result<(), HostError> {
        Ok(())
    }

    /// Reports the capability set supplied by this host.
    fn capabilities(&self) -> HostCapabilities;

    /// Waits for one event or returns `None` when no platform event loop is installed.
    fn next_event(&mut self) -> Result<Option<PlatformEvent>, HostError> {
        self.platform_host()
            .map(|platform| platform.next_event(None).map_err(HostError::Platform))
            .transpose()
    }
}
