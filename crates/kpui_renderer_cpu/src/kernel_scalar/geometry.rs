// @author kongweiguang

//! Analytic rounded-rectangle, border, gradient, and clip-mask scalar coverage.

use kpui_render::color_pipe::{round_div_255, src_over_premultiplied};
use kpui_scene::{ClipRecord, DamageRect, QuadInstance};

use super::ScalarRenderError;
use crate::RgbaBuffer;

/// One resolved clip shape; nested shapes are multiplied in declaration order.
#[derive(Clone, Copy, Debug)]
pub(super) struct ClipShape {
    pub(super) rect: Option<DamageRect>,
    pub(super) rounded: Option<ClipRecord>,
}

impl ClipShape {
    /// Returns the pixel coverage admitted by this axis-aligned and optional rounded mask.
    pub(super) fn coverage(self, x: u32, y: u32) -> f32 {
        if self
            .rect
            .is_some_and(|rect| !rect.contains_point(x as i32, y as i32))
        {
            return 0.0;
        }
        self.rounded.map_or(1.0, |record| {
            sdf_coverage(
                record.bounds,
                record.corner_radii,
                x as f32 + 0.5,
                y as f32 + 0.5,
            )
        })
    }
}

/// Converts a rounded clip's continuous bounds to a conservative integer clip rectangle.
pub(super) fn clip_record_rect(record: ClipRecord) -> Result<DamageRect, ScalarRenderError> {
    let [x, y, width, height] = record.bounds;
    let right = x + width;
    let bottom = y + height;
    if !x.is_finite()
        || !y.is_finite()
        || !width.is_finite()
        || !height.is_finite()
        || !right.is_finite()
        || !bottom.is_finite()
        || width < 0.0
        || height < 0.0
    {
        return Err(ScalarRenderError::Overflow);
    }
    if record
        .corner_radii
        .iter()
        .any(|radius| !radius.is_finite() || *radius < 0.0)
    {
        return Err(ScalarRenderError::Overflow);
    }
    Ok(DamageRect::new(
        x.floor().clamp(i32::MIN as f32, i32::MAX as f32) as i32,
        y.floor().clamp(i32::MIN as f32, i32::MAX as f32) as i32,
        right.ceil().clamp(i32::MIN as f32, i32::MAX as f32) as i32,
        bottom.ceil().clamp(i32::MIN as f32, i32::MAX as f32) as i32,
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
    primitive: Option<ClipShape>,
) -> f32 {
    let stack_coverage = stack
        .iter()
        .fold(1.0, |coverage, clip| coverage * clip.coverage(x, y));
    primitive.map_or(stack_coverage, |clip| stack_coverage * clip.coverage(x, y))
}

/// Rasterizes one rounded or square quad and composites every covered pixel with shared `SrcOver`.
pub(super) fn draw_quad(
    target: &mut RgbaBuffer,
    quad: &QuadInstance,
    clip_stack: &[ClipShape],
    primitive_clip: Option<ClipShape>,
) -> Result<(), ScalarRenderError> {
    let bounds = checked_bounds(quad.bounds)?;
    let (x0, y0, x1, y1) = pixel_range(bounds, target.width(), target.height());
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
    for y in y0..y1 {
        let gradient = ((y as f32 + 0.5 - top) / height).clamp(0.0, 1.0);
        let fill_color = interpolate_color(
            kpui_types::Color(quad.bg_color_a).to_rgba8_premul(),
            kpui_types::Color(quad.bg_color_b).to_rgba8_premul(),
            gradient,
        );
        for x in x0..x1 {
            let mask = clip_coverage(x as u32, y as u32, clip_stack, primitive_clip);
            if mask <= 0.0 {
                continue;
            }
            let px = x as f32 + 0.5;
            let py = y as f32 + 0.5;
            let outer = sdf_coverage(bounds, radii, px, py) * mask;
            let inner = (sdf_coverage(inner_bounds, inner_radii, px, py) * mask).min(outer);
            let source = compose_border_fill(fill_color, outer_color, inner, outer);
            if source[3] == 0 {
                continue;
            }
            let index = y * stride + x * 4;
            blend_at(target, index, source);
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

/// Evaluates a one-pixel antialiased rounded-rectangle signed-distance mask.
pub(super) fn sdf_coverage(bounds: [f32; 4], radii: [f32; 4], x: f32, y: f32) -> f32 {
    let [left, top, width, height] = bounds;
    if width <= 0.0 || height <= 0.0 {
        return 0.0;
    }
    let center_x = left + width * 0.5;
    let center_y = top + height * 0.5;
    let corner = if y < center_y {
        if x < center_x { 0 } else { 1 }
    } else if x < center_x {
        3
    } else {
        2
    };
    let radius = radii[corner].clamp(0.0, width.min(height) * 0.5);
    let qx = (x - center_x).abs() - (width * 0.5 - radius);
    let qy = (y - center_y).abs() - (height * 0.5 - radius);
    let outside = qx.max(0.0).hypot(qy.max(0.0));
    let distance = outside + qx.max(qy).min(0.0) - radius;
    (0.5 - distance).clamp(0.0, 1.0)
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
