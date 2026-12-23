// @author kongweiguang

//! Analytic rounded-rectangle, border, gradient, and clip-mask scalar coverage.

mod transform;

use kpui_render::color_pipe::{round_div_255, src_over_premultiplied};
use kpui_scene::{ClipRecord, DamageRect, QuadInstance, TransformRecord};

use super::ScalarRenderError;
use crate::RgbaBuffer;

pub(super) use transform::{
    local_point, transformed_sdf_coverage, validate_transform, world_bounds,
};

/// One resolved clip shape; nested shapes are multiplied in declaration order.
#[derive(Clone, Copy, Debug)]
pub(super) struct ClipShape {
    pub(super) rect: Option<DamageRect>,
    rounded: Option<TransformedClip>,
}

#[derive(Clone, Copy, Debug)]
struct TransformedClip {
    bounds: [f32; 4],
    radii: [f32; 4],
    transform: TransformRecord,
}

impl ClipShape {
    /// Creates a clip whose rounded geometry remains in its declared local space.
    pub(super) fn new(
        rect: Option<DamageRect>,
        bounds: [f32; 4],
        radii: [f32; 4],
        transform: TransformRecord,
        complex: bool,
    ) -> Self {
        Self {
            rect,
            rounded: complex.then_some(TransformedClip {
                bounds,
                radii,
                transform,
            }),
        }
    }

    /// Returns the hard rectangular portion without applying a deferred rounded mask.
    pub(super) const fn rectangle_only(self) -> Self {
        Self {
            rect: self.rect,
            rounded: None,
        }
    }

    /// Returns whether this clip contributes an analytic rounded mask.
    pub(super) const fn is_complex(self) -> bool {
        self.rounded.is_some()
    }

    /// Returns the pixel coverage admitted by the clip, with antialiasing in world pixels.
    pub(super) fn coverage(self, x: u32, y: u32) -> Result<f32, ScalarRenderError> {
        if self
            .rect
            .is_some_and(|rect| !rect.contains_point(x as i32, y as i32))
        {
            return Ok(0.0);
        }
        self.rounded.map_or(Ok(1.0), |clip| {
            transformed_sdf_coverage(
                clip.bounds,
                clip.radii,
                clip.transform,
                x as f32 + 0.5,
                y as f32 + 0.5,
            )
        })
    }
}

/// Converts a rounded clip's continuous bounds to a conservative integer clip rectangle.
pub(super) fn clip_record_rect(record: ClipRecord) -> Result<DamageRect, ScalarRenderError> {
    float_bounds_to_rect(record.bounds)
}

/// Converts finite continuous bounds to a conservative integer clip rectangle.
pub(super) fn float_bounds_to_rect(bounds: [f32; 4]) -> Result<DamageRect, ScalarRenderError> {
    let [x, y, width, height] = bounds;
    let right = x + width;
    let bottom = y + height;
    if ![x, y, width, height, right, bottom]
        .iter()
        .all(|value| value.is_finite())
        || width < 0.0
        || height < 0.0
        || [x, y, right, bottom]
            .iter()
            .any(|value| *value < i32::MIN as f32 || *value > i32::MAX as f32)
    {
        return Err(ScalarRenderError::Overflow);
    }
    Ok(DamageRect::new(
        x.floor() as i32,
        y.floor() as i32,
        right.ceil() as i32,
        bottom.ceil() as i32,
    ))
}

/// Intersects two optional axis-aligned clip rectangles while retaining an absent operand.
pub(super) fn intersect_optional_rects(
    left: Option<DamageRect>,
    right: Option<DamageRect>,
) -> Option<DamageRect> {
    match (left, right) {
        (Some(a), Some(b)) => Some(DamageRect::new(
            a.x0.max(b.x0),
            a.y0.max(b.y0),
            a.x1.min(b.x1),
            a.y1.min(b.y1),
        )),
        (Some(rect), None) | (None, Some(rect)) => Some(rect),
        (None, None) => None,
    }
}

/// Multiplies explicit and primitive-local clip masks for one physical pixel.
pub(super) fn clip_coverage(
    x: u32,
    y: u32,
    stack: &[ClipShape],
    primitive: &[ClipShape],
) -> Result<f32, ScalarRenderError> {
    stack
        .iter()
        .chain(primitive)
        .try_fold(1.0, |coverage, clip| Ok(coverage * clip.coverage(x, y)?))
}

/// Rasterizes one rounded or square quad through its checked local-to-world transform.
pub(super) fn draw_quad(
    target: &mut RgbaBuffer,
    quad: &QuadInstance,
    clip_stack: &[ClipShape],
    primitive_clips: &[ClipShape],
    transform: TransformRecord,
    damage: &[DamageRect],
) -> Result<(), ScalarRenderError> {
    let bounds = checked_bounds(quad.bounds)?;
    validate_transform(transform)?;
    let world_bounds = world_bounds(bounds, transform)?;
    let (x0, y0, x1, y1) = pixel_range(world_bounds, target.width(), target.height());
    if x0 >= x1 || y0 >= y1 {
        return Ok(());
    }
    let radii = quad.corner_radii_q2.map(|radius| f32::from(radius) * 0.25);
    let borders = quad.border_widths_q2.map(|width| f32::from(width) * 0.25);
    let outer_color = kpui_types::Color(quad.border_color).to_rgba8_premul();
    let inner_bounds = inset_bounds(bounds, borders);
    let inner_radii = inset_radii(radii, borders);
    let top = bounds[1];
    let height = bounds[3];
    let stride = target.width() as usize * 4;
    for rect in damage {
        let clipped_x0 = x0.max(rect.x0.max(0) as usize);
        let clipped_y0 = y0.max(rect.y0.max(0) as usize);
        let clipped_x1 = x1.min(rect.x1.max(0).min(target.width() as i32) as usize);
        let clipped_y1 = y1.min(rect.y1.max(0).min(target.height() as i32) as usize);
        for y in clipped_y0..clipped_y1 {
            for x in clipped_x0..clipped_x1 {
                let px = x as f32 + 0.5;
                let py = y as f32 + 0.5;
                let mask = clip_coverage(x as u32, y as u32, clip_stack, primitive_clips)?;
                if mask <= 0.0 {
                    continue;
                }
                let local = local_point(px, py, transform);
                let gradient = ((local[1] - top) / height).clamp(0.0, 1.0);
                let fill_color = interpolate_color(
                    kpui_types::Color(quad.bg_color_a).to_rgba8_premul(),
                    kpui_types::Color(quad.bg_color_b).to_rgba8_premul(),
                    gradient,
                );
                let outer = transformed_sdf_coverage(bounds, radii, transform, px, py)? * mask;
                let inner =
                    (transformed_sdf_coverage(inner_bounds, inner_radii, transform, px, py)?
                        * mask)
                        .min(outer);
                let source = compose_border_fill(fill_color, outer_color, inner, outer);
                if source[3] == 0 {
                    continue;
                }
                let index = y * stride + x * 4;
                blend_at(target, index, source);
            }
        }
    }
    Ok(())
}

/// Returns a finite positive primitive rectangle or a zero-area no-op rectangle.
fn checked_bounds(bounds: [f32; 4]) -> Result<[f32; 4], ScalarRenderError> {
    let [x, y, width, height] = bounds;
    if !x.is_finite()
        || !y.is_finite()
        || !width.is_finite()
        || !height.is_finite()
        || !(x + width).is_finite()
        || !(y + height).is_finite()
    {
        return Err(ScalarRenderError::Overflow);
    }
    Ok(bounds)
}

/// Computes an integer work rectangle with one pixel of slack for the analytic AA fringe.
pub(super) fn pixel_range(
    bounds: [f32; 4],
    width: u32,
    height: u32,
) -> (usize, usize, usize, usize) {
    let [x, y, rect_width, rect_height] = bounds;
    if rect_width <= 0.0 || rect_height <= 0.0 {
        return (0, 0, 0, 0);
    }
    let viewport_width = width as f32;
    let viewport_height = height as f32;
    let x0 = (x - 1.0).floor().clamp(0.0, viewport_width) as usize;
    let y0 = (y - 1.0).floor().clamp(0.0, viewport_height) as usize;
    let x1 = (x + rect_width + 1.0).ceil().clamp(0.0, viewport_width) as usize;
    let y1 = (y + rect_height + 1.0).ceil().clamp(0.0, viewport_height) as usize;
    (x0, y0, x1, y1)
}

/// Shrinks a quad's inner fill rectangle according to top, right, bottom, and left borders.
fn inset_bounds(bounds: [f32; 4], borders: [f32; 4]) -> [f32; 4] {
    let [x, y, width, height] = bounds;
    let [top, right, bottom, left] = borders;
    [
        x + left,
        y + top,
        width - left - right,
        height - top - bottom,
    ]
}

/// Shrinks each inner corner radius by the larger adjacent side border.
fn inset_radii(radii: [f32; 4], borders: [f32; 4]) -> [f32; 4] {
    let [top, right, bottom, left] = borders;
    [
        (radii[0] - top.max(left)).max(0.0),
        (radii[1] - top.max(right)).max(0.0),
        (radii[2] - bottom.max(right)).max(0.0),
        (radii[3] - bottom.max(left)).max(0.0),
    ]
}

/// Linearly interpolates premultiplied color endpoints in physical vertical pixel space.
fn interpolate_color(first: [u8; 4], second: [u8; 4], amount: f32) -> [u8; 4] {
    let mut output = [0; 4];
    for channel in 0..4 {
        let value =
            f32::from(first[channel]) * (1.0 - amount) + f32::from(second[channel]) * amount;
        output[channel] = value.round().clamp(0.0, 255.0) as u8;
    }
    output[0] = output[0].min(output[3]);
    output[1] = output[1].min(output[3]);
    output[2] = output[2].min(output[3]);
    output
}

/// Combines the disjoint inner fill and border coverages into one premultiplied source pixel.
fn compose_border_fill(
    fill: [u8; 4],
    border: [u8; 4],
    inner_coverage: f32,
    outer_coverage: f32,
) -> [u8; 4] {
    let border_coverage = (outer_coverage - inner_coverage).max(0.0);
    let mut source = [0; 4];
    for channel in 0..4 {
        let value = f32::from(fill[channel]) * inner_coverage
            + f32::from(border[channel]) * border_coverage;
        source[channel] = value.round().clamp(0.0, 255.0) as u8;
    }
    source[0] = source[0].min(source[3]);
    source[1] = source[1].min(source[3]);
    source[2] = source[2].min(source[3]);
    source
}

/// Quantizes a normalized coverage value to the shared unbiased 8-bit scale.
pub(super) fn coverage_byte(coverage: f32) -> u8 {
    (coverage.clamp(0.0, 1.0) * 255.0 + 0.5).floor() as u8
}

/// Multiplies all premultiplied source channels by an 8-bit coverage or opacity factor.
pub(super) fn scale_premultiplied(source: [u8; 4], factor: u8) -> [u8; 4] {
    let scaled = source.map(|channel| round_div_255(u32::from(channel) * u32::from(factor)));
    [
        scaled[0].min(scaled[3]),
        scaled[1].min(scaled[3]),
        scaled[2].min(scaled[3]),
        scaled[3],
    ]
}

/// Blends a premultiplied pixel into a framebuffer using the shared renderer color pipeline.
pub(super) fn blend_at(target: &mut RgbaBuffer, index: usize, source: [u8; 4]) {
    let destination_bytes = &mut target.bytes_mut()[index..index + 4];
    let destination = [
        destination_bytes[0],
        destination_bytes[1],
        destination_bytes[2],
        destination_bytes[3],
    ];
    destination_bytes.copy_from_slice(&src_over_premultiplied(source, destination));
}
