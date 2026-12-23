// @author kongweiguang

//! Windows D3D11 frame submission adapter used by the native runtime host.

use kpui_hal_d3d11::D3D11Backend;
use kpui_render::{FrameResources, RenderBackend, RenderError};
use kpui_scene::FramePlan;
use kpui_types::{DevicePx, Size, SurfaceId};

use super::HostError;

const MAX_DEVICE_LOST_RETRIES: u8 = 5;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct DeviceRecoveryBudget {
    attempts: u8,
}

impl DeviceRecoveryBudget {
    /// Counts one failed due recovery attempt without allowing the counter to wrap.
    fn record_failure(&mut self) {
        self.attempts = self.attempts.saturating_add(1);
    }

    /// Reports whether another attempt fits inside the fixed retry budget.
    const fn retry_allowed(self) -> bool {
        self.attempts < MAX_DEVICE_LOST_RETRIES
    }

    /// Resets the budget only after a complete frame succeeds.
    fn reset(&mut self) {
        self.attempts = 0;
    }
}

/// Owns one D3D11 backend, its active surface viewport, and bounded recovery state.
#[derive(Debug)]
pub(crate) struct D3D11Presenter {
    backend: D3D11Backend,
    surface: SurfaceId,
    active_physical_viewport: (u32, u32),
    backing_allocation: (u32, u32),
    recovery_pending: bool,
    recovery_budget: DeviceRecoveryBudget,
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
        let (active_physical_viewport, backing_allocation) =
            match backend.attach_composition_surface(surface, window_handle, width, height) {
                Ok(extents) => extents,
                Err(RenderError::ExtensionFailed("DirectComposition unavailable")) => {
                    backend
                        .attach_window_surface(surface, window_handle, width, height)
                        .map_err(HostError::Render)?;
                    ((width, height), (width, height))
                }
                Err(error) => return Err(HostError::Render(error)),
            };
        Ok(Self {
            backend,
            surface,
            active_physical_viewport,
            backing_allocation,
            recovery_pending: false,
            recovery_budget: DeviceRecoveryBudget::default(),
        })
    }

    /// Rebuilds a resized surface after checking its active viewport against backing capacity.
    pub(crate) fn resize(
        &mut self,
        width: u32,
        height: u32,
        interactive_resize: bool,
    ) -> Result<(), HostError> {
        let (active_physical_viewport, backing_allocation) = self
            .backend
            .resize_surface(self.surface, width, height, interactive_resize)
            .map_err(HostError::Render)?;
        validate_active_within_backing(active_physical_viewport, backing_allocation)?;
        self.active_physical_viewport = active_physical_viewport;
        self.backing_allocation = backing_allocation;
        Ok(())
    }

    /// Prepares, submits, and polls one frame through the public render backend seam.
    pub(crate) fn present(&mut self, plan: &FramePlan) -> Result<(), HostError> {
        let frame_viewport = frame_physical_extent(plan.viewport())?;
        if frame_viewport != self.active_physical_viewport {
            self.resize(frame_viewport.0, frame_viewport.1, false)?;
        }
        validate_frame_viewport(
            frame_viewport,
            self.active_physical_viewport,
            self.backing_allocation,
        )?;
        let result = self.present_once(plan);
        match &result {
            Ok(()) => {
                self.recovery_pending = false;
                self.recovery_budget.reset();
            }
            Err(HostError::Render(RenderError::DeviceLost)) => {
                self.recovery_pending = true;
                self.recovery_budget.record_failure();
            }
            Err(_) => {}
        }
        result
    }

    /// Returns whether another non-blocking recovery timer may be scheduled.
    pub(crate) const fn recovery_retry_allowed(&self) -> bool {
        self.recovery_pending && self.recovery_budget.retry_allowed()
    }

    /// Performs one due backend recovery attempt before preparing another frame.
    fn present_once(&mut self, plan: &FramePlan) -> Result<(), HostError> {
        if self.recovery_pending {
            self.backend.recover().map_err(HostError::Render)?;
        }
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

/// Rejects any frame that does not match the active viewport or exceeds backing capacity.
fn validate_frame_viewport(
    frame: (u32, u32),
    active_physical_viewport: (u32, u32),
    backing_allocation: (u32, u32),
) -> Result<(), HostError> {
    validate_active_within_backing(active_physical_viewport, backing_allocation)?;
    if frame != active_physical_viewport {
        return Err(HostError::Render(RenderError::ExtensionFailed(
            "frame viewport does not match active physical viewport",
        )));
    }
    Ok(())
}

/// Validates the independent width and height bounds for an active viewport.
fn validate_active_within_backing(
    active_physical_viewport: (u32, u32),
    backing_allocation: (u32, u32),
) -> Result<(), HostError> {
    if active_physical_viewport.0 == 0
        || active_physical_viewport.1 == 0
        || backing_allocation.0 == 0
        || backing_allocation.1 == 0
        || active_physical_viewport.0 > backing_allocation.0
        || active_physical_viewport.1 > backing_allocation.1
    {
        return Err(HostError::Render(RenderError::ExtensionFailed(
            "active physical viewport exceeds backing allocation",
        )));
    }
    Ok(())
}

/// Converts the frame's integer physical viewport dimensions to checked native values.
fn frame_physical_extent(viewport: Size<DevicePx>) -> Result<(u32, u32), HostError> {
    fn dimension(value: DevicePx) -> Result<u32, HostError> {
        let dimension = u32::try_from(value.0).map_err(|_| {
            HostError::Render(RenderError::ExtensionFailed(
                "frame physical viewport is outside the supported range",
            ))
        })?;
        if dimension == 0 || dimension > 16_384 {
            return Err(HostError::Render(RenderError::ExtensionFailed(
                "frame physical viewport is outside the supported range",
            )));
        }
        Ok(dimension)
    }
    Ok((dimension(viewport.width)?, dimension(viewport.height)?))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Accepts an active viewport smaller than its backing allocation and rejects either overflow axis.
    #[test]
    fn active_physical_viewport_must_fit_backing_allocation() {
        assert!(validate_frame_viewport((1_200, 700), (1_200, 700), (1_536, 768)).is_ok());
        assert!(validate_frame_viewport((1_201, 700), (1_201, 700), (1_200, 768)).is_err());
        assert!(validate_frame_viewport((1_200, 769), (1_200, 769), (1_536, 768)).is_err());
        assert!(validate_frame_viewport((1_199, 700), (1_200, 700), (1_536, 768)).is_err());
    }

    /// Keeps the retry policy finite and allows a successful present to reset it.
    #[test]
    fn device_lost_retry_budget_is_bounded_and_restarts_after_success() {
        let mut budget = DeviceRecoveryBudget::default();
        for _ in 0..MAX_DEVICE_LOST_RETRIES {
            budget.record_failure();
            assert!(budget.attempts <= MAX_DEVICE_LOST_RETRIES);
        }
        assert!(!budget.retry_allowed());
        budget.reset();
        assert_eq!(budget, DeviceRecoveryBudget::default());
        assert!(budget.retry_allowed());
    }
}
