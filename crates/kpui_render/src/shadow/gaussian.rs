// @author kongweiguang

//! Deterministic scalar rounded-rectangle coverage and separable finite Gaussian convolution.

use super::types::{
    MAX_SHADOW_SCRATCH_BYTES, RasterParams, ShadowError, ShadowGeometry, ShadowMask, ShadowSpec,
    ShadowTilePlan, raster_params,
};
use core::mem::size_of;

#[derive(Clone, Copy, Debug)]
pub(crate) struct NineSliceShape {
    pub(crate) canonical_geometry: ShadowGeometry,
    pub(crate) slice_widths: [u32; 3],
    pub(crate) slice_heights: [u32; 3],
    pub(crate) output_width: u32,
    pub(crate) output_height: u32,
    pub(crate) scratch_bytes: usize,
}

/// Checks the non-overlapping corner support required for width-independent nine-slice keys.
pub fn is_nine_slice_valid(
    geometry: ShadowGeometry,
    spec: ShadowSpec,
) -> Result<bool, ShadowError> {
    super::types::validate_geometry(geometry)?;
    let (_, params) = raster_params(geometry, spec)?;
    nine_slice_shape(geometry, params).map(|shape| shape.is_some())
}

/// Computes the canonical nine-slice patch dimensions when support regions do not overlap.
pub(crate) fn nine_slice_shape(
    geometry: ShadowGeometry,
    params: RasterParams,
) -> Result<Option<NineSliceShape>, ShadowError> {
    let extra = params.spread.abs().ceil() as u32;
    let corner = params.radii.iter().copied().fold(0.0_f32, f32::max) + params.spread.abs();
    let corner = corner.ceil() as u32;
    let support_x = corner
        .saturating_add(params.kernel_radius)
        .saturating_add(params.offset_x.unsigned_abs());
    let support_y = corner
        .saturating_add(params.kernel_radius)
        .saturating_add(params.offset_y.unsigned_abs());
    if u64::from(geometry.width()) <= u64::from(support_x) * 2
        || u64::from(geometry.height()) <= u64::from(support_y) * 2
    {
        return Ok(None);
    }
    let canonical_width = support_x
        .checked_mul(2)
        .and_then(|value| value.checked_add(1))
        .ok_or(ShadowError::SizeOverflow)?;
    let canonical_height = support_y
        .checked_mul(2)
        .and_then(|value| value.checked_add(1))
        .ok_or(ShadowError::SizeOverflow)?;
    let canonical_geometry =
        ShadowGeometry::new(canonical_width, canonical_height, geometry.corner_radius())?;
    let (pad_left, pad_right, pad_top, pad_bottom) = pads(params, extra);
    let output_width = canonical_width
        .checked_add(pad_left)
        .and_then(|value| value.checked_add(pad_right))
        .ok_or(ShadowError::SizeOverflow)?;
    let output_height = canonical_height
        .checked_add(pad_top)
        .and_then(|value| value.checked_add(pad_bottom))
        .ok_or(ShadowError::SizeOverflow)?;
    let scratch_bytes = scratch_size(
        output_width,
        canonical_height + extra.saturating_mul(2),
        output_height,
        params.kernel_radius,
    )?;
    Ok(Some(NineSliceShape {
        canonical_geometry,
        slice_widths: [support_x + pad_left, 1, support_x + pad_right],
        slice_heights: [support_y + pad_top, 1, support_y + pad_bottom],
        output_width,
        output_height,
        scratch_bytes,
    }))
}

/// Generates canonical nine-slice grayscale bytes from the scalar reference convolution.
pub(crate) fn generate_nine_slice(
    params: RasterParams,
    shape: NineSliceShape,
) -> Result<ShadowMask, ShadowError> {
    let (_, bytes) = render_region(
        shape.canonical_geometry,
        params,
        0,
        0,
        shape.output_width,
        shape.output_height,
        MAX_SHADOW_SCRATCH_BYTES,
    )?;
    Ok(ShadowMask {
        width: shape.output_width,
        height: shape.output_height,
        slice_widths: shape.slice_widths,
        slice_heights: shape.slice_heights,
        pixels: bytes.into_boxed_slice(),
    })
}

/// Estimates the bounded scratch required for one valid tile request.
pub(crate) fn tile_scratch_bytes(
    plan: ShadowTilePlan,
    width: u32,
    height: u32,
) -> Result<usize, ShadowError> {
    let (_, params) = raster_params(plan.geometry, plan.spec)?;
    let extra = params.spread.abs().ceil() as u32;
    let source_height = plan
        .geometry
        .height()
        .checked_add(extra.saturating_mul(2))
        .ok_or(ShadowError::SizeOverflow)?;
    scratch_size(width, source_height, height, params.kernel_radius)
}

/// Renders a bounded tile from the uncached full-geometry path.
pub(crate) fn render_tile(
    plan: ShadowTilePlan,
    x: u32,
    y: u32,
    width: u32,
    height: u32,
) -> Result<Vec<u8>, ShadowError> {
    if width == 0
        || height == 0
        || width > super::types::SHADOW_TILE_EDGE
        || height > super::types::SHADOW_TILE_EDGE
        || x.checked_add(width).is_none_or(|end| end > plan.width)
        || y.checked_add(height).is_none_or(|end| end > plan.height)
    {
        return Err(ShadowError::InvalidTile);
    }
    let (_, params) = raster_params(plan.geometry, plan.spec)?;
    let extra = params.spread.abs().ceil() as u32;
    let (pad_left, pad_right, pad_top, pad_bottom) = pads(params, extra);
    let expected_width = plan
        .geometry
        .width()
        .checked_add(pad_left)
        .and_then(|value| value.checked_add(pad_right))
        .ok_or(ShadowError::SizeOverflow)?;
    let expected_height = plan
        .geometry
        .height()
        .checked_add(pad_top)
        .and_then(|value| value.checked_add(pad_bottom))
        .ok_or(ShadowError::SizeOverflow)?;
    if expected_width != plan.width || expected_height != plan.height {
        return Err(ShadowError::InvalidGeometry);
    }
    let (_, bytes) = render_region(
        plan.geometry,
        params,
        x,
        y,
        width,
        height,
        MAX_SHADOW_SCRATCH_BYTES,
    )?;
    Ok(bytes)
}

/// Returns the left, right, top, and bottom output halos including spread and translated support.
pub(crate) fn pads(params: RasterParams, spread_extent: u32) -> (u32, u32, u32, u32) {
    (
        spread_extent
            .saturating_add(params.kernel_radius)
            .saturating_add(params.offset_x.saturating_neg().max(0) as u32),
        spread_extent
            .saturating_add(params.kernel_radius)
            .saturating_add(params.offset_x.max(0) as u32),
        spread_extent
            .saturating_add(params.kernel_radius)
            .saturating_add(params.offset_y.saturating_neg().max(0) as u32),
        spread_extent
            .saturating_add(params.kernel_radius)
            .saturating_add(params.offset_y.max(0) as u32),
    )
}

/// Builds one output region with horizontal then vertical scalar convolution.
fn render_region(
    geometry: ShadowGeometry,
    params: RasterParams,
    x: u32,
    y: u32,
    width: u32,
    height: u32,
    scratch_limit: usize,
) -> Result<(usize, Vec<u8>), ShadowError> {
    let extra = params.spread.abs().ceil() as u32;
    let (pad_left, _pad_right, pad_top, _pad_bottom) = pads(params, extra);
    let source_height = geometry
        .height()
        .checked_add(extra.saturating_mul(2))
        .ok_or(ShadowError::SizeOverflow)?;
    let scratch = scratch_size(width, source_height, height, params.kernel_radius)?;
    if scratch > scratch_limit {
        return Err(ShadowError::SizeOverflow);
    }
    let kernel = gaussian_kernel(params.sigma, params.kernel_radius);
    let sample_count = usize::try_from(width)
        .ok()
        .and_then(|w| {
            usize::try_from(source_height)
                .ok()
                .and_then(|h| w.checked_mul(h))
        })
        .ok_or(ShadowError::SizeOverflow)?;
    let mut horizontal = Vec::new();
    horizontal
        .try_reserve_exact(sample_count)
        .map_err(|_| ShadowError::SizeOverflow)?;
    horizontal.resize(sample_count, 0.0_f64);
    let width_usize = usize::try_from(width).map_err(|_| ShadowError::SizeOverflow)?;
    for source_y in 0..source_height {
        let source_y_i64 = i64::from(source_y);
        let source_y_index = usize::try_from(source_y).map_err(|_| ShadowError::SizeOverflow)?;
        for out_x in 0..width {
            let output_x = x.checked_add(out_x).ok_or(ShadowError::SizeOverflow)?;
            let x_rel = i64::from(output_x) - i64::from(pad_left) - i64::from(params.offset_x);
            let mut value = 0.0_f64;
            for (kernel_index, weight) in kernel.iter().enumerate() {
                let tap = i64::try_from(kernel_index).map_err(|_| ShadowError::SizeOverflow)?
                    - i64::from(params.kernel_radius);
                let source_x = x_rel - tap + i64::from(extra);
                value += weight * coverage(geometry, params, source_x, source_y_i64, extra);
            }
            let out_x_index = usize::try_from(out_x).map_err(|_| ShadowError::SizeOverflow)?;
            horizontal[source_y_index * width_usize + out_x_index] = value;
        }
    }
    let output_len = usize::try_from(width)
        .ok()
        .and_then(|w| usize::try_from(height).ok().and_then(|h| w.checked_mul(h)))
        .ok_or(ShadowError::SizeOverflow)?;
    let mut output = Vec::new();
    output
        .try_reserve_exact(output_len)
        .map_err(|_| ShadowError::SizeOverflow)?;
    output.resize(output_len, 0_u8);
    for out_y in 0..height {
        let output_y = y.checked_add(out_y).ok_or(ShadowError::SizeOverflow)?;
        let out_y_index = usize::try_from(out_y).map_err(|_| ShadowError::SizeOverflow)?;
        let y_rel = i64::from(output_y) - i64::from(pad_top) - i64::from(params.offset_y);
        for out_x in 0..width {
            let mut value = 0.0_f64;
            for (kernel_index, weight) in kernel.iter().enumerate() {
                let tap = i64::try_from(kernel_index).map_err(|_| ShadowError::SizeOverflow)?
                    - i64::from(params.kernel_radius);
                let source_y = y_rel - tap + i64::from(extra);
                if source_y >= 0 && source_y < i64::from(source_height) {
                    let source_y_index =
                        usize::try_from(source_y).map_err(|_| ShadowError::SizeOverflow)?;
                    let out_x_index =
                        usize::try_from(out_x).map_err(|_| ShadowError::SizeOverflow)?;
                    value += weight * horizontal[source_y_index * width_usize + out_x_index];
                }
            }
            let out_x_index = usize::try_from(out_x).map_err(|_| ShadowError::SizeOverflow)?;
            output[out_y_index * width_usize + out_x_index] =
                (value.clamp(0.0, 1.0) * params.opacity * 255.0 + 0.5).floor() as u8;
        }
    }
    Ok((scratch, output))
}

/// Computes a 4×4 deterministic coverage sample of the expanded rounded rectangle.
fn coverage(
    geometry: ShadowGeometry,
    params: RasterParams,
    source_x: i64,
    source_y: i64,
    extra: u32,
) -> f64 {
    let x = source_x - i64::from(extra);
    let y = source_y - i64::from(extra);
    if x < -i64::from(extra)
        || y < -i64::from(extra)
        || x >= i64::from(geometry.width()) + i64::from(extra)
        || y >= i64::from(geometry.height()) + i64::from(extra)
    {
        return 0.0;
    }
    let radii = params
        .radii
        .map(|radius| f64::from((radius + params.spread).max(0.0)));
    let left = -f64::from(params.spread);
    let top = -f64::from(params.spread);
    let right = f64::from(geometry.width()) + f64::from(params.spread);
    let bottom = f64::from(geometry.height()) + f64::from(params.spread);
    let mut inside = 0_u32;
    for sy in 0..4 {
        for sx in 0..4 {
            let px = x as f64 + (f64::from(sx) + 0.5) * 0.25;
            let py = y as f64 + (f64::from(sy) + 0.5) * 0.25;
            if rounded_rect_contains(px, py, left, top, right, bottom, radii) {
                inside += 1;
            }
        }
    }
    f64::from(inside) / 16.0
}

/// Tests a point against four independently rounded corners.
fn rounded_rect_contains(
    x: f64,
    y: f64,
    left: f64,
    top: f64,
    right: f64,
    bottom: f64,
    radii: [f64; 4],
) -> bool {
    if x < left || x >= right || y < top || y >= bottom {
        return false;
    }
    let corners = [
        (left, top, radii[0]),
        (right, top, radii[1]),
        (right, bottom, radii[2]),
        (left, bottom, radii[3]),
    ];
    for (index, (edge_x, edge_y, radius)) in corners.into_iter().enumerate() {
        let radius = radius.min((right - left).min(bottom - top) * 0.5);
        if radius == 0.0 {
            continue;
        }
        let in_corner_x = if index == 0 || index == 3 {
            x < edge_x + radius
        } else {
            x >= edge_x - radius
        };
        let in_corner_y = if index < 2 {
            y < edge_y + radius
        } else {
            y >= edge_y - radius
        };
        if in_corner_x && in_corner_y {
            let center_x = if index == 0 || index == 3 {
                edge_x + radius
            } else {
                edge_x - radius
            };
            let center_y = if index < 2 {
                edge_y + radius
            } else {
                edge_y - radius
            };
            let dx = x - center_x;
            let dy = y - center_y;
            return dx * dx + dy * dy <= radius * radius;
        }
    }
    true
}

/// Builds a finite normalized one-dimensional Gaussian kernel with a deterministic radius.
fn gaussian_kernel(sigma: f32, radius: u32) -> Vec<f64> {
    let mut weights = Vec::with_capacity((radius as usize).saturating_mul(2).saturating_add(1));
    if sigma == 0.0 {
        for tap in -(radius as i32)..=radius as i32 {
            weights.push(if tap == 0 { 1.0 } else { 0.0 });
        }
        return weights;
    }
    let sigma = f64::from(sigma);
    let denominator = 2.0 * sigma * sigma;
    let mut total = 0.0_f64;
    for tap in -(radius as i32)..=radius as i32 {
        let distance = f64::from(tap);
        let weight = (-distance * distance / denominator).exp();
        weights.push(weight);
        total += weight;
    }
    for weight in &mut weights {
        *weight /= total;
    }
    weights
}

/// Checks temporary allocation arithmetic before any convolution buffer is reserved.
fn scratch_size(
    width: u32,
    source_height: u32,
    output_height: u32,
    kernel_radius: u32,
) -> Result<usize, ShadowError> {
    let intermediate = usize::try_from(width)
        .ok()
        .and_then(|w| {
            usize::try_from(source_height)
                .ok()
                .and_then(|h| w.checked_mul(h))
        })
        .and_then(|samples| samples.checked_mul(size_of::<f64>()))
        .ok_or(ShadowError::SizeOverflow)?;
    let output = usize::try_from(width)
        .ok()
        .and_then(|w| {
            usize::try_from(output_height)
                .ok()
                .and_then(|h| w.checked_mul(h))
        })
        .ok_or(ShadowError::SizeOverflow)?;
    let kernel = usize::try_from(kernel_radius)
        .ok()
        .and_then(|radius| radius.checked_mul(2).and_then(|taps| taps.checked_add(1)))
        .and_then(|taps| taps.checked_mul(size_of::<f64>()))
        .ok_or(ShadowError::SizeOverflow)?;
    intermediate
        .checked_add(output)
        .and_then(|total| total.checked_add(kernel))
        .ok_or(ShadowError::SizeOverflow)
}
