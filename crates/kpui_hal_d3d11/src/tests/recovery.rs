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

/// Confirms pre-command rejection releases reservations immediately and partial render failures fence them safely.
#[cfg(windows)]
#[test]
fn submit_native_releases_precommand_failures_and_fences_partial_render_errors() {
    use crate::D3D11Backend;
    use kpui_render::{FrameResources, RenderBackend};
    use kpui_scene::{FramePlan, QuadInstance, RenderOp};
    use kpui_types::{ClipId, Color, DevicePx, Revision, Size, SurfaceId};
    use std::num::NonZeroU32;

    let mut backend = D3D11Backend::new();
    let surface = SurfaceId::new(1, NonZeroU32::MIN);
    backend.attach_surface(surface, 16, 16).unwrap();
    let ledger = backend.shared_ledger();

    // 1. Pre-command failure (viewport mismatch) must release reservation immediately with zero in-flight entries.
    let mismatched = FramePlan::new(
        Size::new(DevicePx(32), DevicePx(16)),
        Color::BLACK,
        Revision(1),
    )
    .with_quads(vec![QuadInstance::solid_rect(
        [0.0, 0.0, 8.0, 8.0],
        Color::WHITE,
    )]);
    let mut resources = FrameResources::new(&ledger);
    let prepared = backend.prepare(&mismatched, &mut resources).unwrap();
    assert!(backend.submit(prepared, surface).is_err());
    assert_eq!(backend.in_flight_len(), 0);
    assert_eq!(backend.reserved_buffer_count(), 0);
    assert_eq!(backend.total_pinned_count(), 0);
    assert_eq!(backend.next_submission_id(), 1);
    let pooled = backend.active_buffer_bytes();

    // 2. Post-registration failure (unsupported PushClip after clearing target) must fence and retire cleanly via poll.
    let failing = FramePlan::new(
        Size::new(DevicePx(16), DevicePx(16)),
        Color::BLACK,
        Revision(2),
    )
    .with_quads(vec![QuadInstance::solid_rect(
        [0.0, 0.0, 8.0, 8.0],
        Color::WHITE,
    )])
    .with_ops(vec![RenderOp::PushClip(ClipId(1)), RenderOp::PopClip]);
    let mut resources = FrameResources::new(&ledger);
    let prepared = backend.prepare(&failing, &mut resources).unwrap();
    assert!(backend.submit(prepared, surface).is_err());
    assert_eq!(backend.in_flight_len(), 1);
    assert_eq!(backend.reserved_buffer_count(), 1);
    assert_eq!(backend.total_pinned_count(), 1);
    for _ in 0..200 {
        backend.poll_completed().unwrap();
        if backend.in_flight_len() == 0 {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(1));
    }
    assert_eq!(
        backend.in_flight_len(),
        0,
        "fenced failed submission must retire"
    );
    assert_eq!(backend.reserved_buffer_count(), 0);
    assert_eq!(backend.total_pinned_count(), 0);
    assert_eq!(backend.active_buffer_bytes(), pooled);
}
