// @author kongweiguang

//! `RenderBackend` orchestration, per-surface flip presentation, and non-blocking fence polling.

use crate::{BufferReservation, DeviceLossRecovery, RecoveryStep, StructuredBufferPool};
use kpui_platform::Deadline;
#[cfg(windows)]
use kpui_render::SubmissionLease;
use kpui_render::{
    FrameResources, GpuResourceLedger, PreparationPool, PreparedFrame, RenderBackend,
    RenderCapabilities, RenderError, SubmissionId,
};
use kpui_scene::FramePlan;
use kpui_types::SurfaceId;
use std::sync::Arc;
use std::time::Instant;

#[cfg(windows)]
mod native;
mod preparation;

use std::collections::VecDeque;

#[cfg(windows)]
use crate::com::poll_event_query;
#[cfg(windows)]
use native::{SurfaceEntry, map_hresult};

#[cfg(windows)]
#[derive(Debug)]
struct InFlight {
    id: SubmissionId,
    context: crate::com::ComPtr,
    query: crate::com::ComPtr,
    receipt: Option<SubmissionLease>,
    reservation: Option<BufferReservation>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum FenceHeadState {
    Empty,
    Pending,
    Complete,
    Failed(i32),
}

fn query_fence_head<T>(
    queue: &VecDeque<T>,
    query: impl FnOnce(&T) -> Result<bool, i32>,
) -> FenceHeadState {
    let Some(head) = queue.front() else {
        return FenceHeadState::Empty;
    };
    match query(head) {
        Ok(true) => FenceHeadState::Complete,
        Ok(false) => FenceHeadState::Pending,
        Err(error) => FenceHeadState::Failed(error),
    }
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
    preparation: Arc<PreparationPool>,
    configuration_revision: u64,
    fence_query_failed: bool,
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
            preparation: PreparationPool::new(3),
            configuration_revision: 0,
            fence_query_failed: false,
            #[cfg(windows)]
            surfaces: Vec::new(),
            #[cfg(windows)]
            in_flight: VecDeque::with_capacity(64),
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
            self.install_surface(entry)?;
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
            self.install_surface(entry)?;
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
    fn install_surface(&mut self, mut entry: SurfaceEntry) -> Result<(), RenderError> {
        let Some(next_revision) = self.configuration_revision.checked_add(1) else {
            return Err(RenderError::LedgerOverflow);
        };
        entry.configuration_revision = next_revision;
        if let Some(current) = self
            .surfaces
            .iter_mut()
            .find(|current| current.id == entry.id)
        {
            *current = entry;
        } else {
            self.surfaces.push(entry);
        }
        self.configuration_revision = next_revision;
        Ok(())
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
            self.completed_submission = submission.id;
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
        if self.fence_query_failed {
            return Err(RenderError::ExtensionFailed(
                "D3D11 fence query is in controlled teardown",
            ));
        }
        loop {
            let completion = query_fence_head(&self.in_flight, |front| {
                poll_event_query(&front.context, &front.query)
            });
            match completion {
                FenceHeadState::Complete => {
                    let expected = self.completed_submission.0.checked_add(1);
                    let Some(front) = self.in_flight.front() else {
                        self.fence_query_failed = true;
                        return Err(RenderError::ExtensionFailed("D3D11 fence queue changed"));
                    };
                    if expected != Some(front.id.0) {
                        self.fence_query_failed = true;
                        return Err(RenderError::ExtensionFailed(
                            "D3D11 fence completion is not contiguous",
                        ));
                    }
                    let Some(completed) = self.in_flight.pop_front() else {
                        self.fence_query_failed = true;
                        return Err(RenderError::ExtensionFailed("D3D11 fence queue changed"));
                    };
                    if let Some(receipt) = completed.receipt {
                        self.buffers.complete_submission(receipt)?;
                    }
                    self.release_reservation(completed.reservation)?;
                    self.completed_submission = completed.id;
                }
                FenceHeadState::Pending | FenceHeadState::Empty => break,
                FenceHeadState::Failed(hresult) => {
                    if hresult == crate::DXGI_ERROR_DEVICE_REMOVED
                        || hresult == crate::DXGI_ERROR_DEVICE_RESET
                    {
                        self.begin_device_loss(hresult)?;
                        return Err(RenderError::DeviceLost);
                    }
                    self.fence_query_failed = true;
                    return Err(RenderError::ExtensionFailed(
                        "D3D11 event query failed; submission ownership retained",
                    ));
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
        self.prepare_internal(plan, resources, None)
    }

    fn submit(
        &mut self,
        mut frame: PreparedFrame,
        target: SurfaceId,
    ) -> Result<SubmissionId, RenderError> {
        if frame.backend_id() != Some(self.preparation.backend_id()) {
            return Err(RenderError::ExtensionFailed(
                "prepared frame belongs to another backend",
            ));
        }
        let target_stamp = self.stamp_for_submit(target)?;
        frame.validate_for(self.preparation.backend_id(), target_stamp)?;
        if self.fence_query_failed {
            return Err(RenderError::ExtensionFailed(
                "D3D11 backend is in controlled teardown",
            ));
        }
        let mut guards = frame.take_pinned_guards();
        let result = frame.with_plan(|plan| {
            let reservation = self.reservation_for(plan)?;
            if let Some(reservation) = reservation {
                match self.buffers.pin_guard(reservation) {
                    Ok(guard) => guards.push(guard),
                    Err(error) => {
                        let _ = self.release_reservation(Some(reservation));
                        return Err(error);
                    }
                }
            }
            #[cfg(windows)]
            {
                self.submit_native(target, plan, reservation, guards)
            }
            #[cfg(not(windows))]
            {
                let _ = guards;
                self.release_reservation(reservation)?;
                Err(RenderError::ExtensionFailed(
                    "D3D11 is only available on Windows",
                ))
            }
        })?;
        drop(frame);
        result
    }

    fn poll_completed(&mut self) -> Result<SubmissionId, RenderError> {
        #[cfg(windows)]
        self.poll_native_fences()?;
        Ok(self.completed_submission)
    }

    fn recover(&mut self) -> Result<(), RenderError> {
        if self.fence_query_failed {
            return Err(RenderError::ExtensionFailed(
                "D3D11 backend is in controlled teardown",
            ));
        }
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

#[cfg(test)]
mod tests;
