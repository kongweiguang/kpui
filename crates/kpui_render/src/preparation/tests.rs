// @author kongweiguang

//! Prepared token, pool reuse, and mock submission lifecycle tests.

use super::*;
use crate::{FrameResources, GpuResourceLedger};
use kpui_types::{Color, DevicePx, Size};

fn target(surface: SurfaceId, configuration_revision: u64) -> TargetStamp {
    TargetStamp::new(
        surface,
        configuration_revision,
        crate::DeviceGeneration::INITIAL,
    )
}

fn frame_plan(revision: u64) -> FramePlan {
    FramePlan::new(
        Size::new(DevicePx(32), DevicePx(16)),
        Color::BLACK,
        Revision(revision),
    )
}

/// Dropping a prepared frame releases its exact slot and all frame pins immediately.
#[test]
fn dropping_unsubmitted_frame_releases_slot_and_pins() {
    let ledger = GpuResourceLedger::new();
    let lease = ledger.allocate(64).unwrap();
    let resource_id = lease.id();
    let mut resources = FrameResources::new(&ledger);
    resources.pin_lease(&lease).unwrap();
    let pool = PreparationPool::new(1);
    let stamp = target(SurfaceId::from_raw(1u64 << 32), 4);
    let prepared = pool
        .prepare(&frame_plan(1), stamp, 0, resources.into_pinned_guards())
        .unwrap();
    assert_eq!(pool.active_slots(), 1);
    assert_eq!(ledger.pin_count(resource_id), 1);
    drop(prepared);
    assert_eq!(pool.active_slots(), 0);
    assert_eq!(ledger.pin_count(resource_id), 0);
}

/// A warmed reusable plan slot has no further high-water growth across repeated token cycles.
#[test]
fn warmed_thousand_iteration_plan_slot_reuses_storage() {
    let pool = PreparationPool::new(1);
    let mut plan = frame_plan(0).with_quads(vec![kpui_scene::QuadInstance::solid_rect(
        [0.0, 0.0, 10.0, 10.0],
        Color::WHITE,
    )]);
    let stamp = target(SurfaceId::from_raw(1u64 << 32), 1);
    for _ in 0..1_000 {
        plan.advance_revision_in_place();
        let prepared = pool.prepare(&plan, stamp, 0, Vec::new()).unwrap();
        let token = prepared.prepared_token().unwrap();
        assert_eq!(pool.staged_upload_len(token).unwrap(), 48);
        prepared
            .with_plan(|stored| assert_eq!(stored.revision(), plan.revision()))
            .unwrap();
        drop(prepared);
    }
    assert_eq!(pool.active_slots(), 0);
    assert_eq!(pool.buffer_growth_count(), 1);
}

/// Foreign ownership and target drift reject before any slot or backend state is consumed.
#[test]
fn foreign_owner_and_target_stamp_drift_reclaim_the_original_slot() {
    let pool_a = PreparationPool::new(1);
    let pool_b = PreparationPool::new(1);
    let stamp = target(SurfaceId::from_raw(1u64 << 32), 3);
    let prepared = pool_a
        .prepare(&frame_plan(1), stamp, 0, Vec::new())
        .unwrap();
    assert!(prepared.validate_for(pool_b.backend_id(), stamp).is_err());
    assert_eq!(pool_b.active_slots(), 0);
    drop(prepared);
    assert_eq!(pool_a.active_slots(), 0);

    let prepared = pool_a
        .prepare(&frame_plan(2), stamp, 0, Vec::new())
        .unwrap();
    let drifted_config = target(stamp.surface(), 4);
    assert!(
        prepared
            .validate_for(pool_a.backend_id(), drifted_config)
            .is_err()
    );
    let drifted_device = TargetStamp::new(stamp.surface(), 3, crate::DeviceGeneration(2));
    assert!(
        prepared
            .validate_for(pool_a.backend_id(), drifted_device)
            .is_err()
    );
    drop(prepared);
    assert_eq!(pool_a.active_slots(), 0);
}

#[derive(Debug)]
struct MockBackend {
    pool: Arc<PreparationPool>,
    surface: SurfaceId,
    target_stamp: TargetStamp,
    next_submission: u64,
    completed: SubmissionId,
    pending: std::collections::VecDeque<SubmissionId>,
}

impl crate::RenderBackend for MockBackend {
    fn capabilities(&self) -> crate::RenderCapabilities {
        crate::RenderCapabilities::default()
    }

    fn prepare(
        &mut self,
        plan: &FramePlan,
        resources: &mut FrameResources<'_>,
    ) -> Result<PreparedFrame, RenderError> {
        let count = plan
            .ops()
            .len()
            .checked_add(plan.draw_streams().len())
            .and_then(|value| u32::try_from(value).ok())
            .ok_or(RenderError::LedgerOverflow)?;
        resources.into_prepared_frame_with_pool(&self.pool, plan, self.target_stamp, count)
    }

    fn submit(
        &mut self,
        frame: PreparedFrame,
        target: SurfaceId,
    ) -> Result<SubmissionId, RenderError> {
        if target != self.surface {
            return Err(RenderError::ExtensionFailed("mock surface changed"));
        }
        frame.validate_for(self.pool.backend_id(), self.target_stamp)?;
        frame.with_plan(|_| ())?;
        let id = SubmissionId(self.next_submission);
        self.next_submission = self
            .next_submission
            .checked_add(1)
            .ok_or(RenderError::LedgerOverflow)?;
        self.pending.push_back(id);
        Ok(id)
    }

    fn poll_completed(&mut self) -> Result<SubmissionId, RenderError> {
        let Some(id) = self.pending.pop_front() else {
            return Err(RenderError::ExtensionFailed("mock queue is empty"));
        };
        self.completed = id;
        Ok(id)
    }

    fn recover(&mut self) -> Result<(), RenderError> {
        Ok(())
    }
}

/// Runs a warmed prepare-submit-poll cycle and checks reusable frame buffers stop growing.
#[test]
fn warmed_thousand_iteration_prepare_submit_poll_cycle_has_no_buffer_growth() {
    use crate::RenderBackend;

    let ledger = GpuResourceLedger::new();
    let surface = SurfaceId::from_raw(1u64 << 32);
    let pool = PreparationPool::new(1);
    let mut backend = MockBackend {
        pool: Arc::clone(&pool),
        surface,
        target_stamp: target(surface, 1),
        next_submission: 1,
        completed: SubmissionId(0),
        pending: std::collections::VecDeque::with_capacity(2),
    };
    let mut plan = frame_plan(0).with_quads(vec![kpui_scene::QuadInstance::solid_rect(
        [0.0, 0.0, 10.0, 10.0],
        Color::WHITE,
    )]);
    for iteration in 0..1_060 {
        plan.advance_revision_in_place();
        let mut resources = FrameResources::new(&ledger);
        let prepared = backend.prepare(&plan, &mut resources).unwrap();
        let submitted = backend.submit(prepared, surface).unwrap();
        assert_eq!(backend.poll_completed().unwrap(), submitted);
        if iteration == 59 {
            let warm_growth = pool.buffer_growth_count();
            for _ in 0..1_000 {
                plan.advance_revision_in_place();
                let mut resources = FrameResources::new(&ledger);
                let prepared = backend.prepare(&plan, &mut resources).unwrap();
                let submitted = backend.submit(prepared, surface).unwrap();
                assert_eq!(backend.poll_completed().unwrap(), submitted);
            }
            assert_eq!(pool.buffer_growth_count(), warm_growth);
            break;
        }
    }
    assert_eq!(pool.active_slots(), 0);
    assert_eq!(backend.pending.len(), 0);
    assert_eq!(backend.completed, SubmissionId(1_060));
}
