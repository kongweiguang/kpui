// @author kongweiguang

//! D3D11 device resource descriptors and AOT state creation.

use super::{ComPtr, E_POINTER, check_output, method};
use core::ffi::c_void;

const D3D11_BIND_CONSTANT_BUFFER: u32 = 0x4;
const D3D11_BIND_SHADER_RESOURCE: u32 = 0x8;
const D3D11_BIND_RENDER_TARGET: u32 = 0x20;
const D3D11_RESOURCE_MISC_BUFFER_STRUCTURED: u32 = 0x40;
const D3D11_CPU_ACCESS_READ: u32 = 0x20_000;
const D3D11_USAGE_DEFAULT: u32 = 0;
const D3D11_USAGE_STAGING: u32 = 3;
const DXGI_FORMAT_R8_UNORM: u32 = 61;
const DXGI_FORMAT_R8G8B8A8_UNORM: u32 = 28;

#[repr(C)]
struct Texture2dDesc {
    width: u32,
    height: u32,
    mip_levels: u32,
    array_size: u32,
    format: u32,
    sample_count: u32,
    sample_quality: u32,
    usage: u32,
    bind_flags: u32,
    cpu_access_flags: u32,
    misc_flags: u32,
}

#[repr(C)]
struct BufferDesc {
    byte_width: u32,
    usage: u32,
    bind_flags: u32,
    cpu_access_flags: u32,
    misc_flags: u32,
    structure_byte_stride: u32,
}

#[repr(C)]
struct SubresourceData {
    system_memory: *const c_void,
    system_memory_pitch: u32,
    system_memory_slice_pitch: u32,
}

#[repr(C)]
struct ShaderResourceViewDesc {
    format: u32,
    view_dimension: u32,
    data: [u32; 4],
}

#[repr(C)]
#[derive(Clone, Copy)]
struct RenderTargetBlendDesc {
    blend_enable: i32,
    src_blend: u32,
    dest_blend: u32,
    blend_op: u32,
    src_blend_alpha: u32,
    dest_blend_alpha: u32,
    blend_op_alpha: u32,
    write_mask: u8,
    padding: [u8; 3],
}

#[repr(C)]
struct BlendDesc {
    alpha_to_coverage_enable: i32,
    independent_blend_enable: i32,
    render_targets: [RenderTargetBlendDesc; 8],
}

/// D3D11 texture channel layout requested from the device.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum TextureFormat {
    R8,
    Rgba8,
}

/// D3D11 texture usage selected at allocation time.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum TextureUsage {
    RenderTarget,
    DefaultShaderResource,
    Staging,
}

/// Creates a checked R8 or RGBA8 texture with requested default or staging usage.
pub(crate) fn create_texture(
    device: &ComPtr,
    width: u32,
    height: u32,
    format: TextureFormat,
    usage: TextureUsage,
) -> Result<ComPtr, i32> {
    create_texture_with_data(device, width, height, format, usage, None)
}

/// Creates a default GPU texture and uploads one tightly packed initial subresource.
pub(crate) fn create_texture_with_pixels(
    device: &ComPtr,
    width: u32,
    height: u32,
    format: TextureFormat,
    pixels: &[u8],
) -> Result<ComPtr, i32> {
    let channels = if format == TextureFormat::R8 {
        1usize
    } else {
        4
    };
    let row_pitch = usize::try_from(width)
        .ok()
        .and_then(|value| value.checked_mul(channels))
        .ok_or(E_POINTER)?;
    let expected = row_pitch
        .checked_mul(usize::try_from(height).map_err(|_| E_POINTER)?)
        .ok_or(E_POINTER)?;
    if pixels.len() != expected || expected == 0 {
        return Err(E_POINTER);
    }
    create_texture_with_data(
        device,
        width,
        height,
        format,
        TextureUsage::DefaultShaderResource,
        Some((pixels, u32::try_from(row_pitch).map_err(|_| E_POINTER)?)),
    )
}

fn create_texture_with_data(
    device: &ComPtr,
    width: u32,
    height: u32,
    format: TextureFormat,
    usage: TextureUsage,
    pixels: Option<(&[u8], u32)>,
) -> Result<ComPtr, i32> {
    type CreateTexture = unsafe extern "system" fn(
        *mut c_void,
        *const Texture2dDesc,
        *const SubresourceData,
        *mut *mut c_void,
    ) -> i32;
    let initial = pixels.map(|(bytes, pitch)| SubresourceData {
        system_memory: bytes.as_ptr().cast(),
        system_memory_pitch: pitch,
        system_memory_slice_pitch: pitch.saturating_mul(height),
    });
    let description = Texture2dDesc {
        width,
        height,
        mip_levels: 1,
        array_size: 1,
        format: match format {
            TextureFormat::R8 => DXGI_FORMAT_R8_UNORM,
            TextureFormat::Rgba8 => DXGI_FORMAT_R8G8B8A8_UNORM,
        },
        sample_count: 1,
        sample_quality: 0,
        usage: if usage == TextureUsage::Staging {
            D3D11_USAGE_STAGING
        } else {
            D3D11_USAGE_DEFAULT
        },
        bind_flags: match usage {
            TextureUsage::RenderTarget => D3D11_BIND_RENDER_TARGET | D3D11_BIND_SHADER_RESOURCE,
            TextureUsage::DefaultShaderResource => D3D11_BIND_SHADER_RESOURCE,
            TextureUsage::Staging => 0,
        },
        cpu_access_flags: if usage == TextureUsage::Staging {
            D3D11_CPU_ACCESS_READ
        } else {
            0
        },
        misc_flags: 0,
    };
    let mut output = core::ptr::null_mut();
    // SAFETY: the descriptor is initialized and the optional byte slice stays borrowed through creation.
    let create: CreateTexture = unsafe { method(device.as_raw(), 5) };
    // SAFETY: the descriptor, optional initial data, and output slot follow CreateTexture2D's ABI.
    let result = unsafe {
        create(
            device.as_raw(),
            &description,
            initial
                .as_ref()
                .map_or(core::ptr::null(), core::ptr::from_ref),
            &mut output,
        )
    };
    check_output(result, output)
}

/// Creates the default render-target view for a compatible texture.
pub(crate) fn create_render_target_view(device: &ComPtr, texture: &ComPtr) -> Result<ComPtr, i32> {
    type CreateView =
        unsafe extern "system" fn(*mut c_void, *mut c_void, *const c_void, *mut *mut c_void) -> i32;
    let mut output = core::ptr::null_mut();
    // SAFETY: texture is a live ID3D11Resource-compatible interface and output is writable.
    let create: CreateView = unsafe { method(device.as_raw(), 9) };
    // SAFETY: a null descriptor asks D3D11 for the full compatible resource view.
    let result = unsafe {
        create(
            device.as_raw(),
            texture.as_raw(),
            core::ptr::null(),
            &mut output,
        )
    };
    check_output(result, output)
}

/// Creates a default SRV or a structured-buffer view with the supplied element count.
pub(crate) fn create_shader_resource_view(
    device: &ComPtr,
    resource: &ComPtr,
    structured_elements: Option<u32>,
) -> Result<ComPtr, i32> {
    type CreateView = unsafe extern "system" fn(
        *mut c_void,
        *mut c_void,
        *const ShaderResourceViewDesc,
        *mut *mut c_void,
    ) -> i32;
    let description = structured_elements.map(|count| ShaderResourceViewDesc {
        format: 0,
        view_dimension: 1,
        data: [0, count, 0, 0],
    });
    let mut output = core::ptr::null_mut();
    // SAFETY: resource and optional view descriptor stay alive during the call; output is writable.
    let create: CreateView = unsafe { method(device.as_raw(), 7) };
    // SAFETY: null requests the default texture view; structured buffers use the explicit BUFFER descriptor.
    let result = unsafe {
        create(
            device.as_raw(),
            resource.as_raw(),
            description
                .as_ref()
                .map_or(core::ptr::null(), core::ptr::from_ref),
            &mut output,
        )
    };
    check_output(result, output)
}

/// Creates an immutable structured buffer and its read-only SRV.
pub(crate) fn create_structured_buffer(
    device: &ComPtr,
    bytes: &[u8],
    stride: u32,
) -> Result<(ComPtr, ComPtr), i32> {
    type CreateBuffer = unsafe extern "system" fn(
        *mut c_void,
        *const BufferDesc,
        *const SubresourceData,
        *mut *mut c_void,
    ) -> i32;
    let byte_width = u32::try_from(bytes.len()).map_err(|_| E_POINTER)?;
    if byte_width == 0 || stride == 0 || byte_width % stride != 0 {
        return Err(E_POINTER);
    }
    let description = BufferDesc {
        byte_width,
        usage: D3D11_USAGE_DEFAULT,
        bind_flags: D3D11_BIND_SHADER_RESOURCE,
        cpu_access_flags: 0,
        misc_flags: D3D11_RESOURCE_MISC_BUFFER_STRUCTURED,
        structure_byte_stride: stride,
    };
    let initial = SubresourceData {
        system_memory: bytes.as_ptr().cast(),
        system_memory_pitch: 0,
        system_memory_slice_pitch: 0,
    };
    let mut output = core::ptr::null_mut();
    // SAFETY: bytes spans the declared nonzero buffer size until the synchronous creation call returns.
    let create: CreateBuffer = unsafe { method(device.as_raw(), 3) };
    // SAFETY: descriptor, input bytes, and output slot satisfy ID3D11Device::CreateBuffer.
    let result = unsafe { create(device.as_raw(), &description, &initial, &mut output) };
    let buffer = check_output(result, output)?;
    let view = create_shader_resource_view(device, &buffer, Some(byte_width / stride))?;
    Ok((buffer, view))
}

/// Creates a 16-byte-aligned constant buffer from a caller-owned byte slice.
pub(crate) fn create_constant_buffer(device: &ComPtr, bytes: &[u8]) -> Result<ComPtr, i32> {
    type CreateBuffer = unsafe extern "system" fn(
        *mut c_void,
        *const BufferDesc,
        *const SubresourceData,
        *mut *mut c_void,
    ) -> i32;
    let byte_width = u32::try_from(bytes.len()).map_err(|_| E_POINTER)?;
    if byte_width == 0 || byte_width % 16 != 0 {
        return Err(E_POINTER);
    }
    let description = BufferDesc {
        byte_width,
        usage: D3D11_USAGE_DEFAULT,
        bind_flags: D3D11_BIND_CONSTANT_BUFFER,
        cpu_access_flags: 0,
        misc_flags: 0,
        structure_byte_stride: 0,
    };
    let initial = SubresourceData {
        system_memory: bytes.as_ptr().cast(),
        system_memory_pitch: 0,
        system_memory_slice_pitch: 0,
    };
    let mut output = core::ptr::null_mut();
    // SAFETY: bytes remains borrowed throughout the synchronous creation call.
    let create: CreateBuffer = unsafe { method(device.as_raw(), 3) };
    // SAFETY: size, descriptor, initial data, and output follow the constant-buffer contract.
    let result = unsafe { create(device.as_raw(), &description, &initial, &mut output) };
    check_output(result, output)
}

/// Creates a vertex shader from validated D3D bytecode.
pub(crate) fn create_vertex_shader(device: &ComPtr, bytecode: &[u8]) -> Result<ComPtr, i32> {
    create_shader(device, bytecode, 12)
}

/// Creates a pixel shader from validated D3D bytecode.
pub(crate) fn create_pixel_shader(device: &ComPtr, bytecode: &[u8]) -> Result<ComPtr, i32> {
    create_shader(device, bytecode, 15)
}

fn create_shader(device: &ComPtr, bytecode: &[u8], slot: usize) -> Result<ComPtr, i32> {
    type CreateShader = unsafe extern "system" fn(
        *mut c_void,
        *const c_void,
        usize,
        *mut c_void,
        *mut *mut c_void,
    ) -> i32;
    let mut output = core::ptr::null_mut();
    // SAFETY: bytecode remains valid for the synchronous shader creation call.
    let create: CreateShader = unsafe { method(device.as_raw(), slot) };
    // SAFETY: bytecode pointer, length, and output slot follow the SDK shader creation ABI.
    let result = unsafe {
        create(
            device.as_raw(),
            bytecode.as_ptr().cast(),
            bytecode.len(),
            core::ptr::null_mut(),
            &mut output,
        )
    };
    check_output(result, output)
}

/// Creates standard premultiplied `SrcOver` and ClearType RGB-only blend states.
pub(crate) fn create_blend_state(device: &ComPtr, clear_type: bool) -> Result<ComPtr, i32> {
    type CreateBlend =
        unsafe extern "system" fn(*mut c_void, *const BlendDesc, *mut *mut c_void) -> i32;
    let target = if clear_type {
        RenderTargetBlendDesc {
            blend_enable: 1,
            src_blend: 16,
            dest_blend: 17,
            blend_op: 1,
            src_blend_alpha: 1,
            dest_blend_alpha: 2,
            blend_op_alpha: 1,
            write_mask: 0x07,
            padding: [0; 3],
        }
    } else {
        RenderTargetBlendDesc {
            blend_enable: 1,
            src_blend: 2,
            dest_blend: 6,
            blend_op: 1,
            src_blend_alpha: 2,
            dest_blend_alpha: 6,
            blend_op_alpha: 1,
            write_mask: 0x0f,
            padding: [0; 3],
        }
    };
    let description = BlendDesc {
        alpha_to_coverage_enable: 0,
        independent_blend_enable: 0,
        render_targets: [target; 8],
    };
    let mut output = core::ptr::null_mut();
    // SAFETY: the initialized blend descriptor remains alive for the synchronous call.
    let create: CreateBlend = unsafe { method(device.as_raw(), 20) };
    // SAFETY: descriptor and output slot match ID3D11Device::CreateBlendState.
    let result = unsafe { create(device.as_raw(), &description, &mut output) };
    check_output(result, output)
}
