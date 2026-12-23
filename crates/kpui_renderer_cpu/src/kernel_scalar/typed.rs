// @author kongweiguang

//! Typed quad, glyph, and premultiplied sprite stream rasterization.

use kpui_render::color_pipe::{apply_mono_coverage, cleartype_blend_opaque, srgb_luma};
use kpui_scene::{
    DrawStream, FramePlan, PrimitiveKind, PrimitiveRange, RetainedGlyph, RetainedSprite,
};
use kpui_text::GlyphPixelFormat;
use kpui_types::ClipId;

use super::ScalarRenderError;
use super::geometry::{
    ClipShape, blend_at, clip_coverage, clip_record_rect, coverage_byte, draw_quad,
    float_bounds_to_rect, intersect_optional_rects, local_point, pixel_range, scale_premultiplied,
    transformed_sdf_coverage, validate_transform, world_bounds,
};
use super::resources::ScalarReferenceResources;
use crate::RgbaBuffer;

/// Executes one typed draw range against the corresponding retained frame stream.
pub(super) fn draw_stream(
    target: &mut RgbaBuffer,
    plan: &FramePlan,
    resources: &ScalarReferenceResources<'_>,
    stream: DrawStream,
    clip_stack: &[ClipShape],
) -> Result<(), ScalarRenderError> {
    match stream.kind {
        PrimitiveKind::Quad => draw_quad_range(
            target,
            plan,
            resources,
            stream.range,
            stream.segment,
            clip_stack,
        )?,
        PrimitiveKind::MonoGlyph | PrimitiveKind::ClearTypeGlyph => {
            let glyphs = checked_slice(plan.retained_glyphs(), stream.range)?;
            let clear_type = stream.kind == PrimitiveKind::ClearTypeGlyph;
            for glyph in glyphs {
                draw_glyph(target, plan, resources, *glyph, clear_type, clip_stack)?;
            }
        }
        PrimitiveKind::ColorSprite => {
            let sprites = checked_slice(plan.retained_sprites(), stream.range)?;
            for sprite in sprites {
                draw_sprite(target, plan, resources, *sprite, clip_stack)?;
            }
        }
        _ => return Err(ScalarRenderError::UnsupportedRenderOp),
    }
    Ok(())
}

/// Executes one checked quad range, resolving each dense clip handle through its draw segment.
pub(super) fn draw_quad_range(
    target: &mut RgbaBuffer,
    plan: &FramePlan,
    resources: &ScalarReferenceResources<'_>,
    range: PrimitiveRange,
    segment: u32,
    clip_stack: &[ClipShape],
) -> Result<(), ScalarRenderError> {
    for quad in checked_slice(plan.quads(), range)? {
        let transform = resolve_packed_transform(plan, segment, quad.xform_and_clip)?;
        let primitive_clips = resolve_packed_clip(plan, resources, segment, quad.xform_and_clip)?;
        draw_quad(target, quad, clip_stack, &primitive_clips, transform)?;
    }
    Ok(())
}

/// Resolves an explicit clip ID and its parent chain into world-aware clip masks.
pub(super) fn resolve_clip(
    plan: &FramePlan,
    resources: &ScalarReferenceResources<'_>,
    id: ClipId,
) -> Result<Vec<ClipShape>, ScalarRenderError> {
    if id == ClipId::NONE {
        return Ok(Vec::new());
    }
    if plan.executable_clip(id).is_some() {
        let mut chain = Vec::new();
        let mut visited = Vec::new();
        let mut current = Some(id);
        while let Some(clip_id) = current {
            if visited.contains(&clip_id) {
                return Err(ScalarRenderError::UnknownClipId);
            }
            visited.push(clip_id);
            let record = plan
                .executable_clip(clip_id)
                .ok_or(ScalarRenderError::UnknownClipId)?;
            let transform = resolve_transform(plan, record.transform())?;
            let bounds = record.local_bounds();
            let world = world_bounds(bounds, transform)?;
            let rect = float_bounds_to_rect(world)?;
            chain.push(ClipShape::new(
                Some(rect),
                bounds,
                record.radii(),
                transform,
                record.radii().iter().any(|radius| *radius > 0.0),
            ));
            current = record.parent();
        }
        chain.reverse();
        return Ok(chain);
    }
    let frame_rect = plan.clip_rect(id.0);
    let record = resources.clip_record(id);
    if frame_rect.is_none() && record.is_none() {
        return Err(ScalarRenderError::UnknownClipId);
    }
    let record_rect = record.map(clip_record_rect).transpose()?;
    let rect = intersect_optional_rects(frame_rect, record_rect);
    if let Some(record) = record {
        if record
            .corner_radii
            .iter()
            .any(|radius| !radius.is_finite() || *radius < 0.0)
        {
            return Err(ScalarRenderError::Overflow);
        }
        Ok(vec![ClipShape::new(
            rect,
            record.bounds,
            record.corner_radii,
            kpui_scene::TransformRecord::default(),
            record.is_complex(),
        )])
    } else {
        Ok(vec![ClipShape::new(
            rect,
            [0.0; 4],
            [0.0; 4],
            kpui_scene::TransformRecord::default(),
            false,
        )])
    }
}

/// Resolves a dense transform field through its full-width draw-segment identity.
fn resolve_packed_transform(
    plan: &FramePlan,
    segment: u32,
    packed: u32,
) -> Result<kpui_scene::TransformRecord, ScalarRenderError> {
    let local = (packed & 0xffff) as usize;
    if plan.draw_segments().is_empty() && segment == 0 && local == 0 {
        return Ok(kpui_scene::TransformRecord::default());
    }
    let segment = usize::try_from(segment).map_err(|_| ScalarRenderError::UnsupportedRenderOp)?;
    let id = plan
        .draw_segments()
        .get(segment)
        .and_then(|entry| entry.transform_ids.get(local))
        .copied()
        .ok_or(ScalarRenderError::UnsupportedRenderOp)?;
    resolve_transform(plan, id)
}

/// Resolves a full-width transform and rejects affine classes without scalar derivatives.
fn resolve_transform(
    plan: &FramePlan,
    id: kpui_types::TransformId,
) -> Result<kpui_scene::TransformRecord, ScalarRenderError> {
    let record = plan
        .transform_record(id)
        .ok_or(ScalarRenderError::UnsupportedRenderOp)?;
    validate_transform(record)?;
    Ok(record)
}

/// Resolves the dense clip field packed into a quad's frame-local instance.
fn resolve_packed_clip(
    plan: &FramePlan,
    resources: &ScalarReferenceResources<'_>,
    segment: u32,
    packed: u32,
) -> Result<Vec<ClipShape>, ScalarRenderError> {
    let local_clip = ((packed >> 16) & 0x3fff) as usize;
    if plan.draw_segments().is_empty() && segment == 0 && local_clip == 0 {
        return Ok(Vec::new());
    }
    let segment = usize::try_from(segment).map_err(|_| ScalarRenderError::UnknownClipId)?;
    let id = plan
        .draw_segments()
        .get(segment)
        .and_then(|entry| entry.clip_ids.get(local_clip))
        .copied()
        .ok_or(ScalarRenderError::UnknownClipId)?;
    resolve_clip(plan, resources, id)
}

/// Draws one retained glyph using grayscale adjustment or opaque-target ClearType blending.
fn draw_glyph(
    target: &mut RgbaBuffer,
    plan: &FramePlan,
    resources: &ScalarReferenceResources<'_>,
    glyph: RetainedGlyph,
    clear_type_stream: bool,
    clip_stack: &[ClipShape],
) -> Result<(), ScalarRenderError> {
    let bitmap = resources
        .glyph_bitmap(glyph.glyph)
        .ok_or(ScalarRenderError::MissingAtlasResource)?;
    let width = u32::from(bitmap.width_px());
    let height = u32::from(bitmap.height_px());
    let left = glyph.x + f32::from(bitmap.bearing_x_px());
    let top = glyph.y - f32::from(bitmap.bearing_y_px());
    let bounds = [left, top, width as f32, height as f32];
    if !left.is_finite() || !top.is_finite() {
        return Err(ScalarRenderError::Overflow);
    }
    let transform = resolve_transform(plan, glyph.transform)?;
    let own_clip = resolve_clip(plan, resources, glyph.clip)?;
    let world = world_bounds(bounds, transform)?;
    let (x0, y0, x1, y1) = pixel_range(world, target.width(), target.height());
    let foreground = glyph.color.to_rgba8_premul();
    let luma = foreground_luma(foreground);
    let coverage = bitmap.coverage();
    let stride = target.width() as usize * 4;
    for y in y0..y1 {
        for x in x0..x1 {
            let local = local_point(x as f32 + 0.5, y as f32 + 0.5, transform);
            if !local[0].is_finite() || !local[1].is_finite() {
                return Err(ScalarRenderError::Overflow);
            }
            let Some(source_index) = glyph_coverage_index(
                bitmap.pixel_format(),
                width,
                height,
                local[0],
                local[1],
                left,
                top,
            ) else {
                continue;
            };
            let Some(mask) = clipped_coverage(x, y, clip_stack, &own_clip)? else {
                continue;
            };
            let pixel_index = y * stride + x * 4;
            let rgb_coverage = match bitmap.pixel_format() {
                GlyphPixelFormat::Grayscale8 => None,
                GlyphPixelFormat::ClearTypeRgb8 => Some([
                    coverage[source_index],
                    coverage[source_index + 1],
                    coverage[source_index + 2],
                ]),
                _ => return Err(ScalarRenderError::UnsupportedRenderOp),
            };
            if clear_type_stream
                && foreground[3] == 255
                && let Some(rgb) = rgb_coverage
                && try_cleartype(target, pixel_index, foreground, rgb, mask)
            {
                continue;
            }
            let mono = rgb_coverage.map_or(coverage[source_index], average_coverage);
            let source = apply_mono_coverage(foreground, mono, luma);
            blend_at(
                target,
                pixel_index,
                scale_premultiplied(source, coverage_byte(mask)),
            );
        }
    }
    Ok(())
}

/// Computes foreground luma after undoing premultiplication so alpha does not change stem contrast.
fn foreground_luma(premultiplied: [u8; 4]) -> u8 {
    if premultiplied[3] == 0 {
        return 0;
    }
    let alpha = u32::from(premultiplied[3]);
    let straight = [premultiplied[0], premultiplied[1], premultiplied[2]]
        .map(|channel| ((u32::from(channel) * 255 + alpha / 2) / alpha).min(255) as u8);
    srgb_luma(straight)
}

/// Computes the source byte offset for a glyph pixel covering the target pixel center.
fn glyph_coverage_index(
    format: GlyphPixelFormat,
    width: u32,
    height: u32,
    x: f32,
    y: f32,
    left: f32,
    top: f32,
) -> Option<usize> {
    let source_x = u32::try_from((x - left).floor() as i64).ok()?;
    let source_y = u32::try_from((y - top).floor() as i64).ok()?;
    if source_x >= width || source_y >= height {
        return None;
    }
    let pixel = (source_y as usize).checked_mul(width as usize)? + source_x as usize;
    pixel.checked_mul(if format == GlyphPixelFormat::ClearTypeRgb8 {
        3
    } else {
        1
    })
}

/// Returns `Some` only when the clipped destination can accept alpha-locked ClearType coverage.
fn try_cleartype(
    target: &mut RgbaBuffer,
    index: usize,
    foreground: [u8; 4],
    coverage: [u8; 3],
    clip: f32,
) -> bool {
    let bytes = target.bytes_mut();
    if bytes[index + 3] != 255 {
        return false;
    }
    let clip = coverage_byte(clip);
    let coverage = coverage
        .map(|value| kpui_render::color_pipe::round_div_255(u32::from(value) * u32::from(clip)));
    let destination = [
        bytes[index],
        bytes[index + 1],
        bytes[index + 2],
        bytes[index + 3],
    ];
    let Some(output) = cleartype_blend_opaque(destination, foreground, coverage) else {
        return false;
    };
    bytes[index..index + 4].copy_from_slice(&output);
    true
}

/// Reduces linear ClearType channels to one grayscale coverage value for mono fallback.
fn average_coverage(rgb: [u8; 3]) -> u8 {
    ((u16::from(rgb[0]) + u16::from(rgb[1]) + u16::from(rgb[2]) + 1) / 3) as u8
}

/// Computes combined explicit and per-primitive clip coverage for a target pixel.
fn clipped_coverage(
    x: usize,
    y: usize,
    clip_stack: &[ClipShape],
    own_clip: &[ClipShape],
) -> Result<Option<f32>, ScalarRenderError> {
    let mask = clip_coverage(x as u32, y as u32, clip_stack, own_clip)?;
    Ok((mask > 0.0).then_some(mask))
}

/// Draws one retained asset as a scaled premultiplied `RGBA8` image.
fn draw_sprite(
    target: &mut RgbaBuffer,
    plan: &FramePlan,
    resources: &ScalarReferenceResources<'_>,
    sprite: RetainedSprite,
    clip_stack: &[ClipShape],
) -> Result<(), ScalarRenderError> {
    let image = resources
        .sprite(sprite.asset)
        .ok_or(ScalarRenderError::MissingAtlasResource)?;
    let [left, top, width, height] = sprite.bounds;
    if !left.is_finite()
        || !top.is_finite()
        || !width.is_finite()
        || !height.is_finite()
        || !(left + width).is_finite()
        || !(top + height).is_finite()
    {
        return Err(ScalarRenderError::Overflow);
    }
    if width <= 0.0 || height <= 0.0 {
        return Ok(());
    }
    let transform = resolve_transform(plan, sprite.transform)?;
    let own_clip = resolve_clip(plan, resources, sprite.clip)?;
    let world = world_bounds(sprite.bounds, transform)?;
    let (x0, y0, x1, y1) = pixel_range(world, target.width(), target.height());
    let tint = sprite.tint.to_rgba8_premul();
    let stride = target.width() as usize * 4;
    for y in y0..y1 {
        for x in x0..x1 {
            let world_x = x as f32 + 0.5;
            let world_y = y as f32 + 0.5;
            let local = local_point(world_x, world_y, transform);
            if !local[0].is_finite() || !local[1].is_finite() {
                return Err(ScalarRenderError::Overflow);
            }
            let u = (local[0] - left) / width;
            let v = (local[1] - top) / height;
            if !(0.0..1.0).contains(&u) || !(0.0..1.0).contains(&v) {
                continue;
            }
            let mask =
                transformed_sdf_coverage(sprite.bounds, [0.0; 4], transform, world_x, world_y)?
                    * clip_coverage(x as u32, y as u32, clip_stack, &own_clip)?;
            let factor = coverage_byte(mask);
            if factor == 0 {
                continue;
            }
            let source_x = (u * image.width() as f32).floor() as u32;
            let source_y = (v * image.height() as f32).floor() as u32;
            let Some(pixel) = image.pixel(source_x, source_y) else {
                return Err(ScalarRenderError::Overflow);
            };
            let source = scale_premultiplied(tint_pixel(pixel, tint), factor);
            if source[3] == 0 {
                continue;
            }
            blend_at(target, y * stride + x * 4, source);
        }
    }
    Ok(())
}

/// Applies a premultiplied tint to one premultiplied image pixel.
fn tint_pixel(pixel: [u8; 4], tint: [u8; 4]) -> [u8; 4] {
    let mut output = [0; 4];
    for channel in 0..4 {
        output[channel] = kpui_render::color_pipe::round_div_255(
            u32::from(pixel[channel]) * u32::from(tint[channel]),
        );
    }
    output[0] = output[0].min(output[3]);
    output[1] = output[1].min(output[3]);
    output[2] = output[2].min(output[3]);
    output
}

/// Checks and borrows a `u32` primitive range from its typed source table.
fn checked_slice<T>(values: &[T], range: PrimitiveRange) -> Result<&[T], ScalarRenderError> {
    let start =
        usize::try_from(range.start).map_err(|_| ScalarRenderError::InvalidPrimitiveRange)?;
    let count =
        usize::try_from(range.count).map_err(|_| ScalarRenderError::InvalidPrimitiveRange)?;
    let end = start
        .checked_add(count)
        .ok_or(ScalarRenderError::InvalidPrimitiveRange)?;
    values
        .get(start..end)
        .ok_or(ScalarRenderError::InvalidPrimitiveRange)
}
