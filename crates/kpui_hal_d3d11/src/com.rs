// @author kongweiguang

//! Minimal D3D11 and DXGI COM ownership and the device creation boundary.

use core::ffi::c_void;
use core::ptr::NonNull;

pub(super) const E_POINTER: i32 = 0x8000_4003u32 as i32;
const D3D_DRIVER_TYPE_HARDWARE: u32 = 1;
const D3D_DRIVER_TYPE_WARP: u32 = 5;
const D3D11_SDK_VERSION: u32 = 7;
const D3D11_CREATE_DEVICE_BGRA_SUPPORT: u32 = 0x20;

#[repr(C)]
#[derive(Clone, Copy)]
pub(super) struct Guid {
    data1: u32,
    data2: u16,
    data3: u16,
    data4: [u8; 8],
}

#[link(name = "d3d11")]
unsafe extern "system" {
    fn D3D11CreateDevice(
        adapter: *mut c_void,
        driver_type: u32,
        software: *mut c_void,
        flags: u32,
        feature_levels: *const u32,
        feature_level_count: u32,
        sdk_version: u32,
        device: *mut *mut c_void,
        feature_level: *mut u32,
        immediate_context: *mut *mut c_void,
    ) -> i32;
}

/// RAII owner for one COM interface pointer.
#[derive(Debug)]
pub(crate) struct ComPtr {
    raw: NonNull<c_void>,
}

impl ComPtr {
    /// Takes ownership of a non-null pointer returned with one COM reference.
    pub(crate) fn from_raw(raw: *mut c_void) -> Result<Self, i32> {
        NonNull::new(raw).map_or(Err(E_POINTER), |raw| Ok(Self { raw }))
    }

    /// Returns the owned interface pointer for a synchronous COM call.
    pub(crate) const fn as_raw(&self) -> *mut c_void {
        self.raw.as_ptr()
    }

    /// Retains one additional COM reference for an asynchronous query lifetime.
    pub(crate) fn duplicate(&self) -> Self {
        type AddRef = unsafe extern "system" fn(*mut c_void) -> u32;
        // SAFETY: the owned interface has the SDK-defined IUnknown prefix and remains live here.
        let add_ref: AddRef = unsafe { vtable_method(self.raw.as_ptr(), 1) };
        // SAFETY: AddRef increments the reference count of this valid interface.
        let _ = unsafe { add_ref(self.raw.as_ptr()) };
        Self { raw: self.raw }
    }

    /// Queries one SDK interface and adopts the returned reference on success.
    pub(super) fn query_interface(&self, iid: &Guid) -> Result<Self, i32> {
        type Query = unsafe extern "system" fn(*mut c_void, *const Guid, *mut *mut c_void) -> i32;
        let mut output = core::ptr::null_mut();
        // SAFETY: the interface is live, IID points to a valid GUID, and output is writable.
        let query: Query = unsafe { vtable_method(self.raw.as_ptr(), 0) };
        // SAFETY: QueryInterface follows the IUnknown ABI and returns one owned reference on success.
        let result = unsafe { query(self.raw.as_ptr(), iid, &mut output) };
        check_output(result, output)
    }
}

impl Drop for ComPtr {
    fn drop(&mut self) {
        type Release = unsafe extern "system" fn(*mut c_void) -> u32;
        // SAFETY: the owned COM pointer has the SDK-defined IUnknown prefix and retains one reference.
        let release: Release = unsafe { vtable_method(self.raw.as_ptr(), 2) };
        // SAFETY: this object owns exactly the reference released here.
        let _ = unsafe { release(self.raw.as_ptr()) };
    }
}

/// Creates Microsoft WARP when requested, otherwise tries hardware then WARP.
pub(crate) fn create_device(force_warp: bool) -> Result<(ComPtr, ComPtr, bool), i32> {
    let drivers = if force_warp {
        [(D3D_DRIVER_TYPE_WARP, true), (0, false)]
    } else {
        [
            (D3D_DRIVER_TYPE_HARDWARE, false),
            (D3D_DRIVER_TYPE_WARP, true),
        ]
    };
    for (driver, software) in drivers {
        if driver == 0 {
            break;
        }
        let mut device = core::ptr::null_mut();
        let mut context = core::ptr::null_mut();
        let levels = [0xb000_u32, 0xa100, 0xa000];
        // SAFETY: output slots are writable, feature-level values follow d3d11.h, and no input pointer is retained.
        let result = unsafe {
            D3D11CreateDevice(
                core::ptr::null_mut(),
                driver,
                core::ptr::null_mut(),
                D3D11_CREATE_DEVICE_BGRA_SUPPORT,
                levels.as_ptr(),
                levels.len() as u32,
                D3D11_SDK_VERSION,
                &mut device,
                core::ptr::null_mut(),
                &mut context,
            )
        };
        if result >= 0 {
            let device = ComPtr::from_raw(device)?;
            let context = ComPtr::from_raw(context)?;
            return Ok((device, context, software));
        }
    }
    Err(0x8000_4005u32 as i32)
}

pub(super) fn check_output(result: i32, output: *mut c_void) -> Result<ComPtr, i32> {
    if result < 0 {
        return Err(result);
    }
    ComPtr::from_raw(output)
}

/// Reads a vtable entry whose slot and signature match the Windows SDK declaration.
pub(super) unsafe fn vtable_method<F: Copy>(this: *mut c_void, index: usize) -> F {
    // SAFETY: callers provide a live COM interface whose first field is its vtable pointer.
    let table = unsafe { *this.cast::<*const *const c_void>() };
    // SAFETY: callers only request documented methods from the interface vtable.
    let address = unsafe { *table.add(index) };
    // SAFETY: every call site specifies the exact function-pointer type declared by the SDK.
    unsafe { core::mem::transmute_copy(&address) }
}

pub(super) use vtable_method as method;

mod context;
mod damage;
mod fence;
mod present;
mod resources;

pub(crate) use context::{
    bind_blend_state, bind_composite_resources, bind_composite_shaders, bind_pixel_resource,
    bind_quad_pipeline, bind_render_target, bind_vertex_constant, clear_target, draw,
    draw_instanced, readback_rgba8,
};
pub(crate) use damage::copy_damage_region;
pub(crate) use fence::{create_event_query, end_event_query, poll_event_query};
pub(crate) use present::{
    create_composition_swap_chain, create_flip_swap_chain, current_back_buffer_index, present1,
    query_swap_chain3, swap_chain_buffer,
};
pub(crate) use resources::{
    TextureFormat, TextureUsage, create_blend_state, create_constant_buffer, create_pixel_shader,
    create_render_target_view, create_shader_resource_view, create_structured_buffer,
    create_texture, create_texture_with_pixels, create_vertex_shader,
};
