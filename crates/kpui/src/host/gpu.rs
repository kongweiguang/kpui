// @author kongweiguang

//! Windows D3D11 frame submission adapter used by the native runtime host.

use kpui_hal_d3d11::D3D11Backend;
use kpui_render::{FrameResources, RenderBackend};
use kpui_scene::FramePlan;
use kpui_types::SurfaceId;

use super::HostError;

/// Owns one D3D11 backend and its generation-checked native surface id.
#[derive(Debug)]
pub(crate) struct D3D11Presenter {
    backend: D3D11Backend,
    surface: SurfaceId,
}

impl D3D11Presenter {
    /// Attaches a D3D11 swap chain to the supplied native window handle.
    pub(crate) fn new(
        surface: SurfaceId,
        window_handle: isize,
        width: u32,
        height: u32,
    ) -> Result<Self, HostError> {
        let mut backend = D3D11Backend::new();
        backend
            .attach_window_surface(surface, window_handle, width, height)
            .map_err(HostError::Render)?;
        Ok(Self { backend, surface })
    }

    /// Prepares, submits, and polls one frame through the public render backend seam.
    pub(crate) fn present(&mut self, plan: &FramePlan) -> Result<(), HostError> {
        let ledger = self.backend.shared_ledger();
        let mut resources = FrameResources::new(&ledger);
        let prepared = self
            .backend
            .prepare(plan, &mut resources)
            .map_err(HostError::Render)?;
        let submit_result = self.backend.submit(prepared, self.surface);
        if let Err(submit_error) = submit_result {
            // Poll even after a failed submit so fenced partial-execution leases still retire.
            let _ = self.backend.poll_completed();
            return Err(HostError::Render(submit_error));
        }
        self.backend.poll_completed().map_err(HostError::Render)?;
        Ok(())
    }
}
