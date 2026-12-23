// @author kongweiguang

//! Concrete Windows runtime host with native events and feature-selected frame presenters.

use kpui_platform::{PlatformHost, WindowConfig, WindowId};
#[cfg(all(feature = "cpu", not(feature = "gpu")))]
use kpui_platform_windows::dib_surface::DibSurface;
#[cfg(all(feature = "cpu", not(feature = "gpu")))]
use kpui_renderer_cpu::{CpuTileRenderer, ScalarReferenceResources};
#[cfg(all(feature = "cpu", not(feature = "gpu")))]
use kpui_types::Color;
#[cfg(feature = "gpu")]
use kpui_types::SurfaceId;
use kpui_types::{Px, ScaleFactor, Size};
#[cfg(feature = "gpu")]
use std::num::NonZeroU32;

use super::{HostCapabilities, HostError, RuntimeHost};
use kpui_platform_windows::Win32PlatformHost;

/// Windows host that owns one top-level window and its selected native presenter.
#[derive(Debug)]
pub struct WindowsRuntimeHost {
    platform: Win32PlatformHost,
    window: WindowId,
    viewport: Size<Px>,
    scale_factor: ScaleFactor,
    #[cfg(feature = "gpu")]
    presenter: super::gpu::D3D11Presenter,
    #[cfg(all(feature = "cpu", not(feature = "gpu")))]
    cpu_renderer: CpuTileRenderer,
    #[cfg(all(feature = "cpu", not(feature = "gpu")))]
    cpu_surface: DibSurface,
    #[cfg(feature = "text-native")]
    text: kpui_text_windows::DirectWriteBackend,
}

impl WindowsRuntimeHost {
    /// Creates a native window and attaches its enabled GPU or CPU presentation resources.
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
        #[cfg(all(feature = "cpu", not(feature = "gpu")))]
        let (cpu_renderer, cpu_surface) = {
            let width = positive_physical_extent(viewport.width);
            let height = positive_physical_extent(viewport.height);
            let renderer = CpuTileRenderer::new(width, height, Color::TRANSPARENT)
                .map_err(HostError::Render)?;
            let surface = DibSurface::new(width, height).map_err(|_| {
                HostError::Render(kpui_render::RenderError::ExtensionFailed(
                    "Win32 CPU DIB surface creation failed",
                ))
            })?;
            (renderer, surface)
        };
        Ok(Self {
            platform,
            window,
            viewport,
            scale_factor: ScaleFactor::STANDARD_1X,
            #[cfg(feature = "gpu")]
            presenter,
            #[cfg(all(feature = "cpu", not(feature = "gpu")))]
            cpu_renderer,
            #[cfg(all(feature = "cpu", not(feature = "gpu")))]
            cpu_surface,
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
    /// Returns the logical viewport used by the current runtime host.
    fn viewport(&self) -> Size<Px> {
        self.viewport
    }

    /// Returns the shared-edge scale factor for this host.
    fn scale_factor(&self) -> ScaleFactor {
        self.scale_factor
    }

    /// Exposes the native Win32 event host to the runtime dispatcher.
    fn platform_host(&mut self) -> Option<&mut dyn PlatformHost> {
        Some(&mut self.platform)
    }

    /// Returns the native text backend when that feature is enabled.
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

    /// Presents through D3D11 when enabled, otherwise uploads and `BitBlt`s the reusable CPU DIB.
    fn present(&mut self, plan: &kpui_scene::FramePlan) -> Result<(), HostError> {
        #[cfg(feature = "gpu")]
        self.presenter.present(plan)?;
        #[cfg(all(feature = "cpu", not(feature = "gpu")))]
        {
            let viewport = plan.viewport();
            let width = u32::try_from(viewport.width.0).map_err(|_| {
                HostError::Render(kpui_render::RenderError::ExtensionFailed(
                    "CPU DIB frame width is invalid",
                ))
            })?;
            let height = u32::try_from(viewport.height.0).map_err(|_| {
                HostError::Render(kpui_render::RenderError::ExtensionFailed(
                    "CPU DIB frame height is invalid",
                ))
            })?;
            if width == 0 && height == 0 {
                self.cpu_surface.resize(0, 0).map_err(|_| {
                    HostError::Render(kpui_render::RenderError::ExtensionFailed(
                        "Win32 CPU DIB minimize failed",
                    ))
                })?;
                return Ok(());
            }
            if width == 0 || height == 0 {
                return Err(HostError::Render(
                    kpui_render::RenderError::ExtensionFailed("CPU DIB frame extent is invalid"),
                ));
            }
            if self.cpu_surface.width() != width || self.cpu_surface.height() != height {
                self.cpu_surface.resize(width, height).map_err(|_| {
                    HostError::Render(kpui_render::RenderError::ExtensionFailed(
                        "Win32 CPU DIB surface resize failed",
                    ))
                })?;
            }
            let framebuffer = self
                .cpu_renderer
                .render_frame(plan, &ScalarReferenceResources::new())
                .map_err(|error| HostError::Render(error.into()))?;
            self.cpu_surface
                .upload_rgba(framebuffer.bytes())
                .map_err(|_| {
                    HostError::Render(kpui_render::RenderError::ExtensionFailed(
                        "Win32 CPU DIB pixel upload failed",
                    ))
                })?;
            let handle = self
                .platform
                .window_raw_handle(self.window)
                .map_err(HostError::Platform)?;
            self.cpu_surface.present(handle).map_err(|_| {
                HostError::Render(kpui_render::RenderError::ExtensionFailed(
                    "Win32 CPU DIB BitBlt presentation failed",
                ))
            })?;
        }
        #[cfg(all(not(feature = "gpu"), not(feature = "cpu")))]
        let _ = plan;
        Ok(())
    }

    /// Reports event, text, and rendering capabilities supplied by enabled features.
    fn capabilities(&self) -> HostCapabilities {
        HostCapabilities {
            platform_events: true,
            text_shaping: cfg!(feature = "text-native"),
            frame_presentation: cfg!(any(feature = "gpu", feature = "cpu")),
        }
    }
}

/// Converts a validated positive logical extent into a native surface dimension.
#[cfg(any(feature = "gpu", feature = "cpu"))]
fn positive_physical_extent(value: Px) -> u32 {
    if value.0.is_finite() && value.0 > 1.0 {
        value.0.round() as u32
    } else {
        1
    }
}
