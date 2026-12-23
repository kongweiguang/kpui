// @author kongweiguang

//! Deadline-driven device reset and orphaned buffer lease recovery checks.

use crate::{DXGI_ERROR_DEVICE_REMOVED, DeviceLossRecovery, RecoveryStep, StructuredBufferPool};
use kpui_platform::Deadline;
use kpui_render::GpuResourceLedger;
use std::sync::Arc;

/// Confirms reset schedules 350ms, advances generation, and reclaims all orphaned pool bytes.
#[test]
fn device_removed_uses_nonblocking_deadline_and_leaves_zero_active_lease_bytes() {
    let ledger = Arc::new(GpuResourceLedger::new());
    let mut pool = StructuredBufferPool::new(Arc::clone(&ledger));
    let _reservation = pool.reserve(48, 16).unwrap();
    let allocated = pool.active_bytes();
    assert!(allocated > 0);

    let mut recovery = DeviceLossRecovery::default();
    let first = recovery
        .device_lost(DXGI_ERROR_DEVICE_REMOVED, 10_000, &ledger)
        .unwrap();
    assert_eq!(first, Deadline::from_millis(10_350));
    assert_eq!(ledger.device_generation().0, 2);
    assert_eq!(pool.active_bytes(), 0);
    assert_eq!(ledger.device_lost_orphaned_bytes(), allocated);

    pool.on_device_lost().unwrap();
    assert_eq!(ledger.device_lost_orphaned_bytes(), 0);
    assert_eq!(pool.active_bytes(), 0);
    assert_eq!(
        recovery.timer_fired(10_349, false),
        RecoveryStep::Waiting(first)
    );
    assert_eq!(recovery.timer_fired(10_350, true), RecoveryStep::Recovered);
    assert!(!recovery.is_pending());
}
