// @author kongweiguang

//! Unit tests for `GpuResourceLedger`: foreign-lease rejection, in-flight deferred retirement (`PendingRetirement -> Released`), and automatic unpin rollback on prepare failure.

use crate::{FrameResources, GpuResourceLedger, LeaseState, RenderError};
use kpui_types::Revision;

#[test]
fn foreign_ledger_stale_generation_and_pinned_deferred_retirement_are_strictly_enforced() {
    let ledger_a = GpuResourceLedger::default();
    let ledger_b = GpuResourceLedger::new();
    assert_ne!(ledger_a.id(), ledger_b.id());

    let lease_a = ledger_a.allocate(4096).unwrap();
    let id_a = lease_a.id();
    // Foreign ledger with identical DeviceGeneration(1) MUST reject both pin and retire!
    assert_eq!(
        ledger_b.pin(&lease_a).unwrap_err(),
        RenderError::ForeignLedgerLease(id_a)
    );

    // Pinning lease_a then retiring it while pinned transitions Live -> PendingRetirement WITHOUT zeroing live_bytes!
    let guard = ledger_a.pin(&lease_a).unwrap();
    assert_eq!(ledger_a.pin_count(id_a), 1);
    assert_eq!(ledger_a.lease_state(id_a), LeaseState::Live);

    ledger_a.retire(lease_a).unwrap();
    assert_eq!(ledger_a.lease_state(id_a), LeaseState::PendingRetirement);
    assert_eq!(ledger_a.live_bytes(), 4096);
    assert_eq!(ledger_a.pending_retirement_bytes(), 4096);

    // Dropping the last PinnedResourceGuard transitions PendingRetirement -> Released and reclaims the 4096 bytes.
    drop(guard);
    assert_eq!(ledger_a.pin_count(id_a), 0);
    assert_eq!(ledger_a.lease_state(id_a), LeaseState::Released);
    assert_eq!(ledger_a.live_bytes(), 0);
    assert_eq!(ledger_a.pending_retirement_bytes(), 0);
}

#[test]
fn failed_frame_preparation_and_device_loss_cleanly_release_pins_and_isolate_orphans() {
    let ledger = GpuResourceLedger::new();
    let page_0 = ledger.allocate(256 * 1024).unwrap();
    let page_1 = ledger.allocate(256 * 1024).unwrap();
    let id_0 = page_0.id();
    let id_1 = page_1.id();

    // Simulate mid-frame preparation failure after pinning both atlas pages: dropping FrameResources rolls back pins.
    {
        let mut frame_res = FrameResources::new(&ledger);
        frame_res.pin_lease(&page_0).unwrap();
        frame_res.pin_lease(&page_1).unwrap();
        assert_eq!(ledger.pin_count(id_0), 1);
        assert_eq!(ledger.pin_count(id_1), 1);
    }
    assert_eq!(ledger.pin_count(id_0), 0);
    assert_eq!(ledger.pin_count(id_1), 0);

    // Successful prepare transfers ownership of pins into PreparedFrame -> SubmissionLease.
    let mut frame_res = FrameResources::new(&ledger);
    frame_res.pin_lease(&page_0).unwrap();
    let prepared = frame_res.into_prepared_frame(Revision(1), 4);
    assert_eq!(prepared.pinned_resources(), 1);
    assert_eq!(ledger.pin_count(id_0), 1);
    drop(prepared);
    assert_eq!(ledger.pin_count(id_0), 0);

    // Device loss isolates gen1 bytes in orphaned_bytes and rejects pinning stale leases on gen2.
    let _ = ledger.bump_device_generation();
    assert_eq!(ledger.live_bytes(), 0);
    assert_eq!(ledger.orphaned_bytes(), 512 * 1024);
    assert!(matches!(
        ledger.pin(&page_0),
        Err(RenderError::StaleDeviceGeneration { .. })
    ));

    let fresh_gen2 = ledger.allocate(64 * 1024).unwrap();
    assert!(matches!(
        ledger.retire(page_0),
        Err(RenderError::StaleDeviceGeneration { .. })
    ));
    assert!(matches!(
        ledger.retire(page_1),
        Err(RenderError::StaleDeviceGeneration { .. })
    ));
    assert_eq!(ledger.orphaned_bytes(), 0);
    assert_eq!(ledger.live_bytes(), 64 * 1024);
    ledger.retire(fresh_gen2).unwrap();
    assert_eq!(ledger.live_bytes(), 0);
}
