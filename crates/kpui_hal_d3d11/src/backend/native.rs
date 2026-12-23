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
    pub(super) configuration_revision: u64,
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
            configuration_revision: 0,
            target,
            flip,
        })
    }
}

struct PreflightFrame {
    query: crate::com::ComPtr,
    buffer_index: u32,
    backbuffer: crate::com::ComPtr,
    damage: kpui_scene::DamageSet,
    context: crate::com::ComPtr,
}

impl D3D11Backend {
    /// Registers submission guards before issuing GPU work and fences every post-registration exit.
    pub(super) fn submit_native(
        &mut self,
        target: SurfaceId,
        plan: &FramePlan,
        reservation: Option<BufferReservation>,
        guards: Vec<PinnedResourceGuard>,
    ) -> Result<SubmissionId, RenderError> {
        let (id, next_id, surface_index) = match self.validate_submit_target(target, plan) {
            Ok(validated) => validated,
            Err(error) => {
                let _ = self.release_reservation(reservation);
                return Err(error);
            }
        };
        let preflight = match self.preflight_surface(surface_index, plan) {
            Ok(ready) => ready,
            Err(error) => {
                let _ = self.release_reservation(reservation);
                if error == RenderError::DeviceLost {
                    self.begin_device_loss(crate::DXGI_ERROR_DEVICE_REMOVED)?;
                }
                return Err(error);
            }
        };
        let receipt = match register_guards(id, guards) {
            Ok(receipt) => receipt,
            Err(error) => {
                let _ = self.release_reservation(reservation);
                return Err(error);
            }
        };
        self.next_submission = next_id;
        self.execute_fenced_submit(surface_index, id, plan, preflight, receipt, reservation)
    }

    fn validate_submit_target(
        &mut self,
        target: SurfaceId,
        plan: &FramePlan,
    ) -> Result<(SubmissionId, u64, usize), RenderError> {
        let id = SubmissionId(self.next_submission);
        let next_id = self
            .next_submission
            .checked_add(1)
            .ok_or(RenderError::LedgerOverflow)?;
        let surface_index = self
            .surfaces
            .iter()
            .position(|surface| surface.id == target)
            .ok_or(RenderError::ExtensionFailed("unknown D3D11 surface"))?;
        if self.surfaces[surface_index].width != plan.viewport().width.0 as u32
            || self.surfaces[surface_index].height != plan.viewport().height.0 as u32
        {
            return Err(RenderError::ExtensionFailed(
                "frame viewport does not match D3D11 surface",
            ));
        }
        // Pre-reserve queue storage before GPU submission so post-command ownership push cannot fail.
        self.in_flight
            .try_reserve(1)
            .map_err(|_| RenderError::LedgerOverflow)?;
        Ok((id, next_id, surface_index))
    }

    fn preflight_surface(
        &mut self,
        surface_index: usize,
        plan: &FramePlan,
    ) -> Result<PreflightFrame, RenderError> {
        let surface = &mut self.surfaces[surface_index];
        let query =
            create_event_query(&surface.target.native_device().device).map_err(map_hresult)?;
        let (buffer_index, backbuffer) = surface.flip.current_backbuffer().map_err(map_hresult)?;
        let age = surface.flip.buffer_age(buffer_index);
        let damage = surface.flip.damage_for_present(age, plan.damage());
        let context = surface.target.native_device().context.duplicate();
        Ok(PreflightFrame {
            query,
            buffer_index,
            backbuffer,
            damage,
            context,
        })
    }

    /// Executes draw/copy/present after guard registration and retires ownership conservatively on any error.
    fn execute_fenced_submit(
        &mut self,
        surface_index: usize,
        id: SubmissionId,
        plan: &FramePlan,
        preflight: PreflightFrame,
        receipt: Option<SubmissionLease>,
        reservation: Option<BufferReservation>,
    ) -> Result<SubmissionId, RenderError> {
        let draw_result = {
            let surface = &mut self.surfaces[surface_index];
            surface
                .target
                .render_damage_only(plan, preflight.damage.clone())
                .and_then(|()| {
                    surface
                        .target
                        .copy_damage_to(&preflight.backbuffer, &preflight.damage)
                })
        };
        if let Err(error) = draw_result {
            self.surfaces[surface_index].flip.on_surface_rebuild();
            if error != RenderError::DeviceLost {
                end_event_query(&preflight.context, &preflight.query);
            }
            self.in_flight.push_back(super::InFlight {
                id,
                context: preflight.context,
                query: preflight.query,
                receipt,
                reservation,
            });
            if error == RenderError::DeviceLost {
                self.begin_device_loss(crate::DXGI_ERROR_DEVICE_REMOVED)?;
            }
            return Err(error);
        }
        end_event_query(&preflight.context, &preflight.query);
        let outcome = self.surfaces[surface_index].flip.present_damage(
            preflight.buffer_index,
            &preflight.damage,
            plan.damage(),
            || {},
        );
        self.in_flight.push_back(super::InFlight {
            id,
            context: preflight.context,
            query: preflight.query,
            receipt,
            reservation,
        });
        match outcome {
            crate::PresentOutcome::Presented | crate::PresentOutcome::Occluded => Ok(id),
            crate::PresentOutcome::Failed(_) => {
                self.surfaces[surface_index].flip.on_surface_rebuild();
                Err(RenderError::ExtensionFailed("DXGI Present1 failed"))
            }
            crate::PresentOutcome::DeviceLost => {
                self.begin_device_loss(crate::DXGI_ERROR_DEVICE_REMOVED)?;
                Err(RenderError::DeviceLost)
            }
        }
    }
}

/// Registers frame leases strictly before the first GPU command so failed registration emits zero work.
fn register_guards(
    id: SubmissionId,
    guards: Vec<PinnedResourceGuard>,
) -> Result<Option<SubmissionLease>, RenderError> {
    if guards.is_empty() {
        return Ok(None);
    }
    let receipt = SubmissionLease::new(id, guards);
    if !receipt.is_registered() {
        return Err(RenderError::ExtensionFailed(
            "D3D11 frame lease registration failed",
        ));
    }
    Ok(Some(receipt))
}

/// Converts HRESULTs to stable render errors without exposing localized D3D compiler strings.
pub(super) fn map_hresult(hresult: i32) -> RenderError {
    if hresult == crate::DXGI_ERROR_DEVICE_REMOVED || hresult == crate::DXGI_ERROR_DEVICE_RESET {
        RenderError::DeviceLost
    } else {
        RenderError::ExtensionFailed("D3D11 native operation failed")
    }
}
