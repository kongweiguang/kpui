// @author kongweiguang

//! DirectComposition visual clipping and the two-state frame wait protocol.

use kpui_platform::{PlatformError, SurfaceExtent};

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

/// Owns 256-pixel overallocated extents and updates a `DComp` root visual clip.
#[derive(Debug)]
pub struct DCompSurface {
    extent: SurfaceExtent,
    #[cfg(windows)]
    root: CompositionRoot,
}

impl DCompSurface {
    /// Creates a clipped composition root after validating physical dimensions.
    #[cfg(windows)]
    pub fn new(hwnd: isize, width: u32, height: u32) -> Result<Self, PlatformError> {
        let extent = SurfaceExtent::new(width, height)?;
        let root = CompositionRoot::new(hwnd as *mut core::ffi::c_void)?;
        root.set_clip(width, height)?;
        Ok(Self { extent, root })
    }

    /// Creates a headless surface model for deterministic tests and non-Windows builds.
    #[cfg(not(windows))]
    pub fn new(_hwnd: isize, width: u32, height: u32) -> Result<Self, PlatformError> {
        Ok(Self {
            extent: SurfaceExtent::new(width, height)?,
        })
    }

    /// Updates logical viewport dimensions and commits only the root visual clip.
    pub fn resize(
        &mut self,
        width: u32,
        height: u32,
        interactive_resize: bool,
    ) -> Result<bool, PlatformError> {
        let allocation_changed = self.extent.resize(width, height, interactive_resize)?;
        #[cfg(windows)]
        if !self.extent.is_minimized() {
            self.root.set_clip(width, height)?;
        }
        Ok(allocation_changed)
    }

    /// Returns the physical viewport and backing allocation dimensions.
    #[must_use]
    pub const fn extent(&self) -> SurfaceExtent {
        self.extent
    }
}

#[cfg(windows)]
#[allow(
    unsafe_code,
    reason = "This module owns the small DirectComposition COM ABI boundary"
)]
mod com {
    use super::SurfaceExtent;
    use core::ffi::c_void;
    use core::ptr::NonNull;
    use kpui_platform::PlatformError;

    type HResult = i32;
    type ComBool = i32;

    #[repr(C)]
    struct UnknownVTable {
        query_interface: usize,
        add_ref: unsafe extern "system" fn(*mut c_void) -> u32,
        release: unsafe extern "system" fn(*mut c_void) -> u32,
    }

    #[repr(C)]
    struct DeviceVTable {
        query_interface: usize,
        add_ref: unsafe extern "system" fn(*mut c_void) -> u32,
        release: unsafe extern "system" fn(*mut c_void) -> u32,
        commit: unsafe extern "system" fn(*mut DeviceInterface) -> HResult,
        _wait_for_commit_completion: usize,
        _get_frame_statistics: usize,
        create_target_for_hwnd: unsafe extern "system" fn(
            *mut DeviceInterface,
            *mut c_void,
            ComBool,
            *mut *mut TargetInterface,
        ) -> HResult,
        create_visual:
            unsafe extern "system" fn(*mut DeviceInterface, *mut *mut VisualInterface) -> HResult,
        _remaining_methods: [usize; 19],
    }

    #[repr(C)]
    struct TargetVTable {
        query_interface: usize,
        add_ref: unsafe extern "system" fn(*mut c_void) -> u32,
        release: unsafe extern "system" fn(*mut c_void) -> u32,
        set_root: unsafe extern "system" fn(*mut TargetInterface, *mut VisualInterface) -> HResult,
    }

    #[repr(C)]
    struct VisualVTable {
        query_interface: usize,
        add_ref: unsafe extern "system" fn(*mut c_void) -> u32,
        release: unsafe extern "system" fn(*mut c_void) -> u32,
        _offset_x_value: usize,
        _offset_x_animation: usize,
        _offset_y_value: usize,
        _offset_y_animation: usize,
        _transform_matrix: usize,
        _transform_object: usize,
        _transform_parent: usize,
        _effect: usize,
        _bitmap_interpolation: usize,
        _border_mode: usize,
        _set_clip_object: usize,
        set_clip_rect: unsafe extern "system" fn(*mut VisualInterface, *const D2dRect) -> HResult,
        _set_content: usize,
        _add_visual: usize,
        _remove_visual: usize,
        _remove_all_visuals: usize,
        _composite_mode: usize,
    }

    // Locks IDCompositionVisual MSVC COM slot indices so rectangle clipping never hits SetClip(IDCompositionClip*).
    const _: () = {
        use core::mem::{offset_of, size_of};
        const PTR: usize = size_of::<*const ()>();
        assert!(offset_of!(VisualVTable, _border_mode) == 12 * PTR);
        assert!(offset_of!(VisualVTable, _set_clip_object) == 13 * PTR);
        assert!(offset_of!(VisualVTable, set_clip_rect) == 14 * PTR);
        assert!(offset_of!(VisualVTable, _set_content) == 15 * PTR);
    };

    #[repr(C)]
    struct DeviceInterface {
        vtable: *const DeviceVTable,
    }

    #[repr(C)]
    struct TargetInterface {
        vtable: *const TargetVTable,
    }

    #[repr(C)]
    struct VisualInterface {
        vtable: *const VisualVTable,
    }

    #[repr(C)]
    struct D2dRect {
        left: f32,
        top: f32,
        right: f32,
        bottom: f32,
    }

    #[repr(C)]
    struct ComPtr(NonNull<c_void>);

    impl ComPtr {
        /// Takes ownership of one returned COM reference, rejecting a null output pointer.
        fn from_raw(raw: *mut c_void) -> Result<Self, PlatformError> {
            NonNull::new(raw)
                .map(Self)
                .ok_or(PlatformError::BackendFailure(
                    "DirectComposition returned null",
                ))
        }

        /// Returns a typed interface pointer while this owned COM reference remains live.
        fn as_ptr<T>(&self) -> *mut T {
            self.0.as_ptr().cast()
        }
    }

    impl Drop for ComPtr {
        fn drop(&mut self) {
            // SAFETY: every ComPtr owns one valid COM interface reference and all interfaces begin with IUnknown.
            let vtable = unsafe { *(self.0.as_ptr().cast::<*const UnknownVTable>()) };
            // SAFETY: the COM reference remains owned until this one Release call completes.
            let _ = unsafe { ((*vtable).release)(self.0.as_ptr()) };
        }
    }

    /// Holds a device, HWND target, and root visual as independent RAII COM references.
    #[derive(Debug)]
    pub(super) struct CompositionRoot {
        device: ComPtr,
        _target: ComPtr,
        visual: ComPtr,
    }

    impl CompositionRoot {
        /// Creates an SDK-layout-verified device, target, and root visual for an HWND.
        pub(super) fn new(hwnd: *mut c_void) -> Result<Self, PlatformError> {
            let mut raw_device = core::ptr::null_mut();
            // SAFETY: the IID and out-pointer are valid; a null DXGI device requests the DComp default device.
            let status = unsafe {
                DCompositionCreateDevice(
                    core::ptr::null_mut(),
                    &IID_IDCOMPOSITION_DEVICE,
                    &mut raw_device,
                )
            };
            check_hresult(status, "DCompositionCreateDevice failed")?;
            let device = ComPtr::from_raw(raw_device)?;
            let device_ptr = device.as_ptr::<DeviceInterface>();
            // SAFETY: device_ptr is a live interface created by DCompositionCreateDevice and the out slot is writable.
            let vtable = unsafe { &*(*device_ptr).vtable };
            let mut raw_target = core::ptr::null_mut();
            check_hresult(
                // SAFETY: hwnd is the live host-owned window and the output slot accepts one COM reference.
                unsafe { (vtable.create_target_for_hwnd)(device_ptr, hwnd, 1, &mut raw_target) },
                "IDCompositionDevice::CreateTargetForHwnd failed",
            )?;
            let target = ComPtr::from_raw(raw_target.cast())?;
            let mut raw_visual = core::ptr::null_mut();
            check_hresult(
                // SAFETY: device_ptr is live and the output slot accepts one COM reference.
                unsafe { (vtable.create_visual)(device_ptr, &mut raw_visual) },
                "IDCompositionDevice::CreateVisual failed",
            )?;
            let visual = ComPtr::from_raw(raw_visual.cast())?;
            let target_ptr = target.as_ptr::<TargetInterface>();
            let visual_ptr = visual.as_ptr::<VisualInterface>();
            // SAFETY: the target pointer owns a live COM reference from the same device.
            let target_vtable = unsafe { &*(*target_ptr).vtable };
            check_hresult(
                // SAFETY: the target and visual hold live references from this device.
                unsafe { (target_vtable.set_root)(target_ptr, visual_ptr) },
                "IDCompositionTarget::SetRoot failed",
            )?;
            let root = Self {
                device,
                _target: target,
                visual,
            };
            root.commit()?;
            Ok(root)
        }

        /// Sets the root visual clip to the current nonzero client viewport and commits it.
        pub(super) fn set_clip(&self, width: u32, height: u32) -> Result<(), PlatformError> {
            if width == 0
                || height == 0
                || width > SurfaceExtent::MAX_TEXTURE_DIM_PX
                || height > SurfaceExtent::MAX_TEXTURE_DIM_PX
            {
                return Ok(());
            }
            let visual = self.visual.as_ptr::<VisualInterface>();
            let rect = D2dRect {
                left: 0.0,
                top: 0.0,
                right: width as f32,
                bottom: height as f32,
            };
            // SAFETY: the visual pointer owns a live COM reference from this device.
            let vtable = unsafe { &*(*visual).vtable };
            check_hresult(
                // SAFETY: SetClip reads the four-float rectangle synchronously on the live root visual.
                unsafe { (vtable.set_clip_rect)(visual, &rect) },
                "IDCompositionVisual::SetClip failed",
            )?;
            self.commit()
        }

        /// Commits pending visual changes through the device interface.
        fn commit(&self) -> Result<(), PlatformError> {
            let device = self.device.as_ptr::<DeviceInterface>();
            // SAFETY: the device reference remains live for the duration of Commit.
            let vtable = unsafe { &*(*device).vtable };
            // SAFETY: Commit takes no borrowed arguments and the device is owned by this value.
            check_hresult(
                unsafe { (vtable.commit)(device) },
                "IDCompositionDevice::Commit failed",
            )
        }
    }

    impl core::fmt::Debug for ComPtr {
        fn fmt(&self, formatter: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
            formatter.debug_tuple("ComPtr").field(&self.0).finish()
        }
    }

    /// Returns a platform error when an HRESULT indicates failure.
    fn check_hresult(status: HResult, message: &'static str) -> Result<(), PlatformError> {
        if status < 0 {
            Err(PlatformError::BackendFailure(message))
        } else {
            Ok(())
        }
    }

    #[repr(C)]
    struct Guid {
        data1: u32,
        data2: u16,
        data3: u16,
        data4: [u8; 8],
    }

    const IID_IDCOMPOSITION_DEVICE: Guid = Guid {
        data1: 0xc37e_a93a,
        data2: 0xe7aa,
        data3: 0x450d,
        data4: [0xb1, 0x6f, 0x97, 0x46, 0xcb, 0x04, 0x07, 0xf3],
    };

    #[link(name = "dcomp")]
    unsafe extern "system" {
        fn DCompositionCreateDevice(
            dxgi_device: *mut c_void,
            iid: *const Guid,
            composition_device: *mut *mut c_void,
        ) -> HResult;
    }
}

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

    /// Verifies the idle wait contains only `wake_event` and pending frames add latency with a 100ms cap.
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
}
