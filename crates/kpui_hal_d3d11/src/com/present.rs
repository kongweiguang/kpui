// @author kongweiguang

//! DXGI flip-sequential swapchain creation and Present1 boundary.

use super::{ComPtr, Guid, check_output, method};
use core::ffi::c_void;

const DXGI_FORMAT_R8G8B8A8_UNORM: u32 = 28;
const DXGI_USAGE_RENDER_TARGET_OUTPUT: u32 = 0x20;
const DXGI_SWAP_EFFECT_FLIP_SEQUENTIAL: u32 = 3;
const DXGI_ALPHA_MODE_PREMULTIPLIED: u32 = 1;
const E_INVALIDARG: i32 = 0x8007_0057u32 as i32;
const IID_IDXGI_FACTORY2: Guid = Guid {
    data1: 0x50c8_3a1c,
    data2: 0xe072,
    data3: 0x4c48,
    data4: [0x87, 0xb0, 0x36, 0x30, 0xfa, 0x36, 0xa6, 0xd0],
};
const IID_ID3D11_TEXTURE2D: Guid = Guid {
    data1: 0x6f15_aaf2,
    data2: 0xd208,
    data3: 0x4e89,
    data4: [0x9a, 0xb4, 0x48, 0x95, 0x35, 0xd3, 0x4f, 0x9c],
};

#[repr(C)]
struct SwapChainDesc1 {
    width: u32,
    height: u32,
    format: u32,
    stereo: i32,
    sample_count: u32,
    sample_quality: u32,
    buffer_usage: u32,
    buffer_count: u32,
    scaling: u32,
    swap_effect: u32,
    alpha_mode: u32,
    flags: u32,
}

#[repr(C)]
struct Rect {
    left: i32,
    top: i32,
    right: i32,
    bottom: i32,
}

#[repr(C)]
struct Point {
    x: i32,
    y: i32,
}

#[repr(C)]
struct PresentParameters {
    dirty_rect_count: u32,
    dirty_rects: *const Rect,
    scroll_rect: *const Rect,
    scroll_offset: *const Point,
}

#[link(name = "dxgi")]
unsafe extern "system" {
    fn CreateDXGIFactory2(flags: u32, iid: *const Guid, factory: *mut *mut c_void) -> i32;
}

/// Creates a two-buffer premultiplied-alpha flip-sequential swapchain for a host window.
pub(crate) fn create_flip_swap_chain(
    device: &ComPtr,
    hwnd: *mut c_void,
    width: u32,
    height: u32,
) -> Result<ComPtr, i32> {
    type CreateSwapChain = unsafe extern "system" fn(
        *mut c_void,
        *mut c_void,
        *mut c_void,
        *const SwapChainDesc1,
        *const c_void,
        *mut c_void,
        *mut *mut c_void,
    ) -> i32;
    if width == 0 || height == 0 || hwnd.is_null() {
        return Err(E_INVALIDARG);
    }
    let mut factory_raw = core::ptr::null_mut();
    // SAFETY: the SDK IID is valid and factory output points to writable local storage.
    let result = unsafe { CreateDXGIFactory2(0, &IID_IDXGI_FACTORY2, &mut factory_raw) };
    let factory = check_output(result, factory_raw)?;
    let description = SwapChainDesc1 {
        width,
        height,
        format: DXGI_FORMAT_R8G8B8A8_UNORM,
        stereo: 0,
        sample_count: 1,
        sample_quality: 0,
        buffer_usage: DXGI_USAGE_RENDER_TARGET_OUTPUT,
        buffer_count: 2,
        scaling: 0,
        swap_effect: DXGI_SWAP_EFFECT_FLIP_SEQUENTIAL,
        alpha_mode: DXGI_ALPHA_MODE_PREMULTIPLIED,
        flags: 0,
    };
    let mut swap_chain = core::ptr::null_mut();
    // SAFETY: the factory interface is live and slot 15 is CreateSwapChainForHwnd per dxgi1_2.h.
    let create: CreateSwapChain = unsafe { method(factory.as_raw(), 15) };
    // SAFETY: HWND is borrowed from its owning host; all descriptors and output storage remain valid through creation.
    let result = unsafe {
        create(
            factory.as_raw(),
            device.as_raw(),
            hwnd,
            &description,
            core::ptr::null(),
            core::ptr::null_mut(),
            &mut swap_chain,
        )
    };
    check_output(result, swap_chain)
}

/// Creates a two-buffer premultiplied-alpha flip-sequential composition swapchain.
pub(crate) fn create_composition_swap_chain(
    device: &ComPtr,
    width: u32,
    height: u32,
) -> Result<ComPtr, i32> {
    type CreateSwapChain = unsafe extern "system" fn(
        *mut c_void,
        *mut c_void,
        *const SwapChainDesc1,
        *mut c_void,
        *mut *mut c_void,
    ) -> i32;
    if width == 0 || height == 0 {
        return Err(E_INVALIDARG);
    }
    let mut factory_raw = core::ptr::null_mut();
    // SAFETY: the SDK IID is valid and factory output points to writable local storage.
    let result = unsafe { CreateDXGIFactory2(0, &IID_IDXGI_FACTORY2, &mut factory_raw) };
    let factory = check_output(result, factory_raw)?;
    let description = SwapChainDesc1 {
        width,
        height,
        format: DXGI_FORMAT_R8G8B8A8_UNORM,
        stereo: 0,
        sample_count: 1,
        sample_quality: 0,
        buffer_usage: DXGI_USAGE_RENDER_TARGET_OUTPUT,
        buffer_count: 2,
        scaling: 0,
        swap_effect: DXGI_SWAP_EFFECT_FLIP_SEQUENTIAL,
        alpha_mode: DXGI_ALPHA_MODE_PREMULTIPLIED,
        flags: 0,
    };
    let mut swap_chain = core::ptr::null_mut();
    // SAFETY: IDXGIFactory2::CreateSwapChainForComposition is slot 24 in dxgi1_2.h.
    let create: CreateSwapChain = unsafe { method(factory.as_raw(), 24) };
    // SAFETY: the device, descriptor, and output storage remain live for the synchronous call.
    let result = unsafe {
        create(
            factory.as_raw(),
            device.as_raw(),
            &description,
            core::ptr::null_mut(),
            &mut swap_chain,
        )
    };
    check_output(result, swap_chain)
}

const IID_IDXGI_SWAP_CHAIN3: Guid = Guid {
    data1: 0x94d9_9bdb,
    data2: 0xf1f8,
    data3: 0x4ab0,
    data4: [0xb2, 0x36, 0x7d, 0xa0, 0x17, 0x0e, 0xda, 0xb1],
};

/// Queries the inherited `IDXGISwapChain3` interface required for current-buffer age tracking.
pub(crate) fn query_swap_chain3(swap_chain: &ComPtr) -> Result<ComPtr, i32> {
    swap_chain.query_interface(&IID_IDXGI_SWAP_CHAIN3)
}

/// Queries `IDXGISwapChain3::GetCurrentBackBufferIndex` at `dxgi1_4.h` vtable slot 36.
pub(crate) fn current_back_buffer_index(swap_chain3: &ComPtr) -> u32 {
    type GetIndex = unsafe extern "system" fn(*mut c_void) -> u32;
    // SAFETY: IDXGISwapChain3 is a live COM interface and slot 36 is declared by dxgi1_4.h.
    let get_index: GetIndex = unsafe { method(swap_chain3.as_raw(), 36) };
    // SAFETY: GetCurrentBackBufferIndex has no arguments beyond the interface pointer.
    unsafe { get_index(swap_chain3.as_raw()) }
}

/// Returns a borrowed swapchain backbuffer as an owned `ID3D11Texture2D` reference.
pub(crate) fn swap_chain_buffer(swap_chain: &ComPtr, buffer_index: u32) -> Result<ComPtr, i32> {
    type GetBuffer =
        unsafe extern "system" fn(*mut c_void, u32, *const Guid, *mut *mut c_void) -> i32;
    let mut output = core::ptr::null_mut();
    // SAFETY: IDXGISwapChain1::GetBuffer is slot 9 in dxgi1_2.h and IID identifies ID3D11Texture2D.
    let get_buffer: GetBuffer = unsafe { method(swap_chain.as_raw(), 9) };
    // SAFETY: the SDK IID and writable output slot satisfy GetBuffer; the returned reference is adopted by ComPtr.
    let result = unsafe {
        get_buffer(
            swap_chain.as_raw(),
            buffer_index,
            &IID_ID3D11_TEXTURE2D,
            &mut output,
        )
    };
    check_output(result, output)
}

/// Calls `IDXGISwapChain1::Present1` using SDK slot 22 and checked dirty-rectangle storage.
pub(crate) fn present1(swap_chain: &ComPtr, dirty_rects: &[(i32, i32, i32, i32)]) -> i32 {
    type Present1 =
        unsafe extern "system" fn(*mut c_void, u32, u32, *const PresentParameters) -> i32;
    let Ok(dirty_rect_count) = u32::try_from(dirty_rects.len()) else {
        return E_INVALIDARG;
    };
    let native: Vec<Rect> = dirty_rects
        .iter()
        .map(|&(left, top, right, bottom)| Rect {
            left,
            top,
            right,
            bottom,
        })
        .collect();
    let parameters = PresentParameters {
        dirty_rect_count,
        dirty_rects: if native.is_empty() {
            core::ptr::null()
        } else {
            native.as_ptr()
        },
        scroll_rect: core::ptr::null(),
        scroll_offset: core::ptr::null(),
    };
    // SAFETY: Present1 is slot 22 in dxgi1_2.h and its native rect slice remains alive for the call.
    let present: Present1 = unsafe { method(swap_chain.as_raw(), 22) };
    // SAFETY: parameters reference valid storage and interval/flags are in the DXGI contract.
    unsafe { present(swap_chain.as_raw(), 1, 0, &parameters) }
}
