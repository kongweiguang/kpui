// @author kongweiguang

//! Prepared-frame ownership and fence-query retention checks.

use super::{D3D11Backend, FenceHeadState, query_fence_head};
use kpui_render::{FrameResources, RenderBackend};
use kpui_scene::FramePlan;
use kpui_types::SurfaceId;
use std::collections::VecDeque;

/// Foreign submission leaves the receiving backend unchanged and drops the owner's exact slot.
#[test]
fn foreign_backend_submit_reclaims_owner_slot_without_mutating_receiver() {
    let mut backend_a = D3D11Backend::new();
    let mut backend_b = D3D11Backend::new();
    let surface = SurfaceId::from_raw(1u64 << 32);
    #[cfg(windows)]
    backend_a.attach_surface(surface, 16, 16).unwrap();
    let plan = FramePlan::default();
    let ledger = backend_a.shared_ledger();
    let mut resources = FrameResources::new(&ledger);
    let prepared = backend_a
        .prepare_for_surface(&plan, &mut resources, surface)
        .unwrap();
    assert_eq!(backend_a.preparation.active_slots(), 1);

    let before = (
        backend_b.buffers.active_bytes(),
        backend_b.buffers.reserved_count(),
        backend_b.next_submission,
        backend_b.preparation.active_slots(),
    );
    assert!(backend_b.submit(prepared, surface).is_err());
    let after = (
        backend_b.buffers.active_bytes(),
        backend_b.buffers.reserved_count(),
        backend_b.next_submission,
        backend_b.preparation.active_slots(),
    );
    assert_eq!(after, before);
    assert_eq!(backend_a.preparation.active_slots(), 0);
}

/// Configuration or device drift is rejected before buffer reservations and releases the token slot.
#[test]
fn target_stamp_drift_reclaims_preparation_without_buffer_changes() {
    let mut backend = D3D11Backend::new();
    let surface = SurfaceId::from_raw(1u64 << 32);
    #[cfg(windows)]
    backend.attach_surface(surface, 16, 16).unwrap();
    let plan = FramePlan::default();
    let ledger = backend.shared_ledger();
    let mut resources = FrameResources::new(&ledger);
    let prepared = backend
        .prepare_for_surface(&plan, &mut resources, surface)
        .unwrap();
    #[cfg(windows)]
    backend.attach_surface(surface, 16, 16).unwrap();
    #[cfg(not(windows))]
    {
        backend.configuration_revision = 1;
    }
    assert!(backend.submit(prepared, surface).is_err());
    assert_eq!(backend.preparation.active_slots(), 0);
    assert_eq!(backend.buffers.reserved_count(), 0);
    assert_eq!(backend.buffers.active_bytes(), 0);

    let mut resources = FrameResources::new(&ledger);
    let prepared = backend
        .prepare_for_surface(&plan, &mut resources, surface)
        .unwrap();
    backend.ledger.bump_device_generation();
    assert!(backend.submit(prepared, surface).is_err());
    assert_eq!(backend.preparation.active_slots(), 0);
    assert_eq!(backend.buffers.reserved_count(), 0);
}

/// A query error is observed without removing or replacing the queue head.
#[test]
fn non_device_fence_query_failure_retains_head_submission() {
    let queue = VecDeque::from([17_u64, 18_u64]);
    let state = query_fence_head(&queue, |_| Err(0x8000_4005u32 as i32));
    assert_eq!(state, FenceHeadState::Failed(0x8000_4005u32 as i32));
    assert_eq!(queue.front(), Some(&17));
    assert_eq!(queue.len(), 2);
}
