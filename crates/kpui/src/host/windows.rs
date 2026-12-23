// @author kongweiguang

//! Concrete Windows runtime host with native events and feature-selected frame presenters.

use kpui_platform::{Deadline, PlatformEvent, PlatformHost, WindowConfig, WindowId};
use kpui_platform_windows::Win32PlatformHost;
use kpui_platform_windows::WindowSurfacePath;
#[cfg(feature = "cpu")]
use kpui_platform_windows::dib_surface::DibSurface;
use kpui_render::RenderError;
#[cfg(feature = "cpu")]
use kpui_renderer_cpu::{CpuTileRenderer, ScalarReferenceResources};
#[cfg(feature = "cpu")]
use kpui_types::Color;
#[cfg(feature = "gpu")]
use kpui_types::SurfaceId;
use kpui_types::{Px, ScaleFactor, Size};
#[cfg(feature = "gpu")]
use std::num::NonZeroU32;

use super::{HostCapabilities, HostError, RuntimeHost};

/// Windows host that owns one top-level window and its selected native presenter.
#[derive(Debug)]
pub struct WindowsRuntimeHost {
    platform: Win32PlatformHost,
    window: WindowId,
    viewport: Size<Px>,
    scale_factor: ScaleFactor,
    #[cfg(feature = "gpu")]
    presenter: Option<super::gpu::D3D11Presenter>,
    #[cfg(feature = "cpu")]
    cpu_renderer: CpuTileRenderer,
    #[cfg(feature = "cpu")]
    cpu_surface: Option<DibSurface>,
    #[cfg(all(feature = "cpu", feature = "gpu"))]
    cpu_fallback_config: WindowConfig,
    #[cfg(feature = "text-native")]
    text: kpui_text_windows::DirectWriteBackend,
}

impl WindowsRuntimeHost {
    /// Creates a native window and attaches its enabled GPU or CPU presentation resources.
    pub fn new(config: WindowConfig) -> Result<Self, HostError> {
        let configured_viewport = config.initial_size();
        #[cfg(all(feature = "cpu", feature = "gpu"))]
        let cpu_fallback_config = config.clone();
        let surface_path = if cfg!(feature = "gpu") {
            WindowSurfacePath::GpuComposition
        } else {
            WindowSurfacePath::CpuDib
        };
        let mut platform = Win32PlatformHost::new_with_surface_path(surface_path);
        let window = platform
            .create_window(config)
            .map_err(HostError::Platform)?;
        let (viewport, scale_factor) =
            initial_window_metrics(&mut platform, window, configured_viewport)?;
        #[cfg(feature = "gpu")]
        let presenter = {
            let handle = platform
                .window_raw_handle(window)
                .map_err(HostError::Platform)?;
            let width = positive_physical_extent(viewport.width, scale_factor)?;
            let height = positive_physical_extent(viewport.height, scale_factor)?;
            let surface = SurfaceId::new(window.index(), NonZeroU32::MIN);
            super::gpu::D3D11Presenter::new(surface, handle, width, height)?
        };
        #[cfg(feature = "cpu")]
        let (cpu_renderer, cpu_surface) = {
            let width = positive_physical_extent(viewport.width, scale_factor)?;
            let height = positive_physical_extent(viewport.height, scale_factor)?;
            let renderer = CpuTileRenderer::new(width, height, Color::TRANSPARENT)
                .map_err(HostError::Render)?;
            let surface = if cfg!(feature = "gpu") {
                None
            } else {
                Some(DibSurface::new(width, height).map_err(|_| {
                    HostError::Render(RenderError::ExtensionFailed(
                        "Win32 CPU DIB surface creation failed",
                    ))
                })?)
            };
            (renderer, surface)
        };
        Ok(Self {
            platform,
            window,
            viewport,
            scale_factor,
            #[cfg(feature = "gpu")]
            presenter: Some(presenter),
            #[cfg(feature = "cpu")]
            cpu_renderer,
            #[cfg(feature = "cpu")]
            cpu_surface,
            #[cfg(all(feature = "cpu", feature = "gpu"))]
            cpu_fallback_config,
            #[cfg(feature = "text-native")]
            text: kpui_text_windows::DirectWriteBackend::new(),
        })
    }

    /// Returns the generation-checked native window handle.
    #[must_use]
    pub const fn window(&self) -> WindowId {
        self.window
    }

    /// Presents through the CPU renderer after the native target is GDI-compatible.
    #[cfg(feature = "cpu")]
    fn present_cpu(&mut self, plan: &kpui_scene::FramePlan) -> Result<(), HostError> {
        let viewport = plan.viewport();
        let width = u32::try_from(viewport.width.0).map_err(|_| {
            HostError::Render(RenderError::ExtensionFailed(
                "CPU DIB frame width is invalid",
            ))
        })?;
        let height = u32::try_from(viewport.height.0).map_err(|_| {
            HostError::Render(RenderError::ExtensionFailed(
                "CPU DIB frame height is invalid",
            ))
        })?;
        if width == 0 && height == 0 {
            if let Some(surface) = self.cpu_surface.as_mut() {
                surface.resize(0, 0).map_err(|_| {
                    HostError::Render(RenderError::ExtensionFailed(
                        "Win32 CPU DIB minimize failed",
                    ))
                })?;
            }
            return Ok(());
        }
        if width == 0 || height == 0 {
            return Err(HostError::Render(RenderError::ExtensionFailed(
                "CPU DIB frame extent is invalid",
            )));
        }
        let surface =
            self.cpu_surface
                .as_mut()
                .ok_or(HostError::Render(RenderError::ExtensionFailed(
                    "CPU DIB surface has not been attached",
                )))?;
        if surface.width() != width || surface.height() != height {
            surface.resize(width, height).map_err(|_| {
                HostError::Render(RenderError::ExtensionFailed(
                    "Win32 CPU DIB surface resize failed",
                ))
            })?;
        }
        let framebuffer = self
            .cpu_renderer
            .render_frame(plan, &ScalarReferenceResources::new())
            .map_err(|error| HostError::Render(error.into()))?;
        surface.upload_rgba(framebuffer.bytes()).map_err(|_| {
            HostError::Render(RenderError::ExtensionFailed(
                "Win32 CPU DIB pixel upload failed",
            ))
        })?;
        let handle = self
            .platform
            .window_raw_handle(self.window)
            .map_err(HostError::Platform)?;
        surface.present(handle).map_err(|_| {
            HostError::Render(RenderError::ExtensionFailed(
                "Win32 CPU DIB BitBlt presentation failed",
            ))
        })
    }

    /// Recreates the HWND under a GDI-compatible path before presenting the CPU DIB.
    #[cfg(all(feature = "cpu", feature = "gpu"))]
    fn activate_cpu_fallback(&mut self) -> Result<(), HostError> {
        let Some(_) = self.presenter.take() else {
            return Ok(());
        };
        let window = self
            .platform
            .recreate_window_for_surface_path(
                self.window,
                WindowSurfacePath::CpuDib,
                self.cpu_fallback_config.clone(),
            )
            .map_err(HostError::Platform)?;
        let (viewport, scale_factor) = initial_window_metrics(
            &mut self.platform,
            window,
            self.cpu_fallback_config.initial_size(),
        )?;
        let width = positive_physical_extent(viewport.width, scale_factor)?;
        let height = positive_physical_extent(viewport.height, scale_factor)?;
        let renderer =
            CpuTileRenderer::new(width, height, Color::TRANSPARENT).map_err(HostError::Render)?;
        let surface = DibSurface::new(width, height).map_err(|_| {
            HostError::Render(RenderError::ExtensionFailed(
                "Win32 CPU fallback DIB surface creation failed",
            ))
        })?;
        self.window = window;
        self.viewport = viewport;
        self.scale_factor = scale_factor;
        self.cpu_renderer = renderer;
        self.cpu_surface = Some(surface);
        Ok(())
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
        {
            let gpu_result = if plan.viewport().width.0 > 0 && plan.viewport().height.0 > 0 {
                self.presenter
                    .as_mut()
                    .map(|presenter| presenter.present(plan))
            } else {
                None
            };
            if let Some(result) = gpu_result {
                match result {
                    Ok(()) => {
                        self.platform.reset_device_recovery();
                        return Ok(());
                    }
                    Err(error) => {
                        if matches!(&error, HostError::Render(RenderError::DeviceLost)) {
                            let retry_allowed = self
                                .presenter
                                .as_ref()
                                .is_some_and(super::gpu::D3D11Presenter::recovery_retry_allowed);
                            if retry_allowed {
                                self.platform
                                    .schedule_device_recovery_retry(self.window)
                                    .map_err(HostError::Platform)?;
                                return Err(error);
                            }
                            #[cfg(feature = "cpu")]
                            {
                                self.activate_cpu_fallback()?;
                                return self.present_cpu(plan);
                            }
                        }
                        return Err(error);
                    }
                }
            }
        }
        #[cfg(feature = "cpu")]
        {
            self.present_cpu(plan)
        }
        #[cfg(not(feature = "cpu"))]
        {
            let _ = plan;
            Ok(())
        }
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

/// Reads the real initial client extent and DPI from the synchronous native resize event.
fn initial_window_metrics(
    platform: &mut Win32PlatformHost,
    window: WindowId,
    configured_viewport: Size<Px>,
) -> Result<(Size<Px>, ScaleFactor), HostError> {
    let mut viewport = None;
    let mut scale_factor = None;
    loop {
        match platform.next_event(Some(Deadline::from_millis(0))) {
            Ok(PlatformEvent::Resized {
                window: event_window,
                size,
                scale_factor: event_scale,
            }) if event_window == window => {
                viewport = Some(size);
                scale_factor = Some(event_scale);
            }
            Ok(PlatformEvent::ScaleFactorChanged {
                window: event_window,
                scale_factor: event_scale,
            }) if event_window == window => scale_factor = Some(event_scale),
            Ok(PlatformEvent::Minimized {
                window: event_window,
            }) if event_window == window => {
                viewport = Some(Size::new(Px(0.0), Px(0.0)));
            }
            Ok(PlatformEvent::IdleTimeout) | Err(_) => break,
            Ok(_) => {}
        }
    }
    let viewport = viewport.unwrap_or(configured_viewport);
    let scale_factor = scale_factor.ok_or(HostError::Platform(
        kpui_platform::PlatformError::BackendFailure(
            "initial window DPI was not reported by Win32",
        ),
    ))?;
    Ok((viewport, scale_factor))
}

/// Converts logical client dimensions to checked physical pixels at the actual window DPI.
#[cfg(any(feature = "gpu", feature = "cpu"))]
fn positive_physical_extent(value: Px, scale_factor: ScaleFactor) -> Result<u32, HostError> {
    if value.0 == 0.0 {
        return Ok(1);
    }
    let physical = f64::from(value.0) * scale_factor.value();
    if !physical.is_finite() || physical <= 0.0 || physical > 16_384.0 {
        return Err(HostError::Render(RenderError::ExtensionFailed(
            "initial physical client extent is outside the supported range",
        )));
    }
    Ok(physical.round() as u32)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Confirms initial client sizes use the real monitor scale and reject impossible physical extents.
    #[test]
    fn initial_physical_extent_uses_window_dpi() {
        let scale = ScaleFactor::new(1.5).unwrap();
        assert_eq!(positive_physical_extent(Px(800.0), scale).unwrap(), 1_200);
        assert!(positive_physical_extent(Px(12_000.0), scale).is_err());
    }
}
