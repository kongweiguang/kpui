// @author kongweiguang

#![deny(unsafe_code)]

//! External surface descriptor, non-blocking acquisition, and release lifetime tests.

use crate::ledger::DeviceGeneration;
use crate::seams::{
    AcquireSync, AcquiredSurfaceGuard, ChromaSiting, ExternalAlphaMode, ExternalColorSpace,
    ExternalSurface, ExternalSurfaceCapabilities, ExternalSurfaceDesc, ExternalSurfaceFormat,
    ImportCtx, Nv12Matrix, Nv12Params, Nv12Range, ReleaseReason, ReleaseTicket, SurfaceError,
    SurfaceLease,
};
use core::num::NonZeroU32;
use kpui_scene::SurfaceId;
use kpui_types::{DevicePx, Revision, Size};
use std::sync::{Arc, Mutex};

/// Builds an NV12 descriptor with explicit Rec. 709 conversion and row-stride data.
fn descriptor(width: i32, height: i32, strides: [u32; 2]) -> ExternalSurfaceDesc {
    ExternalSurfaceDesc::new(
        SurfaceId::new(2, NonZeroU32::MIN),
        Size::new(DevicePx(width), DevicePx(height)),
        ExternalSurfaceFormat::Nv12,
    )
    .with_color_space(ExternalColorSpace::Bt709)
    .with_content_revision(9)
    .with_producer_generation(3)
    .with_capabilities(ExternalSurfaceCapabilities::new().with_bits(
        ExternalSurfaceCapabilities::SHARED_HANDLE | ExternalSurfaceCapabilities::ACQUIRE_FENCE,
    ))
    .with_nv12_params(Nv12Params::new(
        Nv12Range::Limited,
        Nv12Matrix::Bt709,
        ChromaSiting::Centered,
        strides,
    ))
}

/// Creates a legacy surface lease that matches one checked descriptor.
fn lease(desc: ExternalSurfaceDesc) -> SurfaceLease {
    SurfaceLease::new(desc.id(), desc.extent(), Revision(desc.content_revision()))
}

/// Valid NV12 descriptors accept two even planes with sufficient byte strides.
#[test]
fn nv12_descriptor_accepts_valid_planes_and_revision() {
    let desc = descriptor(640, 480, [640, 640]);
    assert_eq!(desc.validate(), Ok(()));
    assert_eq!(desc.validate_lease(&lease(desc)), Ok(()));
    assert_eq!(desc.plane_count(), 2);
    assert!(
        desc.capabilities()
            .contains(ExternalSurfaceCapabilities::ACQUIRE_FENCE)
    );
}

/// Missing parameters, odd extents, short strides, and wrong plane counts are rejected.
#[test]
fn nv12_descriptor_rejects_invalid_contracts() {
    let id = SurfaceId::new(2, NonZeroU32::MIN);
    let no_params = ExternalSurfaceDesc::new(
        id,
        Size::new(DevicePx(640), DevicePx(480)),
        ExternalSurfaceFormat::Nv12,
    );
    let invalid = SurfaceError::ImportFailed("invalid external surface descriptor");
    assert_eq!(no_params.validate(), Err(invalid));
    assert_eq!(descriptor(641, 480, [641, 641]).validate(), Err(invalid));
    assert_eq!(descriptor(640, 480, [639, 640]).validate(), Err(invalid));
    assert_eq!(
        descriptor(640, 480, [640, 640])
            .with_plane_count(1)
            .validate(),
        Err(invalid)
    );
    assert_eq!(
        descriptor(640, 480, [640, 640])
            .with_alpha(ExternalAlphaMode::Premultiplied)
            .validate(),
        Err(invalid)
    );
}

/// Dropping a guard returns its producer acquisition exactly once through the abort path.
#[test]
fn uncommitted_guard_drop_releases_acquisition() {
    let reasons = Arc::new(Mutex::new(Vec::new()));
    let callback_reasons = Arc::clone(&reasons);
    let guard = AcquiredSurfaceGuard::new(
        lease(descriptor(640, 480, [640, 640])),
        44,
        AcquireSync::ready(),
        ReleaseTicket::new(move |reason| {
            if let Ok(mut values) = callback_reasons.lock() {
                values.push(reason);
            }
        }),
    );
    assert_eq!(guard.producer_frame(), 44);
    drop(guard);
    assert_eq!(
        *reasons.lock().expect("release reason should be recorded"),
        [ReleaseReason::Aborted]
    );
}

/// Committing transfers release ownership to the fence and bypasses abort release.
#[test]
fn committed_guard_releases_only_after_fence_completion() {
    let reasons = Arc::new(Mutex::new(Vec::new()));
    let callback_reasons = Arc::clone(&reasons);
    let guard = AcquiredSurfaceGuard::new(
        lease(descriptor(640, 480, [640, 640])),
        45,
        AcquireSync::ready(),
        ReleaseTicket::new(move |reason| {
            if let Ok(mut values) = callback_reasons.lock() {
                values.push(reason);
            }
        }),
    );
    let fence = guard
        .commit_to_fence(12)
        .expect("ready import should commit");
    assert!(
        reasons
            .lock()
            .expect("release log should remain readable")
            .is_empty()
    );
    assert_eq!(fence.fence(), 12);
    fence.complete();
    assert_eq!(
        *reasons.lock().expect("release reason should be recorded"),
        [ReleaseReason::FenceCompleted]
    );
}

/// A pending synchronization snapshot returns without calling the legacy acquisition path.
#[test]
fn pending_acquire_sync_is_non_blocking() {
    #[derive(Debug)]
    struct Surface {
        calls: Arc<Mutex<usize>>,
        desc: ExternalSurfaceDesc,
    }

    impl ExternalSurface for Surface {
        /// Counts calls so a pending sync can prove it never enters the import path.
        fn acquire(&mut self, _cx: &mut ImportCtx) -> Result<SurfaceLease, SurfaceError> {
            if let Ok(mut calls) = self.calls.lock() {
                *calls += 1;
            }
            Ok(lease(self.desc))
        }

        /// Supplies metadata for checked lease validation.
        fn descriptor(&self) -> Option<ExternalSurfaceDesc> {
            Some(self.desc)
        }

        /// Returns the descriptor content revision for compatibility callers.
        fn content_version(&self) -> Revision {
            Revision(self.desc.content_revision())
        }

        /// Reports the opaque NV12 image contract.
        fn is_opaque(&self) -> bool {
            true
        }
    }

    let calls = Arc::new(Mutex::new(0));
    let mut surface = Surface {
        calls: Arc::clone(&calls),
        desc: descriptor(640, 480, [640, 640]),
    };
    let mut context = ImportCtx::new(DeviceGeneration(1));
    let result = surface
        .acquire_guard(
            &mut context,
            7,
            AcquireSync::pending(),
            ReleaseTicket::no_op(),
        )
        .expect("pending synchronization is not an import error");
    assert!(result.is_none());
    assert_eq!(
        *calls.lock().expect("call counter should remain readable"),
        0
    );
}

/// Ready acquisition registers metadata and preserves the old acquire method contract.
#[test]
fn descriptor_registration_checks_legacy_import_lease() {
    #[derive(Debug)]
    struct Surface(ExternalSurfaceDesc);

    impl ExternalSurface for Surface {
        /// Returns the exact legacy frame lease described by the surface metadata.
        fn acquire(&mut self, _cx: &mut ImportCtx) -> Result<SurfaceLease, SurfaceError> {
            Ok(lease(self.0))
        }

        /// Supplies immutable surface metadata before acquiring a frame.
        fn descriptor(&self) -> Option<ExternalSurfaceDesc> {
            Some(self.0)
        }

        /// Reports the current content revision.
        fn content_version(&self) -> Revision {
            Revision(self.0.content_revision())
        }

        /// Reports opaque pixels for the imported video image.
        fn is_opaque(&self) -> bool {
            true
        }
    }

    let desc = descriptor(640, 480, [640, 640]);
    let mut surface = Surface(desc);
    let mut context = ImportCtx::new(DeviceGeneration(1));
    let guard = surface
        .acquire_guard(
            &mut context,
            8,
            AcquireSync::ready(),
            ReleaseTicket::no_op(),
        )
        .expect("descriptor should match the legacy lease")
        .expect("ready producer frame should be acquired");
    assert_eq!(context.registered_desc(), Some(desc));
    assert_eq!(guard.import(), lease(desc));
}
