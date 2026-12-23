// @author kongweiguang

//! Optional scalar CPU presentation adapter backed by the reference rasterizer.

use kpui_renderer_cpu::{RgbaBuffer, render_scalar_reference};
use kpui_types::{Px, Size};

use super::headless::HeadlessHost;
use super::{HostCapabilities, HostError, RuntimeHost};
use kpui_scene::FramePlan;

/// Headless runtime host that renders each committed plan through the scalar CPU reference.
#[derive(Debug)]
pub struct CpuRuntimeHost {
    headless: HeadlessHost,
    last_frame: Option<RgbaBuffer>,
}

impl CpuRuntimeHost {
    /// Creates a CPU reference host for the requested logical viewport.
    #[must_use]
    pub fn new(viewport: Size<Px>) -> Self {
        Self {
            headless: HeadlessHost::new(viewport),
            last_frame: None,
        }
    }

    /// Returns the latest rasterized image, if a frame has been presented.
    #[must_use]
    pub fn last_frame(&self) -> Option<&RgbaBuffer> {
        self.last_frame.as_ref()
    }
}

impl RuntimeHost for CpuRuntimeHost {
    fn viewport(&self) -> Size<Px> {
        self.headless.viewport()
    }

    fn scale_factor(&self) -> kpui_types::ScaleFactor {
        self.headless.scale_factor()
    }

    fn platform_host(&mut self) -> Option<&mut dyn kpui_platform::PlatformHost> {
        self.headless.platform_host()
    }

    fn present(&mut self, plan: &FramePlan) -> Result<(), HostError> {
        self.last_frame = Some(render_scalar_reference(plan).map_err(|_| {
            HostError::Render(kpui_render::RenderError::ExtensionFailed(
                "CPU scalar reference rejected the frame plan",
            ))
        })?);
        Ok(())
    }

    fn capabilities(&self) -> HostCapabilities {
        HostCapabilities {
            platform_events: true,
            text_shaping: false,
            frame_presentation: true,
        }
    }
}
