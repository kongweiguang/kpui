// @author kongweiguang

//! Immediate-context bindings and safe CPU readback from mapped staging textures.

use super::{ComPtr, E_POINTER, method};
use core::ffi::c_void;

#[repr(C)]
struct Viewport {
    top_left_x: f32,
    top_left_y: f32,
    width: f32,
    height: f32,
    min_depth: f32,
    max_depth: f32,
}

#[repr(C)]
struct MappedSubresource {
    data: *mut c_void,
    row_pitch: u32,
    depth_pitch: u32,
}

/// Binds one RTV and a physical-size viewport using SDK slots 33 and 44.
pub(crate) fn bind_render_target(context: &ComPtr, target: &ComPtr, width: u32, height: u32) {
    type SetTargets = unsafe extern "system" fn(*mut c_void, u32, *const *mut c_void, *mut c_void);
    type SetViewports = unsafe extern "system" fn(*mut c_void, u32, *const Viewport);
    let raw_target = target.as_raw();
    let viewport = Viewport {
        top_left_x: 0.0,
        top_left_y: 0.0,
        width: width as f32,
        height: height as f32,
        min_depth: 0.0,
        max_depth: 1.0,
    };
    // SAFETY: the borrowed target pointer stays owned through OMSetRenderTargets.
    let set_targets: SetTargets = unsafe { method(context.as_raw(), 33) };
    // SAFETY: one live RTV and a null depth view are valid for the output merger.
    unsafe { set_targets(context.as_raw(), 1, &raw_target, core::ptr::null_mut()) };
    // SAFETY: the initialized viewport remains valid for RSSetViewports.
    let set_viewports: SetViewports = unsafe { method(context.as_raw(), 44) };
    // SAFETY: the count and pointer describe exactly one valid viewport.
    unsafe { set_viewports(context.as_raw(), 1, &viewport) };
}

/// Clears an RTV to a premultiplied RGBA color.
pub(crate) fn clear_target(context: &ComPtr, target: &ComPtr, color: [f32; 4]) {
    type Clear = unsafe extern "system" fn(*mut c_void, *mut c_void, *const f32);
    // SAFETY: the live RTV and four-channel input match ClearRenderTargetView.
    let clear: Clear = unsafe { method(context.as_raw(), 50) };
    // SAFETY: color storage remains valid for the synchronous call.
    unsafe { clear(context.as_raw(), target.as_raw(), color.as_ptr()) };
}

/// Binds the standard `SrcOver` blend state.
pub(crate) fn bind_blend_state(context: &ComPtr, blend: &ComPtr) {
    type SetBlend = unsafe extern "system" fn(*mut c_void, *mut c_void, *const f32, u32);
    // SAFETY: blend is a live ID3D11BlendState pointer.
    let bind: SetBlend = unsafe { method(context.as_raw(), 35) };
    // SAFETY: a null blend factor selects D3D11 defaults and all sample bits are enabled.
    unsafe {
        bind(
            context.as_raw(),
            blend.as_raw(),
            core::ptr::null(),
            u32::MAX,
        );
    }
}

/// Binds the instanced quad pipeline, structured input view, and viewport constant buffer.
pub(crate) fn bind_quad_pipeline(
    context: &ComPtr,
    vertex_shader: &ComPtr,
    pixel_shader: &ComPtr,
    instance_view: &ComPtr,
    constants: &ComPtr,
) {
    type SetShader = unsafe extern "system" fn(*mut c_void, *mut c_void, *const *mut c_void, u32);
    type SetPointers = unsafe extern "system" fn(*mut c_void, u32, u32, *const *mut c_void);
    type SetTopology = unsafe extern "system" fn(*mut c_void, u32);
    let vertex = vertex_shader.as_raw();
    let pixel = pixel_shader.as_raw();
    let view = instance_view.as_raw();
    let constant = constants.as_raw();
    // SAFETY: shader objects are live and the optional class-instance list is empty.
    let set_vs: SetShader = unsafe { method(context.as_raw(), 11) };
    // SAFETY: arguments follow ID3D11DeviceContext::VSSetShader.
    unsafe { set_vs(context.as_raw(), vertex, core::ptr::null(), 0) };
    // SAFETY: shader objects are live and the optional class-instance list is empty.
    let set_ps: SetShader = unsafe { method(context.as_raw(), 9) };
    // SAFETY: arguments follow ID3D11DeviceContext::PSSetShader.
    unsafe { set_ps(context.as_raw(), pixel, core::ptr::null(), 0) };
    // SAFETY: instance SRV remains owned through the binding call.
    let set_resources: SetPointers = unsafe { method(context.as_raw(), 25) };
    // SAFETY: one valid structured SRV is bound to the VS slot zero.
    unsafe { set_resources(context.as_raw(), 0, 1, &view) };
    // SAFETY: constant buffer remains owned through the binding call.
    let set_constants: SetPointers = unsafe { method(context.as_raw(), 7) };
    // SAFETY: one valid constant buffer is bound to the VS slot zero.
    unsafe { set_constants(context.as_raw(), 0, 1, &constant) };
    // SAFETY: triangle-list is the D3D11 primitive topology value 4.
    let set_topology: SetTopology = unsafe { method(context.as_raw(), 24) };
    // SAFETY: the topology call has no pointer inputs.
    unsafe { set_topology(context.as_raw(), 4) };
}

/// Draws each structured quad record as a six-vertex instance.
pub(crate) fn draw_instanced(context: &ComPtr, instance_count: u32) {
    type DrawInstanced = unsafe extern "system" fn(*mut c_void, u32, u32, u32, u32);
    // SAFETY: the context is live and all pipeline resources have already been bound.
    let draw: DrawInstanced = unsafe { method(context.as_raw(), 21) };
    // SAFETY: each checked record generates the six vertices used by quad.hlsl.
    unsafe { draw(context.as_raw(), 6, instance_count, 0, 0) };
}

/// Binds the layer SRV and pixel-shader constant buffer for compositing.
pub(crate) fn bind_composite_resources(context: &ComPtr, view: &ComPtr, constants: &ComPtr) {
    type SetPointers = unsafe extern "system" fn(*mut c_void, u32, u32, *const *mut c_void);
    let raw_view = view.as_raw();
    // SAFETY: the layer SRV is alive for the binding call.
    let set_resources: SetPointers = unsafe { method(context.as_raw(), 8) };
    // SAFETY: one valid layer SRV is bound to the PS slot zero.
    unsafe { set_resources(context.as_raw(), 0, 1, &raw_view) };
    let raw_constant = constants.as_raw();
    // SAFETY: the constant buffer is alive for the binding call.
    let set_constants: SetPointers = unsafe { method(context.as_raw(), 16) };
    // SAFETY: one valid constant buffer is bound to the PS slot zero.
    unsafe { set_constants(context.as_raw(), 0, 1, &raw_constant) };
}

/// Binds the viewport and opacity constant buffer to the vertex shader.
pub(crate) fn bind_vertex_constant(context: &ComPtr, constants: &ComPtr) {
    type SetConstants = unsafe extern "system" fn(*mut c_void, u32, u32, *const *mut c_void);
    let raw = constants.as_raw();
    // SAFETY: the constant buffer remains owned for the duration of the call.
    let set_constants: SetConstants = unsafe { method(context.as_raw(), 7) };
    // SAFETY: one live constant buffer is bound to vertex-shader slot zero.
    unsafe { set_constants(context.as_raw(), 0, 1, &raw) };
}

/// Binds a vertex and pixel shader resource at a fixed texture slot.
pub(crate) fn bind_pixel_resource(context: &ComPtr, view: &ComPtr, slot: u32) {
    type SetResources = unsafe extern "system" fn(*mut c_void, u32, u32, *const *mut c_void);
    let raw = view.as_raw();
    // SAFETY: the SRV remains owned during the binding call.
    let set_resources: SetResources = unsafe { method(context.as_raw(), 8) };
    // SAFETY: one valid resource pointer is bound at the requested pixel-shader slot.
    unsafe { set_resources(context.as_raw(), slot, 1, &raw) };
}

/// Binds vertex and pixel shaders with no class instances.
pub(crate) fn bind_composite_shaders(
    context: &ComPtr,
    vertex_shader: &ComPtr,
    pixel_shader: &ComPtr,
) {
    type SetShader = unsafe extern "system" fn(*mut c_void, *mut c_void, *const *mut c_void, u32);
    // SAFETY: the live shader object and empty class list follow VSSetShader.
    let set_vs: SetShader = unsafe { method(context.as_raw(), 11) };
    // SAFETY: the vertex shader is retained by the pipeline during this call.
    unsafe {
        set_vs(
            context.as_raw(),
            vertex_shader.as_raw(),
            core::ptr::null(),
            0,
        );
    }
    // SAFETY: the live shader object and empty class list follow PSSetShader.
    let set_ps: SetShader = unsafe { method(context.as_raw(), 9) };
    // SAFETY: the pixel shader is retained by the pipeline during this call.
    unsafe {
        set_ps(
            context.as_raw(),
            pixel_shader.as_raw(),
            core::ptr::null(),
            0,
        );
    }
}

/// Draws a fullscreen six-vertex composite primitive.
pub(crate) fn draw(context: &ComPtr) {
    type Draw = unsafe extern "system" fn(*mut c_void, u32, u32);
    // SAFETY: the caller bound the full-screen composite pipeline to this live context.
    let draw: Draw = unsafe { method(context.as_raw(), 13) };
    // SAFETY: six vertices starting at zero form the shader-generated full-screen quad.
    unsafe { draw(context.as_raw(), 6, 0) };
}

/// Copies a target to staging storage and returns row-pitch-normalized RGBA8 pixels.
pub(crate) fn readback_rgba8(
    context: &ComPtr,
    source: &ComPtr,
    staging: &ComPtr,
    width: u32,
    height: u32,
) -> Result<Vec<u8>, i32> {
    type Copy = unsafe extern "system" fn(*mut c_void, *mut c_void, *mut c_void);
    type Map = unsafe extern "system" fn(
        *mut c_void,
        *mut c_void,
        u32,
        u32,
        u32,
        *mut MappedSubresource,
    ) -> i32;
    let row_bytes = usize::try_from(width)
        .map_err(|_| E_POINTER)?
        .checked_mul(4)
        .ok_or(E_POINTER)?;
    let total = row_bytes
        .checked_mul(usize::try_from(height).map_err(|_| E_POINTER)?)
        .ok_or(E_POINTER)?;
    // SAFETY: source and staging are live resources with matching texture descriptions.
    let copy: Copy = unsafe { method(context.as_raw(), 47) };
    // SAFETY: CopyResource receives valid resource interfaces and is synchronous on this context.
    unsafe { copy(context.as_raw(), staging.as_raw(), source.as_raw()) };
    let mut mapped = MappedSubresource {
        data: core::ptr::null_mut(),
        row_pitch: 0,
        depth_pitch: 0,
    };
    // SAFETY: staging map output storage is writable and the resource was created CPU-readable.
    let map: Map = unsafe { method(context.as_raw(), 14) };
    // SAFETY: subresource zero and D3D11_MAP_READ match the staging texture contract.
    let result = unsafe { map(context.as_raw(), staging.as_raw(), 0, 1, 0, &mut mapped) };
    if result < 0 {
        return Err(result);
    }
    copy_mapped_rows(context, staging, mapped, height, row_bytes, total)
}

fn copy_mapped_rows(
    context: &ComPtr,
    staging: &ComPtr,
    mapped: MappedSubresource,
    height: u32,
    row_bytes: usize,
    total: usize,
) -> Result<Vec<u8>, i32> {
    type Unmap = unsafe extern "system" fn(*mut c_void, *mut c_void, u32);
    let mut output = vec![0; total];
    let valid = !mapped.data.is_null()
        && usize::try_from(mapped.row_pitch).is_ok_and(|pitch| pitch >= row_bytes);
    if valid {
        for row in 0..height as usize {
            let input_offset = row * mapped.row_pitch as usize;
            let output_offset = row * row_bytes;
            // SAFETY: a successful Map exposes at least row_pitch bytes for each described texture row.
            let source = unsafe {
                core::slice::from_raw_parts(mapped.data.cast::<u8>().add(input_offset), row_bytes)
            };
            output[output_offset..output_offset + row_bytes].copy_from_slice(source);
        }
    }
    // SAFETY: ID3D11DeviceContext::Map succeeded for this exact staging subresource.
    let unmap: Unmap = unsafe { method(context.as_raw(), 15) };
    // SAFETY: the staging resource is unmapped exactly once after the successful map.
    unsafe { unmap(context.as_raw(), staging.as_raw(), 0) };
    if valid { Ok(output) } else { Err(E_POINTER) }
}
