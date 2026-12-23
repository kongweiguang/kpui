// @author kongweiguang

//! Safe serialization, table binding, and D3D11 draw calls for structured instances.

use super::AtlasPage;
use super::tables::{
    E_GLYPH_MODE_MISMATCH, bind_frame_tables, cleartype_ids_are_opaque_and_identity,
    validate_packed_ids,
};
use crate::com::{
    ComPtr, TextureFormat, bind_blend_state, bind_pixel_resource, bind_quad_pipeline,
    bind_render_target, create_constant_buffer, create_structured_buffer, draw_instanced,
};
use crate::device::NativeDevice;
use crate::pipelines::PipelineSet;
use kpui_scene::{FramePlan, GlyphInstance, PrimitiveKind, PrimitiveRange, SpriteInstance};
use kpui_types::{ClipId, Color};

const E_INVALIDARG: i32 = 0x8007_0057u32 as i32;

#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct ScissorRect {
    pub(super) left: i32,
    pub(super) top: i32,
    pub(super) right: i32,
    pub(super) bottom: i32,
}

impl ScissorRect {
    /// Creates the full half-open target rectangle.
    pub(super) const fn full(width: u32, height: u32) -> Self {
        Self {
            left: 0,
            top: 0,
            right: width as i32,
            bottom: height as i32,
        }
    }

    /// Intersects two half-open scissor rectangles, retaining empty intersections.
    pub(super) fn intersect(self, other: Self) -> Self {
        Self {
            left: self.left.max(other.left),
            top: self.top.max(other.top),
            right: self.right.min(other.right),
            bottom: self.bottom.min(other.bottom),
        }
    }
}

/// Reusable viewport, scissor, and frame-local table bindings for one primitive draw.
#[derive(Clone, Copy)]
pub(super) struct DrawContext<'a> {
    pub(super) device: &'a NativeDevice,
    pub(super) pipelines: &'a PipelineSet,
    pub(super) target: &'a ComPtr,
    pub(super) scissor_state: &'a ComPtr,
    pub(super) scissor: ScissorRect,
    pub(super) segment: Option<u32>,
    pub(super) active_clips: &'a [ClipId],
    pub(super) excluded_clips: &'a [ClipId],
    pub(super) width: u32,
    pub(super) height: u32,
}

/// Applies the shared `ScissorEnable` rasterizer and the current conservative clip bounds.
pub(super) fn bind_scissor(context: &ComPtr, state: &ComPtr, rect: ScissorRect) {
    type SetState = unsafe extern "system" fn(*mut core::ffi::c_void, *mut core::ffi::c_void);
    type SetRects = unsafe extern "system" fn(*mut core::ffi::c_void, u32, *const ScissorRect);
    // SAFETY: slot 43 is ID3D11DeviceContext::RSSetState on the live immediate context.
    let set_state: SetState = unsafe { crate::com::method(context.as_raw(), 43) };
    // SAFETY: the rasterizer state is live and created with ScissorEnable set to TRUE.
    unsafe { set_state(context.as_raw(), state.as_raw()) };
    // SAFETY: slot 45 is ID3D11DeviceContext::RSSetScissorRects on the live immediate context.
    let set_rects: SetRects = unsafe { crate::com::method(context.as_raw(), 45) };
    // SAFETY: one initialized rectangle remains borrowed through the synchronous binding call.
    unsafe { set_rects(context.as_raw(), 1, core::ptr::from_ref(&rect)) };
}

/// Uploads and draws a quad range using the stream segment's transform and clip SRVs.
pub(super) fn draw_quads(
    context: DrawContext<'_>,
    plan: &FramePlan,
    range: PrimitiveRange,
) -> Result<(), i32> {
    let quads = range_slice(plan.quads(), range)?;
    if quads.is_empty() {
        return Ok(());
    }
    let tables = bind_frame_tables(
        &context.device.device,
        &context.device.context,
        plan,
        context.segment,
        context.active_clips,
        context.excluded_clips,
    )?;
    for quad in quads {
        validate_packed_ids(&tables, quad.xform_and_clip)?;
    }
    let bytes = encode_quads(quads);
    let (_buffer, view) = create_structured_buffer(&context.device.device, &bytes, 48)?;
    let constants = viewport_constants(context.device, context.width, context.height, 1.0)?;
    bind_render_target(
        &context.device.context,
        context.target,
        context.width,
        context.height,
    );
    bind_scissor(
        &context.device.context,
        context.scissor_state,
        context.scissor,
    );
    bind_blend_state(&context.device.context, &context.pipelines.src_over);
    bind_quad_pipeline(
        &context.device.context,
        &context.pipelines.quad_vs,
        &context.pipelines.quad_ps,
        &view,
        &constants,
    );
    draw_instanced(&context.device.context, range.count);
    Ok(())
}

/// Draws page-contiguous glyph runs and rejects a ClearType-to-mono pipeline downgrade.
pub(super) fn draw_glyphs(
    context: DrawContext<'_>,
    pages: &[(u16, AtlasPage)],
    instances: &[GlyphInstance],
    range: PrimitiveRange,
    kind: PrimitiveKind,
    allow_cleartype: bool,
    plan: &FramePlan,
) -> Result<(), i32> {
    let glyphs = range_slice(instances, range)?;
    let cleartype = match kind {
        PrimitiveKind::MonoGlyph => false,
        PrimitiveKind::ClearTypeGlyph if allow_cleartype => true,
        PrimitiveKind::ClearTypeGlyph => return Err(E_GLYPH_MODE_MISMATCH),
        _ => return Err(E_INVALIDARG),
    };
    if cleartype && !cleartype_ids_are_opaque_and_identity(plan, context.segment, glyphs)? {
        return Err(E_GLYPH_MODE_MISMATCH);
    }
    let mut first = 0usize;
    while first < glyphs.len() {
        let page_id = (glyphs[first].atlas_page_and_flags & 0xffff) as u16;
        let end = glyphs[first..]
            .iter()
            .position(|glyph| (glyph.atlas_page_and_flags & 0xffff) as u16 != page_id)
            .map_or(glyphs.len(), |offset| first + offset);
        draw_glyph_run(
            context,
            find_page(pages, page_id)?,
            &glyphs[first..end],
            cleartype,
            plan,
        )?;
        first = end;
    }
    Ok(())
}

/// Binds a checked R8 glyph page and the pipeline matching its declared stream mode.
fn draw_glyph_run(
    context: DrawContext<'_>,
    page: &AtlasPage,
    glyphs: &[GlyphInstance],
    cleartype: bool,
    plan: &FramePlan,
) -> Result<(), i32> {
    if page.format != TextureFormat::R8 || !glyphs_fit_page(page, glyphs, cleartype) {
        return Err(E_GLYPH_MODE_MISMATCH);
    }
    let tables = bind_frame_tables(
        &context.device.device,
        &context.device.context,
        plan,
        context.segment,
        context.active_clips,
        context.excluded_clips,
    )?;
    for glyph in glyphs {
        validate_packed_ids(&tables, glyph.xform_and_clip)?;
    }
    let bytes = encode_glyphs(glyphs);
    let (_buffer, view) = create_structured_buffer(&context.device.device, &bytes, 32)?;
    let constants = viewport_constants(context.device, context.width, context.height, 1.0)?;
    let pixel = if cleartype {
        &context.pipelines.cleartype_ps
    } else {
        &context.pipelines.mono_ps
    };
    let blend = if cleartype {
        &context.pipelines.cleartype_blend
    } else {
        &context.pipelines.src_over
    };
    bind_render_target(
        &context.device.context,
        context.target,
        context.width,
        context.height,
    );
    bind_scissor(
        &context.device.context,
        context.scissor_state,
        context.scissor,
    );
    bind_blend_state(&context.device.context, blend);
    bind_quad_pipeline(
        &context.device.context,
        &context.pipelines.mono_vs,
        pixel,
        &view,
        &constants,
    );
    bind_pixel_resource(&context.device.context, &page.view, 4);
    draw_instanced(
        &context.device.context,
        u32::try_from(glyphs.len()).map_err(|_| E_INVALIDARG)?,
    );
    Ok(())
}

/// Validates that each glyph's linear R8 texel footprint stays inside the page.
fn glyphs_fit_page(page: &AtlasPage, glyphs: &[GlyphInstance], cleartype: bool) -> bool {
    glyphs.iter().all(|glyph| {
        let multiplier = if cleartype { 3 } else { 1 };
        let width = u32::from(glyph.size[0]) * multiplier;
        u32::from(glyph.atlas_uv[0]) + width <= page.width
            && u32::from(glyph.atlas_uv[1]) + u32::from(glyph.size[1]) <= page.height
    })
}

/// Draws page-contiguous premultiplied color sprites with the matching transform and clip SRVs.
pub(super) fn draw_sprites(
    context: DrawContext<'_>,
    pages: &[(u16, AtlasPage)],
    instances: &[SpriteInstance],
    range: PrimitiveRange,
    plan: &FramePlan,
) -> Result<(), i32> {
    let sprites = range_slice(instances, range)?;
    let mut first = 0usize;
    while first < sprites.len() {
        let page_id = (sprites[first].asset_page_and_flags & 0xffff) as u16;
        let end = sprites[first..]
            .iter()
            .position(|sprite| (sprite.asset_page_and_flags & 0xffff) as u16 != page_id)
            .map_or(sprites.len(), |offset| first + offset);
        let page = find_page(pages, page_id)?;
        if page.format != TextureFormat::Rgba8 {
            return Err(E_INVALIDARG);
        }
        let run = &sprites[first..end];
        let tables = bind_frame_tables(
            &context.device.device,
            &context.device.context,
            plan,
            context.segment,
            context.active_clips,
            context.excluded_clips,
        )?;
        for sprite in run {
            validate_packed_ids(&tables, sprite.xform_and_clip)?;
        }
        let bytes = encode_sprites(run);
        let (_buffer, view) = create_structured_buffer(&context.device.device, &bytes, 48)?;
        let constants = viewport_constants(context.device, context.width, context.height, 1.0)?;
        bind_render_target(
            &context.device.context,
            context.target,
            context.width,
            context.height,
        );
        bind_scissor(
            &context.device.context,
            context.scissor_state,
            context.scissor,
        );
        bind_blend_state(&context.device.context, &context.pipelines.src_over);
        bind_quad_pipeline(
            &context.device.context,
            &context.pipelines.sprite_vs,
            &context.pipelines.sprite_ps,
            &view,
            &constants,
        );
        bind_pixel_resource(&context.device.context, &page.view, 4);
        draw_instanced(
            &context.device.context,
            u32::try_from(run.len()).map_err(|_| E_INVALIDARG)?,
        );
        first = end;
    }
    Ok(())
}

/// Creates the ordinary viewport cbuffer with no composite clip root.
pub(super) fn viewport_constants(
    device: &NativeDevice,
    width: u32,
    height: u32,
    opacity: f32,
) -> Result<ComPtr, i32> {
    viewport_constants_with_clip(device, width, height, opacity, 0)
}

/// Creates the composite cbuffer with an explicit clip root in its fourth 32-bit word.
pub(super) fn viewport_constants_with_clip(
    device: &NativeDevice,
    width: u32,
    height: u32,
    opacity: f32,
    clip_root: u32,
) -> Result<ComPtr, i32> {
    let mut bytes = Vec::with_capacity(16);
    bytes.extend_from_slice(&(width as f32).to_ne_bytes());
    bytes.extend_from_slice(&(height as f32).to_ne_bytes());
    bytes.extend_from_slice(&opacity.to_ne_bytes());
    bytes.extend_from_slice(&clip_root.to_ne_bytes());
    create_constant_buffer(&device.device, &bytes)
}

fn find_page(pages: &[(u16, AtlasPage)], id: u16) -> Result<&AtlasPage, i32> {
    pages
        .iter()
        .find(|(page, _)| *page == id)
        .map(|(_, page)| page)
        .ok_or(E_INVALIDARG)
}

/// Resolves a checked half-open instance range without silently clipping malformed plans.
fn range_slice<T>(items: &[T], range: PrimitiveRange) -> Result<&[T], i32> {
    let start = usize::try_from(range.start).map_err(|_| E_INVALIDARG)?;
    let count = usize::try_from(range.count).map_err(|_| E_INVALIDARG)?;
    let end = start.checked_add(count).ok_or(E_INVALIDARG)?;
    items.get(start..end).ok_or(E_INVALIDARG)
}

/// Serializes quad instances in the 48-byte HLSL `StructuredBuffer` ABI.
fn encode_quads(quads: &[kpui_scene::QuadInstance]) -> Vec<u8> {
    let mut bytes = Vec::with_capacity(quads.len() * 48);
    for quad in quads {
        for value in quad.bounds {
            bytes.extend_from_slice(&value.to_ne_bytes());
        }
        append_u16_pair(&mut bytes, quad.corner_radii_q2[0], quad.corner_radii_q2[1]);
        append_u16_pair(&mut bytes, quad.corner_radii_q2[2], quad.corner_radii_q2[3]);
        append_u16_pair(
            &mut bytes,
            quad.border_widths_q2[0],
            quad.border_widths_q2[1],
        );
        append_u16_pair(
            &mut bytes,
            quad.border_widths_q2[2],
            quad.border_widths_q2[3],
        );
        bytes.extend_from_slice(&quad.bg_color_a.to_ne_bytes());
        bytes.extend_from_slice(&quad.bg_color_b.to_ne_bytes());
        bytes.extend_from_slice(&quad.border_color.to_ne_bytes());
        bytes.extend_from_slice(&quad.xform_and_clip.to_ne_bytes());
    }
    bytes
}

/// Serializes glyph instances in the 32-byte HLSL `StructuredBuffer` ABI.
fn encode_glyphs(glyphs: &[GlyphInstance]) -> Vec<u8> {
    let mut bytes = Vec::with_capacity(glyphs.len() * 32);
    for glyph in glyphs {
        for value in glyph.pos {
            bytes.extend_from_slice(&value.to_ne_bytes());
        }
        append_u16_pair(&mut bytes, glyph.size[0], glyph.size[1]);
        append_u16_pair(&mut bytes, glyph.atlas_uv[0], glyph.atlas_uv[1]);
        bytes.extend_from_slice(&glyph.color.to_ne_bytes());
        bytes.extend_from_slice(&glyph.atlas_page_and_flags.to_ne_bytes());
        bytes.extend_from_slice(&glyph.xform_and_clip.to_ne_bytes());
        bytes.extend_from_slice(&glyph.reserved.to_ne_bytes());
    }
    bytes
}

/// Serializes sprite instances in the 48-byte HLSL `StructuredBuffer` ABI.
fn encode_sprites(sprites: &[SpriteInstance]) -> Vec<u8> {
    let mut bytes = Vec::with_capacity(sprites.len() * 48);
    for sprite in sprites {
        for value in sprite.bounds.into_iter().chain(sprite.atlas_uv) {
            bytes.extend_from_slice(&value.to_ne_bytes());
        }
        bytes.extend_from_slice(&sprite.tint.to_ne_bytes());
        bytes.extend_from_slice(&sprite.asset_page_and_flags.to_ne_bytes());
        bytes.extend_from_slice(&sprite.xform_and_clip.to_ne_bytes());
        bytes.extend_from_slice(&sprite.reserved.to_ne_bytes());
    }
    bytes
}

/// Appends two packed 16-bit coordinates in little-endian-compatible native order.
fn append_u16_pair(bytes: &mut Vec<u8>, first: u16, second: u16) {
    bytes.extend_from_slice(&(u32::from(first) | (u32::from(second) << 16)).to_ne_bytes());
}

/// Converts the premultiplied clear color to the normalized D3D11 clear value.
pub(super) fn rgba_f32(color: Color) -> [f32; 4] {
    color
        .to_rgba8_premul()
        .map(|channel| f32::from(channel) / 255.0)
}
