// @author kongweiguang

#![allow(
    unsafe_code,
    reason = "This headless module owns the audited D3D11 rasterizer and SRV binding calls."
)]

//! Native target ownership and atlas generation replacement.

const E_INVALIDARG: i32 = 0x8007_0057u32 as i32;

use core::ffi::c_void;

use self::render::{PlanInput, execute_plan};
use super::super::com::{
    ComPtr, TextureFormat, TextureUsage, create_render_target_view, create_shader_resource_view,
    create_texture, create_texture_with_pixels, readback_rgba8,
};
use super::super::device::NativeDevice;
use super::super::pipelines::PipelineSet;
use kpui_scene::{DamageSet, FramePlan};

mod render;
mod tables;
mod upload;

#[cfg(test)]
mod tests;

#[derive(Debug)]
pub(super) struct RenderTarget {
    pub(super) texture: ComPtr,
    pub(super) view: ComPtr,
    pub(super) shader_view: ComPtr,
}

#[derive(Debug)]
pub(super) struct AtlasPage {
    pub(super) generation: u32,
    pub(super) width: u32,
    pub(super) height: u32,
    pub(super) format: TextureFormat,
    pub(super) view: ComPtr,
}

/// Owns the WARP-capable device, all core pipelines, atlas pages, and staging target.
#[derive(Debug)]
pub(crate) struct NativeHeadlessTarget {
    pub(crate) device: NativeDevice,
    pipelines: PipelineSet,
    scissor_state: ComPtr,
    target: RenderTarget,
    staging: ComPtr,
    width: u32,
    height: u32,
    initialized: bool,
    glyph_pages: Vec<(u16, AtlasPage)>,
    sprite_pages: Vec<(u16, AtlasPage)>,
}

impl NativeHeadlessTarget {
    /// Allocates a real D3D11 target and CPU-readable staging texture.
    pub(crate) fn new(width: u32, height: u32, force_warp: bool) -> Result<Self, i32> {
        let device = NativeDevice::create(force_warp)?;
        let pipelines = PipelineSet::new(&device.device)?;
        let scissor_state = create_scissor_rasterizer(&device.device)?;
        let target = create_target(&device, width, height)?;
        let staging = create_texture(
            &device.device,
            width,
            height,
            TextureFormat::Rgba8,
            TextureUsage::Staging,
        )?;
        Ok(Self {
            device,
            pipelines,
            scissor_state,
            target,
            staging,
            width,
            height,
            initialized: false,
            glyph_pages: Vec::new(),
            sprite_pages: Vec::new(),
        })
    }

    /// Replaces one grayscale page after its new GPU resource is fully allocated.
    pub(crate) fn upload_glyph_page(
        &mut self,
        page: u16,
        generation: u32,
        width: u32,
        height: u32,
        pixels: &[u8],
    ) -> Result<(), i32> {
        let next = upload_page(
            &self.device,
            generation,
            width,
            height,
            pixels,
            TextureFormat::R8,
        )?;
        replace_page(&mut self.glyph_pages, page, next)
    }

    /// Replaces one premultiplied color page at a strictly newer page generation.
    pub(crate) fn upload_sprite_page(
        &mut self,
        page: u16,
        generation: u32,
        width: u32,
        height: u32,
        pixels: &[u8],
    ) -> Result<(), i32> {
        let next = upload_page(
            &self.device,
            generation,
            width,
            height,
            pixels,
            TextureFormat::Rgba8,
        )?;
        replace_page(&mut self.sprite_pages, page, next)
    }

    /// Executes the plan through the AOT pipelines and performs a staging readback.
    pub(crate) fn render(&mut self, plan: &FramePlan) -> Result<Vec<u8>, i32> {
        self.render_only(plan)?;
        self.readback()
    }

    /// Applies resolved damage and returns the resulting persistent-target pixels.
    pub(crate) fn render_with_damage(
        &mut self,
        plan: &FramePlan,
        damage: DamageSet,
    ) -> Result<Vec<u8>, i32> {
        self.render_damage_only(plan, damage)?;
        self.readback()
    }

    /// Applies `BufferAgeRing` damage to the persistent offscreen texture without mapping it.
    pub(crate) fn render_damage_only(
        &mut self,
        plan: &FramePlan,
        damage: DamageSet,
    ) -> Result<(), i32> {
        let DamageSet::Partial(rects) = damage else {
            return self.render_only(plan);
        };
        if !self.initialized {
            return self.render_only(plan);
        }
        let scratch = create_target(&self.device, self.width, self.height)?;
        execute_plan(PlanInput {
            device: &self.device,
            pipelines: &self.pipelines,
            scissor_state: &self.scissor_state,
            root_view: &scratch.view,
            glyph_pages: &self.glyph_pages,
            sprite_pages: &self.sprite_pages,
            plan,
            width: self.width,
            height: self.height,
        })?;
        for rect in rects {
            let clipped = rect.clip_to_viewport(self.width as i32, self.height as i32);
            crate::com::copy_damage_region(
                &self.device.context,
                &self.target.texture,
                &scratch.texture,
                clipped,
            )?;
        }
        self.initialized = true;
        Ok(())
    }

    /// Copies only resolved dirty rectangles into the currently selected DXGI backbuffer.
    pub(crate) fn copy_damage_to(
        &self,
        destination: &ComPtr,
        damage: &DamageSet,
    ) -> Result<(), i32> {
        let rects = match damage {
            DamageSet::FullInvalid(rect) => core::slice::from_ref(rect),
            DamageSet::Partial(rects) => rects,
        };
        for rect in rects {
            let clipped = rect.clip_to_viewport(self.width as i32, self.height as i32);
            crate::com::copy_damage_region(
                &self.device.context,
                destination,
                &self.target.texture,
                clipped,
            )?;
        }
        Ok(())
    }

    fn readback(&self) -> Result<Vec<u8>, i32> {
        readback_rgba8(
            &self.device.context,
            &self.target.texture,
            &self.staging,
            self.width,
            self.height,
        )
    }

    /// Renders the full plan into the persistent target before partial updates are allowed.
    pub(crate) fn render_only(&mut self, plan: &FramePlan) -> Result<(), i32> {
        execute_plan(PlanInput {
            device: &self.device,
            pipelines: &self.pipelines,
            scissor_state: &self.scissor_state,
            root_view: &self.target.view,
            glyph_pages: &self.glyph_pages,
            sprite_pages: &self.sprite_pages,
            plan,
            width: self.width,
            height: self.height,
        })?;
        self.initialized = true;
        Ok(())
    }
}

pub(super) fn upload_page(
    device: &NativeDevice,
    generation: u32,
    width: u32,
    height: u32,
    pixels: &[u8],
    format: TextureFormat,
) -> Result<AtlasPage, i32> {
    if generation == 0 || width == 0 || height == 0 || width > 16_384 || height > 16_384 {
        return Err(E_INVALIDARG);
    }
    let texture = create_texture_with_pixels(&device.device, width, height, format, pixels)?;
    let view = create_shader_resource_view(&device.device, &texture, None)?;
    Ok(AtlasPage {
        generation,
        width,
        height,
        format,
        view,
    })
}

pub(super) fn replace_page(
    pages: &mut Vec<(u16, AtlasPage)>,
    page: u16,
    next: AtlasPage,
) -> Result<(), i32> {
    if let Some((_, current)) = pages.iter().find(|(id, _)| *id == page)
        && next.generation <= current.generation
    {
        return Err(E_INVALIDARG);
    }
    if let Some((_, current)) = pages.iter_mut().find(|(id, _)| *id == page) {
        *current = next;
    } else {
        pages.push((page, next));
    }
    Ok(())
}

pub(super) fn create_target(
    device: &NativeDevice,
    width: u32,
    height: u32,
) -> Result<RenderTarget, i32> {
    let texture = create_texture(
        &device.device,
        width,
        height,
        TextureFormat::Rgba8,
        TextureUsage::RenderTarget,
    )?;
    let view = create_render_target_view(&device.device, &texture)?;
    let shader_view = create_shader_resource_view(&device.device, &texture, None)?;
    Ok(RenderTarget {
        texture,
        view,
        shader_view,
    })
}

#[repr(C)]
struct RasterizerDesc {
    fill_mode: u32,
    cull_mode: u32,
    front_counter_clockwise: i32,
    depth_bias: i32,
    depth_bias_clamp: f32,
    slope_scaled_depth_bias: f32,
    depth_clip_enable: i32,
    scissor_enable: i32,
    multisample_enable: i32,
    antialiased_line_enable: i32,
}

/// Creates the single rasterizer state used by every headless target and layer.
fn create_scissor_rasterizer(device: &ComPtr) -> Result<ComPtr, i32> {
    type CreateRasterizerState =
        unsafe extern "system" fn(*mut c_void, *const RasterizerDesc, *mut *mut c_void) -> i32;
    let description = RasterizerDesc {
        fill_mode: 3,
        cull_mode: 1,
        front_counter_clockwise: 0,
        depth_bias: 0,
        depth_bias_clamp: 0.0,
        slope_scaled_depth_bias: 0.0,
        depth_clip_enable: 1,
        scissor_enable: 1,
        multisample_enable: 0,
        antialiased_line_enable: 0,
    };
    // SAFETY: slot 22 is ID3D11Device::CreateRasterizerState and the live device begins with a vtable.
    let table = unsafe { *device.as_raw().cast::<*const *const c_void>() };
    // SAFETY: the documented device vtable has a CreateRasterizerState entry at slot 22.
    let address = unsafe { *table.add(22) };
    // SAFETY: the slot has the declared ID3D11Device::CreateRasterizerState signature.
    let create: CreateRasterizerState = unsafe { core::mem::transmute_copy(&address) };
    let mut output = core::ptr::null_mut();
    // SAFETY: the descriptor is initialized and the output pointer is writable for this synchronous call.
    let result = unsafe { create(device.as_raw(), &description, &mut output) };
    crate::com::check_output(result, output)
}
