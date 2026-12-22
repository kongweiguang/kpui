// @author kongweiguang

//! Ledger regression tests for ownership return, disjoint byte buckets, and explicit fence completion.

use crate::{
    DeviceGeneration, FrameResources, GpuResourceLedger, LeaseState, PreparedFrame, RenderError,
    RetireDisposition, SubmissionId,
};
use kpui_types::Revision;

#[test]
fn default_and_new_start_at_generation_one_and_non_destructive_retire_returns_ownership() {
    let ledger_a = GpuResourceLedger::new();
    let ledger_b = GpuResourceLedger::default();
    assert_eq!(DeviceGeneration::default(), DeviceGeneration::INITIAL);
    assert_eq!(ledger_a.device_generation(), DeviceGeneration::INITIAL);
    assert_eq!(ledger_b.device_generation(), DeviceGeneration::INITIAL);
    assert_ne!(ledger_a.id(), ledger_b.id());

    let lease = ledger_a.allocate(4096).unwrap();
    let failure = ledger_b.request_retire(lease).unwrap_err();
    assert_eq!(
        failure.error,
        RenderError::ForeignLedgerLease(failure.lease.id())
    );
    assert_eq!(ledger_a.active_unretired_bytes(), 4096);
    assert_eq!(
        ledger_a.request_retire(failure.lease).unwrap(),
        RetireDisposition::Retired
    );
    assert_eq!(ledger_a.total_allocated_bytes(), 0);
    assert_eq!(
        ledger_a.active_unretired_bytes(),
        ledger_a.pending_retirement_bytes()
    );
}

#[test]
fn retirement_moves_bytes_between_mutually_exclusive_buckets_until_completion() {
    let ledger = GpuResourceLedger::new();
    let lease = ledger.allocate(8192).unwrap();
    let id = lease.id();
    let mut resources = FrameResources::new(&ledger);
    resources.pin_lease(&lease).unwrap();
    let prepared = resources.into_prepared_frame(Revision(7), 3);
    let submission = prepared.into_submission_lease(SubmissionId(2));

    assert_eq!(
        ledger.request_retire(lease).unwrap(),
        RetireDisposition::PendingRetirement
    );
    assert_eq!(ledger.active_unretired_bytes(), 0);
    assert_eq!(ledger.pending_retirement_bytes(), 8192);
    assert_eq!(ledger.total_allocated_bytes(), 8192);
    assert_eq!(ledger.lease_state(id), LeaseState::PendingRetirement);
    ledger.complete_submission(submission).unwrap();
    assert_eq!(ledger.completed_submission(), SubmissionId(2));
    assert_eq!(ledger.pin_count(id), 0);
    assert_eq!(ledger.pending_retirement_bytes(), 0);
    assert_eq!(ledger.total_allocated_bytes(), 0);
}

#[test]
fn dropping_submission_token_does_not_forge_fence_completion_or_release_its_pin() {
    let ledger = GpuResourceLedger::new();
    let lease = ledger.allocate(256).unwrap();
    let id = lease.id();
    let mut resources = FrameResources::new(&ledger);
    resources.pin_lease(&lease).unwrap();
    let submission = resources
        .into_prepared_frame(Revision(1), 1)
        .into_submission_lease(SubmissionId(1));
    assert!(submission.is_registered());
    drop(submission);
    assert_eq!(ledger.completed_submission(), SubmissionId(0));
    assert_eq!(ledger.pin_count(id), 1);
    assert_eq!(ledger.active_unretired_bytes(), 256);
}

#[test]
fn prepare_failure_unpins_and_prepared_frame_cannot_forge_pin_count() {
    let ledger = GpuResourceLedger::new();
    let first = ledger.allocate(100).unwrap();
    let second = ledger.allocate(200).unwrap();
    {
        let mut resources = FrameResources::new(&ledger);
        resources.pin_lease(&first).unwrap();
        resources.pin_lease(&second).unwrap();
        assert_eq!(resources.pinned_count(), 2);
        assert_eq!(ledger.pin_count(first.id()), 1);
        assert_eq!(ledger.pin_count(second.id()), 1);
    }
    assert_eq!(ledger.pin_count(first.id()), 0);
    assert_eq!(ledger.pin_count(second.id()), 0);
    let forged = PreparedFrame::new(Revision(2), 1, 99);
    assert_eq!(forged.pinned_resources(), 0);
}

#[test]
fn device_loss_moves_old_bytes_to_isolated_orphan_bucket() {
    let ledger = GpuResourceLedger::new();
    let lease = ledger.allocate(512).unwrap();
    let id = lease.id();
    let next = ledger.try_bump_device_generation().unwrap();
    assert_eq!(next, DeviceGeneration(2));
    assert_eq!(ledger.active_unretired_bytes(), 0);
    assert_eq!(ledger.pending_retirement_bytes(), 0);
    assert_eq!(ledger.device_lost_orphaned_bytes(), 512);
    assert_eq!(ledger.lease_state(id), LeaseState::OrphanedDeviceLost);
    let failure = ledger.request_retire(lease).unwrap_err();
    assert!(matches!(
        failure.error,
        RenderError::StaleDeviceGeneration { .. }
    ));
    assert_eq!(ledger.device_lost_orphaned_bytes(), 512);
    ledger.retire_orphaned(failure.lease).unwrap();
    assert_eq!(ledger.device_lost_orphaned_bytes(), 0);
    assert_eq!(ledger.total_allocated_bytes(), 0);
}

#[test]
fn legacy_retire_still_reclaims_unpinned_device_lost_orphans() {
    let ledger = GpuResourceLedger::new();
    let lease = ledger.allocate(1024).unwrap();
    let _ = ledger.bump_device_generation();
    assert!(matches!(
        ledger.retire(lease),
        Err(RenderError::StaleDeviceGeneration { .. })
    ));
    assert_eq!(ledger.orphaned_bytes(), 0);
}
