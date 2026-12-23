// @author kongweiguang

//! Concrete Windows runtime host with native events and optional D3D11/DirectWrite adapters.

use kpui_platform::{PlatformHost, WindowConfig, WindowId};
#[cfg(feature = "gpu")]
use kpui_types::SurfaceId;
use kpui_types::{Px, ScaleFactor, Size};
#[cfg(feature = "gpu")]
use std::num::NonZeroU32;

use super::{HostCapabilities, HostError, RuntimeHost};
use kpui_platform_windows::Win32PlatformHost;

/// Windows host that owns a real top-level window and feature-selected native capabilities.
#[derive(Debug)]
pub struct WindowsRuntimeHost {
    platform: Win32PlatformHost,
    window: WindowId,
    viewport: Size<Px>,
    scale_factor: ScaleFactor,
    #[cfg(feature = "gpu")]
    presenter: super::gpu::D3D11Presenter,
    #[cfg(feature = "text-native")]
    text: kpui_text_windows::DirectWriteBackend,
}

impl WindowsRuntimeHost {
    /// Creates a native window and attaches each enabled backend to its physical surface.
    pub fn new(config: WindowConfig) -> Result<Self, HostError> {
        let viewport = config.initial_size();
        let mut platform = Win32PlatformHost::new();
        let window = platform
            .create_window(config)
            .map_err(HostError::Platform)?;
        #[cfg(feature = "gpu")]
        let presenter = {
            let handle = platform
                .window_raw_handle(window)
                .map_err(HostError::Platform)?;
            let width = positive_physical_extent(viewport.width);
            let height = positive_physical_extent(viewport.height);
            let surface = SurfaceId::new(window.index(), NonZeroU32::MIN);
            super::gpu::D3D11Presenter::new(surface, handle, width, height)?
        };
        Ok(Self {
            platform,
            window,
            viewport,
            scale_factor: ScaleFactor::STANDARD_1X,
            #[cfg(feature = "gpu")]
            presenter,
            #[cfg(feature = "text-native")]
            text: kpui_text_windows::DirectWriteBackend::new(),
        })
    }

    /// Returns the generation-checked native window handle.
    #[must_use]
    pub const fn window(&self) -> WindowId {
        self.window
    }
}

impl RuntimeHost for WindowsRuntimeHost {
    fn viewport(&self) -> Size<Px> {
        self.viewport
    }

    fn scale_factor(&self) -> ScaleFactor {
        self.scale_factor
    }

    fn platform_host(&mut self) -> Option<&mut dyn PlatformHost> {
        Some(&mut self.platform)
    }

    fn text_backend(&self) -> Option<&dyn kpui_text::TextBackend> {
        #[cfg(feature = "text-native")]
        {
            Some(&self.text)
        }
        #[cfg(not(feature = "text-native"))]
        {
            None
        }
    }

    fn present(&mut self, plan: &kpui_scene::FramePlan) -> Result<(), HostError> {
        #[cfg(feature = "gpu")]
        self.presenter.present(plan)?;
        #[cfg(not(feature = "gpu"))]
        let _ = plan;
        Ok(())
    }

    fn capabilities(&self) -> HostCapabilities {
        HostCapabilities {
            platform_events: true,
            text_shaping: cfg!(feature = "text-native"),
            frame_presentation: cfg!(feature = "gpu"),
        }
    }
}

/// Converts a validated positive logical extent into a native surface dimension.
#[cfg(feature = "gpu")]
fn positive_physical_extent(value: Px) -> u32 {
    if value.0.is_finite() && value.0 > 1.0 {
        value.0.round() as u32
    } else {
        1
    }
}
