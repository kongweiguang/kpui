// @author kongweiguang

//! Prepared-frame ownership and fence-query retention checks.

use super::{D3D11Backend, FenceHeadState, query_fence_head};
use kpui_render::{FrameResources, RenderBackend, RenderError};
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
    assert_eq!(queue.len(), 2);
}

/// Builds one nonempty damage-tracked quad frame for native composition presentation.
#[cfg(windows)]
fn composition_plan(width: u32, height: u32, revision: u64) -> FramePlan {
    use kpui_scene::{DamageRect, PrimitiveRange, QuadInstance, RenderOp};
    use kpui_types::{Color, DevicePx, Revision, Size};

    FramePlan::new(
        Size::new(DevicePx(width as i32), DevicePx(height as i32)),
        Color::TRANSPARENT,
        Revision(revision),
    )
    .with_quads(vec![QuadInstance::solid_rect(
        [4.0, 4.0, 40.0, 40.0],
        Color::from_rgba8_premul(40, 120, 220, 255),
    )])
    .with_ops(vec![RenderOp::Draw(PrimitiveRange { start: 0, count: 1 })])
    .with_damage(vec![DamageRect::new(0, 0, width as i32, height as i32)])
}

/// Presents through `DComp` and verifies in-backing resize reuses buffers before stepped growth.
#[cfg(windows)]
#[test]
#[allow(
    clippy::print_stderr,
    reason = "Only a missing DirectComposition compositor is a valid capability skip"
)]
fn composition_swapchain_presents_and_resizes_stepped_backing() {
    use kpui_platform::{PlatformHost, WindowConfig};
    use kpui_platform_windows::{Win32PlatformHost, WindowSurfacePath};
    use kpui_render::{FrameResources, RenderBackend};
    use kpui_types::{Px, Size};
    use std::num::NonZeroU32;

    let mut host = Win32PlatformHost::new_with_surface_path(WindowSurfacePath::GpuComposition);
    let config = WindowConfig::new(
        "KPUI D3D11 DirectComposition smoke",
        Size::new(Px(640.0), Px(480.0)),
    );
    let window = host
        .create_window(config)
        .unwrap_or_else(|error| panic!("native composition window creation failed: {error:?}"));
    let hwnd = host
        .window_raw_handle(window)
        .unwrap_or_else(|error| panic!("composition HWND lookup failed: {error:?}"));
    let surface = SurfaceId::new(window.index(), NonZeroU32::MIN);
    let mut backend = D3D11Backend::new();
    let (active, backing) = match backend.attach_composition_surface(surface, hwnd, 300, 200) {
        Ok(extents) => extents,
        Err(RenderError::ExtensionFailed("DirectComposition unavailable")) => {
            eprintln!("SKIP: this Windows session has no DirectComposition compositor");
            let _ = host.close_window(window);
            return;
        }
        Err(error) => panic!("composition swapchain attachment failed: {error:?}"),
    };
    assert_eq!(active, (300, 200));
    assert!(active.0 < backing.0 && active.1 < backing.1);
    let initial_revision = backend.configuration_revision;

    let (active, backing) = backend
        .resize_surface(surface, 301, 201, false)
        .unwrap_or_else(|error| panic!("in-backing composition resize failed: {error:?}"));
    assert_eq!(active, (301, 201));
    assert_eq!(backend.configuration_revision, initial_revision);
    let ledger = backend.shared_ledger();
    let mut resources = FrameResources::new(&ledger);
    let prepared = backend
        .prepare(&composition_plan(active.0, active.1, 1), &mut resources)
        .unwrap_or_else(|error| panic!("composition frame preparation failed: {error:?}"));
    backend
        .submit(prepared, surface)
        .unwrap_or_else(|error| panic!("Present1 plus DComp commit failed: {error:?}"));
    backend
        .poll_completed()
        .unwrap_or_else(|error| panic!("composition fence poll failed: {error:?}"));

    let previous_revision = backend.configuration_revision;
    let (active, next_backing) = backend
        .resize_surface(surface, backing.0 + 1, backing.1 + 1, false)
        .unwrap_or_else(|error| panic!("composition backing growth failed: {error:?}"));
    assert_eq!(active, (backing.0 + 1, backing.1 + 1));
    assert!(next_backing.0 > backing.0 && next_backing.1 > backing.1);
    assert_eq!(backend.configuration_revision, previous_revision + 1);
    let ledger = backend.shared_ledger();
    let mut resources = FrameResources::new(&ledger);
    let prepared = backend
        .prepare(&composition_plan(active.0, active.1, 2), &mut resources)
        .unwrap_or_else(|error| panic!("grown composition frame preparation failed: {error:?}"));
    backend
        .submit(prepared, surface)
        .unwrap_or_else(|error| panic!("grown Present1 plus DComp commit failed: {error:?}"));
    backend
        .poll_completed()
        .unwrap_or_else(|error| panic!("grown composition fence poll failed: {error:?}"));
    drop(backend);
    let _ = host.close_window(window);
}
