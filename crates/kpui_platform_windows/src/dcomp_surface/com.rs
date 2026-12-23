// @author kongweiguang

//! DirectComposition COM ABI ownership and SDK slot validation.

use core::ffi::c_void;
use core::ptr::NonNull;
use kpui_platform::PlatformError;
use kpui_types::{DevicePx, Size};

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
    set_content: unsafe extern "system" fn(*mut VisualInterface, *mut c_void) -> HResult,
    _add_visual: usize,
    _remove_visual: usize,
    _remove_all_visuals: usize,
    _composite_mode: usize,
}

// Locks the rectangle, object clip, and content setters to their SDK-defined COM slots.
const _: () = {
    use core::mem::{offset_of, size_of};
    const PTR: usize = size_of::<*const ()>();
    assert!(offset_of!(VisualVTable, _border_mode) == 12 * PTR);
    assert!(offset_of!(VisualVTable, _set_clip_object) == 13 * PTR);
    assert!(offset_of!(VisualVTable, set_clip_rect) == 14 * PTR);
    assert!(offset_of!(VisualVTable, set_content) == 15 * PTR);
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
pub(super) struct ComPtr(NonNull<c_void>);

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
    pub(super) fn as_ptr<T>(&self) -> *mut T {
        self.0.as_ptr().cast()
    }

    /// Retains a caller-owned interface pointer before adopting it in this RAII wrapper.
    ///
    /// # Safety
    /// `raw` must be a live, aligned COM `IUnknown` pointer for the calling thread's apartment.
    unsafe fn from_raw_borrowed(raw: *mut c_void) -> Result<Self, PlatformError> {
        let pointer = NonNull::new(raw).ok_or(PlatformError::BackendFailure(
            "DirectComposition content is null",
        ))?;
        // SAFETY: the caller guarantees `raw` is a live COM interface with an IUnknown prefix.
        let vtable = unsafe { *(pointer.as_ptr().cast::<*const UnknownVTable>()) };
        // SAFETY: the caller-owned reference remains live while AddRef creates this wrapper's ownership.
        let _ = unsafe { ((*vtable).add_ref)(pointer.as_ptr()) };
        Ok(Self(pointer))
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

impl super::DCompContent {
    /// Retains a composition-compatible COM interface for later `SetContent` and Visual rebuilds.
    ///
    /// # Safety
    /// `raw` must be a live COM `IUnknown` pointer compatible with this DirectComposition device.
    pub unsafe fn from_raw_borrowed(raw: *mut c_void) -> Result<Self, PlatformError> {
        // SAFETY: the function's caller contract guarantees a valid COM pointer for AddRef.
        let reference = unsafe { ComPtr::from_raw_borrowed(raw)? };
        Ok(Self { reference })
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
        Ok(Self {
            device,
            _target: target,
            visual,
        })
    }

    /// Sets composition content on the root visual and retains it through the COM interface.
    pub(super) fn set_content(
        &self,
        content: Option<&super::DCompContent>,
    ) -> Result<(), PlatformError> {
        let visual = self.visual.as_ptr::<VisualInterface>();
        let content = content.map_or(core::ptr::null_mut(), |value| {
            value.reference.as_ptr::<c_void>()
        });
        // SAFETY: `Some` content owns a live COM reference and null is the documented detach value.
        let vtable = unsafe { &*(*visual).vtable };
        check_hresult(
            // SAFETY: SetContent retains the supplied live COM pointer during this synchronous call.
            unsafe { (vtable.set_content)(visual, content) },
            "IDCompositionVisual::SetContent failed",
        )
    }

    /// Sets a nonempty active clip while leaving Commit ordering to the surface owner.
    pub(super) fn set_clip_rect(&self, size: Size<DevicePx>) -> Result<(), PlatformError> {
        if size.width.0 <= 0 || size.height.0 <= 0 {
            return Ok(());
        }
        let visual = self.visual.as_ptr::<VisualInterface>();
        let rect = D2dRect {
            left: 0.0,
            top: 0.0,
            right: size.width.0 as f32,
            bottom: size.height.0 as f32,
        };
        // SAFETY: the visual pointer owns a live COM reference from this device.
        let vtable = unsafe { &*(*visual).vtable };
        check_hresult(
            // SAFETY: SetClip reads the four-float rectangle synchronously on the live root visual.
            unsafe { (vtable.set_clip_rect)(visual, &rect) },
            "IDCompositionVisual::SetClip failed",
        )
    }

    /// Commits pending visual changes through the device interface.
    pub(super) fn commit(&self) -> Result<(), PlatformError> {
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
