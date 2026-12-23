// @author kongweiguang

//! D3D11 region copy used to apply `BufferAgeRing` damage to persistent targets.

use super::{ComPtr, method};
use core::ffi::c_void;
use kpui_scene::DamageRect;

#[repr(C)]
struct Box3d {
    left: u32,
    top: u32,
    front: u32,
    right: u32,
    bottom: u32,
    back: u32,
}

/// Copies one clipped physical-pixel rectangle between matching RGBA8 textures.
pub(crate) fn copy_damage_region(
    context: &ComPtr,
    destination: &ComPtr,
    source: &ComPtr,
    rect: DamageRect,
) -> Result<(), i32> {
    if rect.is_empty() || rect.x0 < 0 || rect.y0 < 0 {
        return Ok(());
    }
    type CopyRegion = unsafe extern "system" fn(
        *mut c_void,
        *mut c_void,
        u32,
        u32,
        u32,
        u32,
        *mut c_void,
        u32,
        *const Box3d,
    );
    let bounds = Box3d {
        left: rect.x0 as u32,
        top: rect.y0 as u32,
        front: 0,
        right: rect.x1 as u32,
        bottom: rect.y1 as u32,
        back: 1,
    };
    // SAFETY: the live immediate-context vtable uses slot 46 for CopySubresourceRegion.
    let copy: CopyRegion = unsafe { method(context.as_raw(), 46) };
    // SAFETY: destination/source are compatible RGBA8 textures and the clipped box is nonempty.
    unsafe {
        copy(
            context.as_raw(),
            destination.as_raw(),
            0,
            bounds.left,
            bounds.top,
            0,
            source.as_raw(),
            0,
            &bounds,
        );
    };
    Ok(())
}
