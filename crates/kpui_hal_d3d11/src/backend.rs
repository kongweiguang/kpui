// @author kongweiguang

//! `RenderBackend` orchestration, per-surface flip presentation, and non-blocking fence polling.

use crate::{BufferReservation, DeviceLossRecovery, RecoveryStep, StructuredBufferPool};
use kpui_platform::Deadline;
#[cfg(windows)]
use kpui_render::SubmissionLease;
use kpui_render::{
    FrameResources, GpuResourceLedger, PinnedResourceGuard, PreparedFrame, RenderBackend,
    RenderCapabilities, RenderError, SubmissionId,
};
use kpui_scene::FramePlan;
use kpui_types::SurfaceId;
use std::sync::Arc;
use std::time::Instant;

#[cfg(windows)]
mod native;
#[cfg(windows)]
use native::{SurfaceEntry, map_hresult};

#[cfg(windows)]
use std::collections::VecDeque;

#[cfg(windows)]
use crate::com::poll_event_query;

#[cfg(windows)]
#[derive(Debug)]
struct InFlight {
    id: SubmissionId,
    context: crate::com::ComPtr,
    query: crate::com::ComPtr,
    receipt: Option<SubmissionLease>,
    reservation: Option<BufferReservation>,
}

/// Native D3D11 backend with per-surface flip history and event-query fence retirement.
#[derive(Debug)]
pub struct D3D11Backend {
    ledger: Arc<GpuResourceLedger>,
    buffers: StructuredBufferPool,
    recovery: DeviceLossRecovery,
    started: Instant,
    next_submission: u64,
    completed_submission: SubmissionId,
    pending_plan: Option<FramePlan>,
    pending_reservation: Option<BufferReservation>,
    pending_guards: Vec<PinnedResourceGuard>,
    #[cfg(windows)]
    surfaces: Vec<SurfaceEntry>,
    #[cfg(windows)]
    in_flight: VecDeque<InFlight>,
}

impl Default for D3D11Backend {
    fn default() -> Self {
        Self::new()
    }
}

impl D3D11Backend {
    /// Creates an empty backend; device creation occurs when its first surface is attached.
    #[must_use]
    pub fn new() -> Self {
        let ledger = Arc::new(GpuResourceLedger::new());
        Self {
            buffers: StructuredBufferPool::new(Arc::clone(&ledger)),
            ledger,
            recovery: DeviceLossRecovery::default(),
            started: Instant::now(),
            next_submission: 1,
            completed_submission: SubmissionId(0),
            pending_plan: None,
            pending_reservation: None,
            pending_guards: Vec::new(),
            #[cfg(windows)]
            surfaces: Vec::new(),
            #[cfg(windows)]
            in_flight: VecDeque::new(),
        }
    }

    /// Returns the ledger required by `FrameResources` passed to `prepare`.
    #[must_use]
    pub fn ledger(&self) -> &GpuResourceLedger {
        &self.ledger
    }

    /// Clones the shared ledger owner so frame resources can outlive this borrow.
    #[must_use]
    pub fn shared_ledger(&self) -> Arc<GpuResourceLedger> {
        Arc::clone(&self.ledger)
    }

    /// Returns the next recovery timer deadline without waiting for it.
    #[must_use]
    pub const fn recovery_deadline(&self) -> Option<Deadline> {
        self.recovery.deadline()
    }

    #[cfg(all(test, windows))]
    pub(crate) fn in_flight_len(&self) -> usize {
        self.in_flight.len()
    }

    #[cfg(test)]
    pub(crate) fn active_buffer_bytes(&self) -> u64 {
        self.buffers.active_bytes()
    }

    #[cfg(test)]
    pub(crate) fn reserved_buffer_count(&self) -> usize {
        self.buffers.reserved_count()
    }

    #[cfg(test)]
    pub(crate) fn total_pinned_count(&self) -> u32 {
        self.buffers.total_pinned_count()
    }

    #[cfg(test)]
    pub(crate) const fn next_submission_id(&self) -> u64 {
        self.next_submission
    }

    /// Creates or replaces a premultiplied-alpha composition swapchain for one physical surface.
    pub fn attach_surface(
        &mut self,
        surface: SurfaceId,
        width: u32,
        height: u32,
    ) -> Result<(), RenderError> {
        #[cfg(windows)]
        {
            let entry = SurfaceEntry::create(surface, width, height, None).map_err(map_hresult)?;
            self.install_surface(entry);
            Ok(())
        }
        #[cfg(not(windows))]
        {
            let _ = (surface, width, height);
            Err(RenderError::ExtensionFailed(
                "D3D11 is only available on Windows",
            ))
        }
    }

    /// Creates a window-bound flip swapchain when a host does not use a `DComp` composition target.
    pub fn attach_window_surface(
        &mut self,
        surface: SurfaceId,
        hwnd: isize,
        width: u32,
        height: u32,
    ) -> Result<(), RenderError> {
        #[cfg(windows)]
        {
            let entry =
                SurfaceEntry::create(surface, width, height, Some(hwnd)).map_err(map_hresult)?;
            self.install_surface(entry);
            Ok(())
        }
        #[cfg(not(windows))]
        {
            let _ = (surface, hwnd, width, height);
            Err(RenderError::ExtensionFailed(
                "D3D11 is only available on Windows",
            ))
        }
    }

    /// Removes a surface and its independent `BufferAgeRing`.
    pub fn detach_surface(&mut self, surface: SurfaceId) -> bool {
        #[cfg(windows)]
        if let Some(index) = self.surfaces.iter().position(|entry| entry.id == surface) {
            self.surfaces.swap_remove(index);
            return true;
        }
        let _ = surface;
        false
    }

    fn current_time_ms(&self) -> u64 {
        u64::try_from(self.started.elapsed().as_millis()).unwrap_or(u64::MAX)
    }

    fn reservation_for(
        &mut self,
        plan: &FramePlan,
    ) -> Result<Option<BufferReservation>, RenderError> {
        let quad_bytes = plan
            .quads()
            .len()
            .checked_mul(48)
            .ok_or(RenderError::LedgerOverflow)?;
        let glyph_bytes = plan
            .glyph_instances()
            .len()
            .checked_mul(32)
            .ok_or(RenderError::LedgerOverflow)?;
        let sprite_bytes = plan
            .sprite_instances()
            .len()
            .checked_mul(48)
            .ok_or(RenderError::LedgerOverflow)?;
        let bytes = quad_bytes
            .checked_add(glyph_bytes)
            .and_then(|value| value.checked_add(sprite_bytes))
            .ok_or(RenderError::LedgerOverflow)?;
        if bytes == 0 {
            return Ok(None);
        }
        self.buffers.reserve(1, bytes).map(Some)
    }

    fn release_reservation(
        &mut self,
        reservation: Option<BufferReservation>,
    ) -> Result<(), RenderError> {
        if let Some(reservation) = reservation {
            self.buffers.release(reservation)?;
        }
        Ok(())
    }

    #[cfg(windows)]
    fn install_surface(&mut self, entry: SurfaceEntry) {
        if let Some(current) = self
            .surfaces
            .iter_mut()
            .find(|current| current.id == entry.id)
        {
            *current = entry;
        } else {
            self.surfaces.push(entry);
        }
    }

    #[cfg(windows)]
    fn begin_device_loss(&mut self, hresult: i32) -> Result<(), RenderError> {
        if self
            .recovery
            .device_lost(hresult, self.current_time_ms(), &self.ledger)
            .is_none()
        {
            return Ok(());
        }
        while let Some(submission) = self.in_flight.pop_front() {
            if let Some(receipt) = submission.receipt {
                self.buffers.complete_submission(receipt)?;
            }
            self.release_reservation(submission.reservation)?;
        }
        self.buffers
            .on_device_lost()
            .map_err(|_| RenderError::DeviceLost)?;
        for surface in &mut self.surfaces {
            surface.flip.on_surface_rebuild();
        }
        Ok(())
    }

    #[cfg(windows)]
    fn poll_native_fences(&mut self) -> Result<(), RenderError> {
        loop {
            let completion = {
                let Some(front) = self.in_flight.front() else {
                    break;
                };
                poll_event_query(&front.context, &front.query)
            };
            match completion {
                Ok(true) => {
                    let Some(completed) = self.in_flight.pop_front() else {
                        return Err(RenderError::ExtensionFailed("D3D11 fence queue changed"));
                    };
                    if let Some(receipt) = completed.receipt {
                        self.buffers.complete_submission(receipt)?;
                    }
                    self.release_reservation(completed.reservation)?;
                    self.completed_submission = completed.id;
                }
                Ok(false) => break,
                Err(hresult) => {
                    if hresult == crate::DXGI_ERROR_DEVICE_REMOVED
                        || hresult == crate::DXGI_ERROR_DEVICE_RESET
                    {
                        self.begin_device_loss(hresult)?;
                        return Err(RenderError::DeviceLost);
                    }
                    return Err(RenderError::ExtensionFailed("D3D11 event query failed"));
                }
            }
        }
        Ok(())
    }
}

impl RenderBackend for D3D11Backend {
    fn capabilities(&self) -> RenderCapabilities {
        #[cfg(windows)]
        let software = self.surfaces.iter().any(|surface| surface.target.is_warp());
        #[cfg(not(windows))]
        let software = false;
        RenderCapabilities::new(16_384)
            .with_supports_partial_present(true)
            .with_software_adapter(software)
    }

    fn prepare(
        &mut self,
        plan: &FramePlan,
        resources: &mut FrameResources<'_>,
    ) -> Result<PreparedFrame, RenderError> {
        if self.pending_plan.is_some() || resources.ledger().id() != self.ledger.id() {
            return Err(RenderError::ExtensionFailed(
                "D3D11 prepare state or ledger mismatch",
            ));
        }
        let op_count = plan
            .ops()
            .len()
            .checked_add(plan.draw_streams().len())
            .and_then(|count| u32::try_from(count).ok())
            .ok_or(RenderError::LedgerOverflow)?;
        let reservation = self.reservation_for(plan)?;
        if let Some(reservation) = reservation {
            match self.buffers.pin_guard(reservation) {
                Ok(guard) => self.pending_guards.push(guard),
                Err(error) => {
                    let _ = self.buffers.release(reservation);
                    return Err(error);
                }
            }
        }
        self.pending_plan = Some(plan.clone());
        self.pending_reservation = reservation;
        Ok(PreparedFrame::new(plan.revision(), op_count, 0))
    }

    fn submit(
        &mut self,
        frame: PreparedFrame,
        target: SurfaceId,
    ) -> Result<SubmissionId, RenderError> {
        let Some(plan) = self.pending_plan.take() else {
            return Err(RenderError::ExtensionFailed(
                "D3D11 submit has no prepared frame",
            ));
        };
        let reservation = self.pending_reservation.take();
        let guards = core::mem::take(&mut self.pending_guards);
        #[cfg(windows)]
        {
            drop(frame);
            self.submit_native(target, plan, reservation, guards)
        }
        #[cfg(not(windows))]
        {
            let _ = (frame, target, plan, guards);
            self.release_reservation(reservation)?;
            Err(RenderError::ExtensionFailed(
                "D3D11 is only available on Windows",
            ))
        }
    }

    fn poll_completed(&mut self) -> Result<SubmissionId, RenderError> {
        #[cfg(windows)]
        self.poll_native_fences()?;
        Ok(self.completed_submission)
    }

    fn recover(&mut self) -> Result<(), RenderError> {
        if !self.recovery.is_pending() {
            return Ok(());
        }
        let now = self.current_time_ms();
        if self
            .recovery
            .deadline()
            .is_some_and(|deadline| now < deadline.millis())
        {
            return Err(RenderError::DeviceLost);
        }
        #[cfg(windows)]
        {
            let rebuilt = self
                .surfaces
                .iter()
                .map(|surface| {
                    SurfaceEntry::create(surface.id, surface.width, surface.height, surface.hwnd)
                })
                .collect::<Result<Vec<_>, _>>();
            match rebuilt {
                Ok(surfaces) => {
                    self.surfaces = surfaces;
                    let _ = self.recovery.timer_fired(now, true);
                    Ok(())
                }
                Err(_) => {
                    if self.recovery.timer_fired(now, false) == RecoveryStep::Exhausted {
                        return Err(RenderError::DeviceLost);
                    }
                    Err(RenderError::DeviceLost)
                }
            }
        }
        #[cfg(not(windows))]
        {
            let _ = self.recovery.timer_fired(now, false);
            Err(RenderError::DeviceLost)
        }
    }
}
