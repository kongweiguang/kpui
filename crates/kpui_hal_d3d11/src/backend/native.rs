// @author kongweiguang

//! Native D3D11 surface creation and prepared-frame submission.

use super::D3D11Backend;
use crate::com::{create_event_query, end_event_query};
use crate::{BufferReservation, D3D11FlipSurface, D3D11HeadlessTarget};
use kpui_render::{PinnedResourceGuard, RenderError, SubmissionId, SubmissionLease};
use kpui_scene::FramePlan;
use kpui_types::SurfaceId;

/// One logical surface's device, offscreen target, and independent flip history.
#[derive(Debug)]
pub(super) struct SurfaceEntry {
    pub(super) id: SurfaceId,
    pub(super) width: u32,
    pub(super) height: u32,
    pub(super) hwnd: Option<isize>,
    pub(super) target: D3D11HeadlessTarget,
    pub(super) flip: D3D11FlipSurface,
}

impl SurfaceEntry {
    /// Creates one hardware-first surface and keeps WARP fallback on the same device.
    pub(super) fn create(
        id: SurfaceId,
        width: u32,
        height: u32,
        hwnd: Option<isize>,
    ) -> Result<Self, i32> {
        let target = D3D11HeadlessTarget::new_hardware(width, height)
            .map_err(|_| crate::DXGI_ERROR_DEVICE_REMOVED)?;
        let flip = match hwnd {
            Some(hwnd) => D3D11FlipSurface::new_for_window(
                target.native_device(),
                hwnd as *mut core::ffi::c_void,
                width,
                height,
            )?,
            None => D3D11FlipSurface::new(target.native_device(), width, height)?,
        };
        Ok(Self {
            id,
            width,
            height,
            hwnd,
            target,
            flip,
        })
    }
}

impl D3D11Backend {
    /// Renders, copies into the flip buffer, presents, and registers its event-query fence.
    pub(super) fn submit_native(
        &mut self,
        target: SurfaceId,
        plan: FramePlan,
        reservation: Option<BufferReservation>,
        guards: Vec<PinnedResourceGuard>,
    ) -> Result<SubmissionId, RenderError> {
        let id = SubmissionId(self.next_submission);
        self.next_submission = self
            .next_submission
            .checked_add(1)
            .ok_or(RenderError::LedgerOverflow)?;
        let result = (|| {
            let surface = self
                .surfaces
                .iter_mut()
                .find(|surface| surface.id == target)
                .ok_or(RenderError::ExtensionFailed("unknown D3D11 surface"))?;
            if surface.width != plan.viewport().width.0 as u32
                || surface.height != plan.viewport().height.0 as u32
            {
                return Err(RenderError::ExtensionFailed(
                    "frame viewport does not match D3D11 surface",
                ));
            }
            let query =
                create_event_query(&surface.target.native_device().device).map_err(map_hresult)?;
            let (buffer_index, backbuffer) =
                surface.flip.current_backbuffer().map_err(map_hresult)?;
            let age = surface.flip.buffer_age(buffer_index);
            let damage = surface.flip.damage_for_present(age, plan.damage());
            surface.target.render_damage_only(&plan, damage.clone())?;
            surface.target.copy_damage_to(&backbuffer, &damage)?;
            end_event_query(&surface.target.native_device().context, &query);
            let outcome = surface
                .flip
                .present_damage(buffer_index, &damage, plan.damage(), || {});
            let context = surface.target.native_device().context.duplicate();
            if outcome == crate::PresentOutcome::DeviceLost {
                Err(RenderError::DeviceLost)
            } else {
                Ok((query, context, outcome))
            }
        })();
        let (query, context, outcome) = match result {
            Ok(value) => value,
            Err(error) => {
                let _ = self.release_reservation(reservation);
                if error == RenderError::DeviceLost {
                    self.begin_device_loss(crate::DXGI_ERROR_DEVICE_REMOVED)?;
                }
                return Err(error);
            }
        };
        let receipt = if guards.is_empty() {
            None
        } else {
            let receipt = SubmissionLease::new(id, guards);
            if !receipt.is_registered() {
                let _ = self.release_reservation(reservation);
                return Err(RenderError::ExtensionFailed(
                    "D3D11 frame lease registration failed",
                ));
            }
            Some(receipt)
        };
        self.in_flight.push_back(super::InFlight {
            id,
            context,
            query,
            receipt,
            reservation,
        });
        match outcome {
            crate::PresentOutcome::Presented | crate::PresentOutcome::Occluded => Ok(id),
            crate::PresentOutcome::Failed(_) => {
                Err(RenderError::ExtensionFailed("DXGI Present1 failed"))
            }
            crate::PresentOutcome::DeviceLost => Err(RenderError::DeviceLost),
        }
    }
}

/// Converts HRESULTs to stable render errors without exposing localized D3D compiler strings.
pub(super) fn map_hresult(hresult: i32) -> RenderError {
    if hresult == crate::DXGI_ERROR_DEVICE_REMOVED || hresult == crate::DXGI_ERROR_DEVICE_RESET {
        RenderError::DeviceLost
    } else {
        RenderError::ExtensionFailed("D3D11 native operation failed")
    }
}
