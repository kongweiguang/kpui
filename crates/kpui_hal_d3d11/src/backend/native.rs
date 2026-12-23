// @author kongweiguang

//! Native D3D11 surface creation and prepared-frame submission.

use super::D3D11Backend;
use crate::com::{create_event_query, end_event_query};
use crate::{BufferReservation, D3D11FlipSurface, D3D11HeadlessTarget};
use kpui_platform::PlatformError;
use kpui_platform_windows::{DCompContent, DCompSurface};
use kpui_render::{PinnedResourceGuard, RenderError, SubmissionId, SubmissionLease};
use kpui_scene::FramePlan;
use kpui_types::{DevicePx, Size, SurfaceId};

/// Physical active and backing extents returned from one surface operation.
type SurfaceExtents = ((u32, u32), (u32, u32));
/// Surface extents and whether GPU buffers were recreated during a resize.
type CompositionResize = (SurfaceExtents, bool);

/// One logical surface's device, offscreen target, and independent flip history.
#[derive(Debug)]
pub(super) struct SurfaceEntry {
    pub(super) id: SurfaceId,
    pub(super) width: u32,
    pub(super) height: u32,
    pub(super) active_width: u32,
    pub(super) active_height: u32,
    pub(super) hwnd: Option<isize>,
    pub(super) configuration_revision: u64,
    pub(super) target: D3D11HeadlessTarget,
    pub(super) flip: D3D11FlipSurface,
    pub(super) dcomp: Option<DCompSurface>,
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
            active_width: width,
            active_height: height,
            hwnd,
            configuration_revision: 0,
            target,
            flip,
            dcomp: None,
        })
    }

    /// Creates one stepped composition surface and binds its flip swapchain to a `DComp` Visual.
    pub(super) fn create_composition(
        id: SurfaceId,
        hwnd: isize,
        width: u32,
        height: u32,
    ) -> Result<Self, RenderError> {
        let mut dcomp = DCompSurface::new(hwnd, width, height).map_err(map_dcomp_error)?;
        let (active_width, active_height) = dimensions(dcomp.active_physical_viewport())?;
        let (backing_width, backing_height) = dimensions(dcomp.backing_allocation())?;
        let target = D3D11HeadlessTarget::new_hardware(backing_width, backing_height)?;
        let flip = D3D11FlipSurface::new(target.native_device(), backing_width, backing_height)
            .map_err(map_hresult)?;
        set_dcomp_content(&mut dcomp, &flip)?;
        dcomp
            .set_clip_rect(Size::new(
                DevicePx(active_width as i32),
                DevicePx(active_height as i32),
            ))
            .map_err(map_dcomp_operation)?;
        dcomp.commit().map_err(map_dcomp_operation)?;
        Ok(Self {
            id,
            width: backing_width,
            height: backing_height,
            active_width,
            active_height,
            hwnd: Some(hwnd),
            configuration_revision: 0,
            target,
            flip,
            dcomp: Some(dcomp),
        })
    }

    /// Resizes a composition surface and reallocates GPU resources only when stepped backing changes.
    pub(super) fn resize_composition(
        &mut self,
        width: u32,
        height: u32,
        interactive_resize: bool,
    ) -> Result<CompositionResize, RenderError> {
        let dcomp = self.dcomp.as_mut().ok_or(RenderError::ExtensionFailed(
            "D3D11 surface has no DirectComposition Visual",
        ))?;
        let allocation_changed = dcomp
            .resize(width, height, interactive_resize)
            .map_err(map_dcomp_operation)?;
        let active = dimensions(dcomp.active_physical_viewport())?;
        let backing = dimensions(dcomp.backing_allocation())?;
        let rebuild_resources = allocation_changed || backing != (self.width, self.height);
        self.active_width = active.0;
        self.active_height = active.1;
        if rebuild_resources {
            let target = D3D11HeadlessTarget::new_hardware(backing.0, backing.1)?;
            let flip = D3D11FlipSurface::new(target.native_device(), backing.0, backing.1)
                .map_err(map_hresult)?;
            set_dcomp_content(dcomp, &flip)?;
            self.width = backing.0;
            self.height = backing.1;
            self.target = target;
            self.flip = flip;
        }
        dcomp
            .set_clip_rect(Size::new(
                DevicePx(active.0 as i32),
                DevicePx(active.1 as i32),
            ))
            .map_err(map_dcomp_operation)?;
        dcomp.commit().map_err(map_dcomp_operation)?;
        Ok(((active, backing), rebuild_resources))
    }

    /// Recreates the device-bound resources while keeping the HWND's composition root alive.
    pub(super) fn rebuild_after_device_loss(&mut self) -> Result<(), RenderError> {
        let Some(dcomp) = self.dcomp.as_mut() else {
            let mut replacement =
                Self::create(self.id, self.width, self.height, self.hwnd).map_err(map_hresult)?;
            replacement.configuration_revision = self.configuration_revision;
            *self = replacement;
            return Ok(());
        };
        let target = D3D11HeadlessTarget::new_hardware(self.width, self.height)?;
        let flip = D3D11FlipSurface::new(target.native_device(), self.width, self.height)
            .map_err(map_hresult)?;
        set_dcomp_content(dcomp, &flip)?;
        dcomp
            .set_clip_rect(Size::new(
                DevicePx(self.active_width as i32),
                DevicePx(self.active_height as i32),
            ))
            .map_err(map_dcomp_operation)?;
        self.target = target;
        self.flip = flip;
        dcomp.commit().map_err(map_dcomp_operation)
    }
}

/// Retains the live composition swapchain in a safe platform owner.
#[allow(
    unsafe_code,
    reason = "This helper bridges the HAL-owned live IDXGISwapChain COM reference into DComp"
)]
fn set_dcomp_content(dcomp: &mut DCompSurface, flip: &D3D11FlipSurface) -> Result<(), RenderError> {
    // SAFETY: `flip` owns a live composition-compatible IDXGISwapChain COM reference; the constructor AddRefs it before this borrow ends.
    let content = unsafe { DCompContent::from_raw_borrowed(flip.raw_swap_chain()) }
        .map_err(|_| RenderError::ExtensionFailed("DirectComposition SetContent failed"))?;
    dcomp
        .set_content(Some(content))
        .map_err(map_dcomp_operation)
}

/// Converts a platform composition error to the stable renderer error boundary.
fn map_dcomp_error(error: PlatformError) -> RenderError {
    match error {
        PlatformError::BackendFailure("DCompositionCreateDevice failed") => {
            RenderError::ExtensionFailed("DirectComposition unavailable")
        }
        _ => RenderError::ExtensionFailed("DirectComposition surface initialization failed"),
    }
}

/// Converts a fallible Visual operation to a stable renderer error.
pub(super) fn map_dcomp_operation(_error: PlatformError) -> RenderError {
    RenderError::ExtensionFailed("DirectComposition Visual operation failed")
}

/// Converts validated device-pixel dimensions to native allocation sizes.
fn dimensions(size: Size<DevicePx>) -> Result<(u32, u32), RenderError> {
    let width = u32::try_from(size.width.0).map_err(|_| {
        RenderError::ExtensionFailed("DirectComposition returned a negative viewport width")
    })?;
    let height = u32::try_from(size.height.0).map_err(|_| {
        RenderError::ExtensionFailed("DirectComposition returned a negative viewport height")
    })?;
    Ok((width, height))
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
        let surface = &self.surfaces[surface_index];
        let frame_width = u32::try_from(plan.viewport().width.0)
            .map_err(|_| RenderError::ExtensionFailed("invalid frame viewport width"))?;
        let frame_height = u32::try_from(plan.viewport().height.0)
            .map_err(|_| RenderError::ExtensionFailed("invalid frame viewport height"))?;
        if frame_width != surface.active_width
            || frame_height != surface.active_height
            || surface.active_width > surface.width
            || surface.active_height > surface.height
        {
            return Err(RenderError::ExtensionFailed(
                "frame viewport must match the active viewport within the backing allocation",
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

    /// Rebuilds a composition Visual before any new GPU commands are issued.
    fn rebuild_dcomp_visual_if_required(surface: &mut SurfaceEntry) -> Result<(), RenderError> {
        let rebuild_required = surface.dcomp.as_ref().is_some_and(|dcomp| {
            dcomp.visual_rebuild_required() || surface.flip.visual_rebuild_required()
        });
        if rebuild_required && let Some(dcomp) = surface.dcomp.as_mut() {
            dcomp.rebuild_visual().map_err(|_| {
                RenderError::ExtensionFailed("DirectComposition Visual rebuild failed")
            })?;
            surface.flip.mark_visual_rebuilt();
        }
        Ok(())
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
        Self::rebuild_dcomp_visual_if_required(&mut self.surfaces[surface_index])?;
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
        let outcome = {
            let surface = &mut self.surfaces[surface_index];
            let SurfaceEntry { flip, dcomp, .. } = surface;
            if let Some(dcomp) = dcomp.as_mut() {
                flip.present_damage_fallible(
                    preflight.buffer_index,
                    &preflight.damage,
                    plan.damage(),
                    || dcomp.commit(),
                )
            } else {
                flip.present_damage(
                    preflight.buffer_index,
                    &preflight.damage,
                    plan.damage(),
                    || {},
                )
            }
        };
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
