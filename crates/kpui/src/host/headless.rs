// @author kongweiguang

//! Deterministic host used by command-line smoke runs and tests without a window.

use kpui_platform::{MockPlatformHost, PlatformHost};
use kpui_types::{Px, ScaleFactor, Size};

use super::{HostCapabilities, RuntimeHost};

/// Headless host with a deterministic event queue and no renderer allocation.
#[derive(Debug)]
pub struct HeadlessHost {
    viewport: Size<Px>,
    scale_factor: ScaleFactor,
    platform: MockPlatformHost,
}

impl Default for HeadlessHost {
    fn default() -> Self {
        Self::new(Size::new(Px(640.0), Px(400.0)))
    }
}

impl HeadlessHost {
    /// Creates a no-window host for a checked logical viewport.
    #[must_use]
    pub fn new(viewport: Size<Px>) -> Self {
        Self {
            viewport,
            scale_factor: ScaleFactor::STANDARD_1X,
            platform: MockPlatformHost::new(),
        }
    }

    /// Sets a shared-edge physical scale factor for layout and scene planning.
    #[must_use]
    pub const fn with_scale_factor(mut self, scale_factor: ScaleFactor) -> Self {
        self.scale_factor = scale_factor;
        self
    }
}

impl RuntimeHost for HeadlessHost {
    fn viewport(&self) -> Size<Px> {
        self.viewport
    }

    fn scale_factor(&self) -> ScaleFactor {
        self.scale_factor
    }

    fn platform_host(&mut self) -> Option<&mut dyn PlatformHost> {
        Some(&mut self.platform)
    }

    fn capabilities(&self) -> HostCapabilities {
        HostCapabilities {
            platform_events: true,
            text_shaping: false,
            frame_presentation: false,
        }
    }
}
