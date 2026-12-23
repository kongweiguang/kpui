// @author kongweiguang

//! DirectComposition visual clipping and the two-state frame wait protocol.

use kpui_platform::{PlatformError, SurfaceExtent};
use kpui_types::{DevicePx, Size};

/// Native wait handles for either the idle wake state or a pending frame submission.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct FrameWaitSet {
    handles: [isize; 2],
    len: usize,
    timeout_ms: Option<u32>,
}

impl FrameWaitSet {
    /// Builds an idle set containing only the kernel wake event or a bounded pending-frame set.
    #[must_use]
    pub(crate) const fn new(wake_event: isize, frame_latency: Option<isize>) -> Self {
        match frame_latency {
            Some(frame_latency) => Self {
                handles: [wake_event, frame_latency],
                len: 2,
                timeout_ms: Some(100),
            },
            None => Self {
                handles: [wake_event, 0],
                len: 1,
                timeout_ms: None,
            },
        }
    }

    /// Returns the active handle prefix without exposing an idle latency slot.
    #[must_use]
    pub(crate) fn handles(&self) -> &[isize] {
        &self.handles[..self.len]
    }

    /// Returns whether a pending frame uses the bounded latency wait.
    #[must_use]
    pub(crate) const fn frame_pending(self) -> bool {
        self.len == 2
    }

    /// Returns the frame wait timeout, or `None` for deadline-controlled idle waits.
    #[must_use]
    pub(crate) const fn timeout_ms(self) -> Option<u32> {
        self.timeout_ms
    }
}

/// Owns the physical viewport, overallocated backing size, and committed composition Visual.
#[derive(Debug)]
pub struct DCompSurface {
    #[cfg(windows)]
    hwnd: isize,
    extent: SurfaceExtent,
    active_physical_viewport: Size<DevicePx>,
    backing_allocation: Size<DevicePx>,
    #[cfg(windows)]
    content: Option<DCompContent>,
    #[cfg(not(windows))]
    headless_content_present: bool,
    pending_revision: u64,
    dcomp_committed_revision: u64,
    visual_rebuild_required: bool,
    #[cfg(windows)]
    root: CompositionRoot,
}

impl DCompSurface {
    /// Creates a composition root and commits its initial active clip.
    #[cfg(windows)]
    pub fn new(hwnd: isize, width: u32, height: u32) -> Result<Self, PlatformError> {
        let extent = SurfaceExtent::new(width, height)?;
        let active_physical_viewport = physical_size(extent.viewport_px());
        let backing_allocation = physical_size(extent.allocated_px());
        validate_active_within_backing(active_physical_viewport, backing_allocation)?;
        let root = CompositionRoot::new(hwnd as *mut core::ffi::c_void)?;
        root.set_clip_rect(active_physical_viewport)?;
        root.commit()?;
        Ok(Self {
            #[cfg(windows)]
            hwnd,
            extent,
            active_physical_viewport,
            backing_allocation,
            content: None,
            pending_revision: 1,
            dcomp_committed_revision: 1,
            visual_rebuild_required: false,
            root,
        })
    }

    /// Creates a headless surface model for deterministic tests and non-Windows builds.
    #[cfg(not(windows))]
    pub fn new(_hwnd: isize, width: u32, height: u32) -> Result<Self, PlatformError> {
        let extent = SurfaceExtent::new(width, height)?;
        let active_physical_viewport = physical_size(extent.viewport_px());
        let backing_allocation = physical_size(extent.allocated_px());
        validate_active_within_backing(active_physical_viewport, backing_allocation)?;
        Ok(Self {
            extent,
            active_physical_viewport,
            backing_allocation,
            headless_content_present: false,
            pending_revision: 1,
            dcomp_committed_revision: 1,
            visual_rebuild_required: false,
        })
    }

    /// Replaces the Visual content and tracks the new uncommitted composition revision.
    pub fn set_content(&mut self, content: Option<DCompContent>) -> Result<(), PlatformError> {
        #[cfg(windows)]
        {
            let current = self
                .content
                .as_ref()
                .map_or(core::ptr::null_mut::<core::ffi::c_void>(), |value| {
                    value.reference.as_ptr::<core::ffi::c_void>()
                });
            let replacement = content
                .as_ref()
                .map_or(core::ptr::null_mut::<core::ffi::c_void>(), |value| {
                    value.reference.as_ptr::<core::ffi::c_void>()
                });
            let changed = current != replacement;
            if let Err(error) = self.root.set_content(content.as_ref()) {
                self.visual_rebuild_required = true;
                return Err(error);
            }
            if !changed {
                return Ok(());
            }
            self.content = content;
        }
        #[cfg(not(windows))]
        {
            if self.headless_content_present == content.is_some() {
                return Ok(());
            }
            self.headless_content_present = content.is_some();
        }
        self.advance_pending_revision()
    }

    /// Updates the active physical clip after proving it fits inside the backing allocation.
    pub fn set_clip_rect(
        &mut self,
        active_physical_viewport: Size<DevicePx>,
    ) -> Result<(), PlatformError> {
        validate_active_within_backing(active_physical_viewport, self.backing_allocation)?;
        if self.active_physical_viewport == active_physical_viewport {
            return Ok(());
        }
        #[cfg(windows)]
        if let Err(error) = self.root.set_clip_rect(active_physical_viewport) {
            self.visual_rebuild_required = true;
            return Err(error);
        }
        self.active_physical_viewport = active_physical_viewport;
        self.advance_pending_revision()
    }

    /// Applies viewport changes while retaining the 256-pixel backing allocation hysteresis.
    pub fn resize(
        &mut self,
        width: u32,
        height: u32,
        interactive_resize: bool,
    ) -> Result<bool, PlatformError> {
        let allocation_changed = self.extent.resize(width, height, interactive_resize)?;
        let active = physical_size(self.extent.viewport_px());
        let backing = physical_size(self.extent.allocated_px());
        validate_active_within_backing(active, backing)?;
        self.backing_allocation = backing;
        self.set_clip_rect(active)?;
        Ok(allocation_changed)
    }

    /// Commits queued content and clip changes, advancing only the successful `DComp` revision.
    pub fn commit(&mut self) -> Result<(), PlatformError> {
        #[cfg(windows)]
        if let Err(error) = self.root.commit() {
            self.visual_rebuild_required = true;
            return Err(error);
        }
        self.dcomp_committed_revision = self.pending_revision;
        Ok(())
    }

    /// Recreates the Visual after a failed commit and reapplies its content and active clip.
    pub fn rebuild_visual(&mut self) -> Result<(), PlatformError> {
        #[cfg(windows)]
        {
            let replacement = CompositionRoot::new(self.hwnd as *mut core::ffi::c_void)?;
            replacement.set_content(self.content.as_ref())?;
            replacement.set_clip_rect(self.active_physical_viewport)?;
            replacement.commit()?;
            self.root = replacement;
        }
        self.dcomp_committed_revision = self.pending_revision;
        self.visual_rebuild_required = false;
        Ok(())
    }

    /// Returns the physical viewport and backing allocation dimensions.
    #[must_use]
    pub const fn extent(&self) -> SurfaceExtent {
        self.extent
    }

    /// Returns the currently visible physical viewport independently from backing capacity.
    #[must_use]
    pub const fn active_physical_viewport(&self) -> Size<DevicePx> {
        self.active_physical_viewport
    }

    /// Returns the allocated physical backing dimensions.
    #[must_use]
    pub const fn backing_allocation(&self) -> Size<DevicePx> {
        self.backing_allocation
    }

    /// Returns the revision last committed to DirectComposition.
    #[must_use]
    pub const fn dcomp_committed_revision(&self) -> u64 {
        self.dcomp_committed_revision
    }

    /// Returns whether commit failure requires a replacement Visual.
    #[must_use]
    pub const fn visual_rebuild_required(&self) -> bool {
        self.visual_rebuild_required
    }

    /// Advances the pending revision without wrapping and marks rebuild on exhaustion.
    fn advance_pending_revision(&mut self) -> Result<(), PlatformError> {
        let Some(next) = self.pending_revision.checked_add(1) else {
            self.visual_rebuild_required = true;
            return Err(PlatformError::BackendFailure(
                "DirectComposition revision exhausted",
            ));
        };
        self.pending_revision = next;
        Ok(())
    }
}

/// Safe owner for a live composition content interface; raw construction remains an FFI boundary.
#[derive(Debug)]
pub struct DCompContent {
    #[cfg(windows)]
    reference: com::ComPtr,
}

/// Converts validated physical pixel dimensions into the shared device-pixel size type.
fn physical_size((width, height): (u32, u32)) -> Size<DevicePx> {
    Size::new(DevicePx(width as i32), DevicePx(height as i32))
}

/// Rejects active clip dimensions that are negative or exceed the allocated backing.
fn validate_active_within_backing(
    active: Size<DevicePx>,
    backing: Size<DevicePx>,
) -> Result<(), PlatformError> {
    if active.width.0 < 0
        || active.height.0 < 0
        || backing.width.0 < 0
        || backing.height.0 < 0
        || active.width.0 > backing.width.0
        || active.height.0 > backing.height.0
    {
        return Err(PlatformError::BackendFailure(
            "active viewport exceeds DirectComposition backing allocation",
        ));
    }
    Ok(())
}

#[cfg(windows)]
#[allow(
    unsafe_code,
    reason = "This module owns the small DirectComposition COM ABI boundary"
)]
#[path = "dcomp_surface/com.rs"]
mod com;
#[cfg(windows)]
use com::CompositionRoot;

#[cfg(test)]
mod tests {
    use super::*;

    /// Checks independent 256-pixel growth, 512-pixel shrink hysteresis, and the hardware limit.
    #[test]
    fn stepped_extent_keeps_axis_hysteresis_and_rejects_oversize() {
        let mut extent = SurfaceExtent::new(1_020, 768).unwrap();
        assert_eq!(extent.allocated_px(), (1_024, 768));
        assert!(extent.resize(1_300, 480, false).unwrap());
        assert_eq!(extent.allocated_px(), (1_536, 768));
        assert!(!extent.resize(1_300, 255, true).unwrap());
        assert!(extent.resize(1_300, 255, false).unwrap());
        assert_eq!(extent.allocated_height_px(), 256);
        assert!(extent.resize(0, 0, false).is_ok());
        assert!(extent.is_minimized());
        assert!(matches!(
            SurfaceExtent::new(20_000, 10),
            Err(PlatformError::SurfaceDimensionOutOfRange { .. })
        ));
    }

    /// Verifies active clip dimensions are bounded by the independent backing allocation.
    #[test]
    fn active_viewport_must_fit_backing_allocation() {
        let backing = Size::new(DevicePx(512), DevicePx(256));
        assert!(
            validate_active_within_backing(Size::new(DevicePx(500), DevicePx(200)), backing)
                .is_ok()
        );
        assert!(
            validate_active_within_backing(Size::new(DevicePx(513), DevicePx(200)), backing)
                .is_err()
        );
        assert!(
            validate_active_within_backing(Size::new(DevicePx(500), DevicePx(-1)), backing)
                .is_err()
        );
    }

    /// Confirms the idle wait contains only `wake_event` and pending frames add latency with a 100ms cap.
    #[test]
    fn wait_set_uses_exactly_one_idle_handle_and_two_pending_handles() {
        let idle = FrameWaitSet::new(41, None);
        assert_eq!(idle.handles(), [41]);
        assert!(!idle.frame_pending());
        assert_eq!(idle.timeout_ms(), None);
        let pending = FrameWaitSet::new(41, Some(73));
        assert_eq!(pending.handles(), [41, 73]);
        assert!(pending.frame_pending());
        assert_eq!(pending.timeout_ms(), Some(100));
    }

    /// Exercises a real `DComp` root, rectangle clip, composition content, and fallible commit.
    #[cfg(windows)]
    #[test]
    #[allow(
        clippy::print_stderr,
        reason = "Capability skips must be visible in the test log"
    )]
    fn live_dcomp_visual_clip_set_content_commit_smoke() {
        use kpui_platform::{PlatformHost, WindowConfig};
        use kpui_types::Px;

        let mut host = crate::Win32PlatformHost::new();
        let config = WindowConfig::new(
            "KPUI DirectComposition smoke",
            Size::new(Px(128.0), Px(128.0)),
        );
        let window = host
            .create_window(config)
            .unwrap_or_else(|error| panic!("native smoke window creation failed: {error:?}"));
        let hwnd = host
            .window_raw_handle(window)
            .unwrap_or_else(|error| panic!("native smoke HWND lookup failed: {error:?}"));
        let mut surface = match DCompSurface::new(hwnd, 64, 64) {
            Ok(surface) => surface,
            Err(PlatformError::BackendFailure("DCompositionCreateDevice failed")) => {
                eprintln!("SKIP: this Windows session has no DirectComposition compositor");
                let _ = host.close_window(window);
                return;
            }
            Err(error) => panic!("DirectComposition Visual creation failed: {error:?}"),
        };
        let initial_revision = surface.dcomp_committed_revision();
        surface
            .set_content(None)
            .unwrap_or_else(|error| panic!("IDCompositionVisual::SetContent failed: {error:?}"));
        surface
            .set_clip_rect(Size::new(DevicePx(48), DevicePx(40)))
            .unwrap_or_else(|error| panic!("IDCompositionVisual::SetClip failed: {error:?}"));
        surface
            .commit()
            .unwrap_or_else(|error| panic!("IDCompositionDevice::Commit failed: {error:?}"));
        assert!(surface.dcomp_committed_revision() > initial_revision);
        assert!(!surface.visual_rebuild_required());
        let _ = host.close_window(window);
    }
}
