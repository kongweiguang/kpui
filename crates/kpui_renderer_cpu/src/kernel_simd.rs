// @author kongweiguang

//! Runtime-dispatched premultiplied sRGB tile kernels.

#![allow(
    unsafe_code,
    reason = "This exact file is the isolated AVX2 and NEON intrinsic boundary"
)]

use kpui_render::color_pipe::{
    apply_mono_coverage, cleartype_blend_opaque, round_div_255, src_over_premultiplied,
};
use kpui_scene::{DamageRect, QuadInstance};

use crate::RgbaBuffer;

/// SIMD implementation selected from the current processor's supported instruction sets.
#[non_exhaustive]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SimdIsa {
    /// Portable scalar source-over implementation.
    #[default]
    Scalar,
    /// Eight-pixel AVX2 implementation on x86-64.
    Avx2,
    /// Four-pixel NEON implementation on `AArch64`.
    Neon,
}

/// Detects a usable vector ISA, retaining a portable implementation on every target.
#[must_use]
pub fn detect_simd_isa() -> SimdIsa {
    #[cfg(target_arch = "x86_64")]
    if std::is_x86_feature_detected!("avx2") {
        return SimdIsa::Avx2;
    }
    #[cfg(target_arch = "aarch64")]
    if std::arch::is_aarch64_feature_detected!("neon") {
        return SimdIsa::Neon;
    }
    SimdIsa::Scalar
}

/// Rasterizes one analytic quad intersection in a tile and a physical damage rectangle.
pub(crate) fn rasterize_tile_damage(
    buffer: &mut RgbaBuffer,
    tile_x: u32,
    tile_y: u32,
    quad: &QuadInstance,
    isa: SimdIsa,
    damage: DamageRect,
) {
    if !quad_is_finite(quad) || quad.bounds[2] <= 0.0 || quad.bounds[3] <= 0.0 {
        return;
    }
    let tile = DamageRect::new(
        tile_x as i32,
        tile_y as i32,
        (tile_x + 64).min(buffer.width()) as i32,
        (tile_y + 64).min(buffer.height()) as i32,
    );
    if !tile.intersects(&damage) {
        return;
    }
    if rasterize_integer_fill(buffer, tile_x, tile_y, quad, isa, damage) {
        return;
    }
    rasterize_analytic_quad(buffer, tile_x, tile_y, quad, damage);
}

/// Validates finite geometry before float-to-pixel conversions are performed.
fn quad_is_finite(quad: &QuadInstance) -> bool {
    let [x, y, width, height] = quad.bounds;
    [x, y, width, height, x + width, y + height]
        .iter()
        .all(|value| value.is_finite())
}

/// Uses one SIMD source-over span per row when integer edges have full pixel coverage.
fn rasterize_integer_fill(
    buffer: &mut RgbaBuffer,
    tile_x: u32,
    tile_y: u32,
    quad: &QuadInstance,
    isa: SimdIsa,
    damage: DamageRect,
) -> bool {
    if quad.bounds.iter().any(|value| value.fract() != 0.0)
        || quad.corner_radii_q2 != [0; 4]
        || quad.border_widths_q2 != [0; 4]
    {
        return false;
    }
    let [left, top, width, height] = quad.bounds;
    let x0 = (left as i64)
        .max(i64::from(tile_x))
        .max(i64::from(damage.x0))
        .max(0) as u32;
    let y0 = (top as i64)
        .max(i64::from(tile_y))
        .max(i64::from(damage.y0))
        .max(0) as u32;
    let x1 = ((left + width) as i64)
        .min(i64::from(tile_x + 64))
        .min(i64::from(damage.x1))
        .min(i64::from(buffer.width()))
        .max(0) as u32;
    let y1 = ((top + height) as i64)
        .min(i64::from(tile_y + 64))
        .min(i64::from(damage.y1))
        .min(i64::from(buffer.height()))
        .max(0) as u32;
    if x0 >= x1 || y0 >= y1 {
        return true;
    }
    let first = kpui_types::Color(quad.bg_color_a).to_rgba8_premul();
    let second = kpui_types::Color(quad.bg_color_b).to_rgba8_premul();
    let stride = buffer.width() as usize * 4;
    for y in y0..y1 {
        let amount = ((y as f32 + 0.5 - top) / height).clamp(0.0, 1.0);
        let source = interpolate_color(first, second, amount);
        let start = y as usize * stride + x0 as usize * 4;
        let end = y as usize * stride + x1 as usize * 4;
        blend_solid_span(&mut buffer.bytes_mut()[start..end], source, isa);
    }
    true
}

/// Evaluates one rounded, bordered, or fractional quad with the scalar oracle's exact coverage order.
fn rasterize_analytic_quad(
    buffer: &mut RgbaBuffer,
    tile_x: u32,
    tile_y: u32,
    quad: &QuadInstance,
    damage: DamageRect,
) {
    let (mut x0, mut y0, mut x1, mut y1) =
        pixel_range(quad.bounds, buffer.width(), buffer.height());
    x0 = x0.max(tile_x as usize).max(damage.x0.max(0) as usize);
    y0 = y0.max(tile_y as usize).max(damage.y0.max(0) as usize);
    x1 = x1
        .min((tile_x + 64).min(buffer.width()) as usize)
        .min(damage.x1.max(0).min(buffer.width() as i32) as usize);
    y1 = y1
        .min((tile_y + 64).min(buffer.height()) as usize)
        .min(damage.y1.max(0).min(buffer.height() as i32) as usize);
    let radii = quad.corner_radii_q2.map(|value| f32::from(value) * 0.25);
    let borders = quad.border_widths_q2.map(|value| f32::from(value) * 0.25);
    let outer_color = kpui_types::Color(quad.border_color).to_rgba8_premul();
    let inner_bounds = inset_bounds(quad.bounds, borders);
    let inner_radii = inset_radii(radii, borders);
    let first = kpui_types::Color(quad.bg_color_a).to_rgba8_premul();
    let second = kpui_types::Color(quad.bg_color_b).to_rgba8_premul();
    let stride = buffer.width() as usize * 4;
    for y in y0..y1 {
        let amount = ((y as f32 + 0.5 - quad.bounds[1]) / quad.bounds[3]).clamp(0.0, 1.0);
        let fill = interpolate_color(first, second, amount);
        for x in x0..x1 {
            let px = x as f32 + 0.5;
            let py = y as f32 + 0.5;
            let outer = sdf_coverage(quad.bounds, radii, px, py);
            let inner = sdf_coverage(inner_bounds, inner_radii, px, py).min(outer);
            let source = compose_border_fill(fill, outer_color, inner, outer);
            if source[3] != 0 {
                let offset = y * stride + x * 4;
                let target = &mut buffer.bytes_mut()[offset..offset + 4];
                let output =
                    src_over_premultiplied(source, [target[0], target[1], target[2], target[3]]);
                target.copy_from_slice(&output);
            }
        }
    }
}

/// Returns the scalar reference's one-pixel antialias work rectangle clipped to the viewport.
fn pixel_range(bounds: [f32; 4], width: u32, height: u32) -> (usize, usize, usize, usize) {
    let [x, y, rect_width, rect_height] = bounds;
    let x0 = (x - 1.0).floor().clamp(0.0, width as f32) as usize;
    let y0 = (y - 1.0).floor().clamp(0.0, height as f32) as usize;
    let x1 = (x + rect_width + 1.0).ceil().clamp(0.0, width as f32) as usize;
    let y1 = (y + rect_height + 1.0).ceil().clamp(0.0, height as f32) as usize;
    (x0, y0, x1, y1)
}

/// Evaluates the shared rounded-rectangle signed-distance coverage at one pixel center.
fn sdf_coverage(bounds: [f32; 4], radii: [f32; 4], x: f32, y: f32) -> f32 {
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

/// Shrinks an outer quad by its asymmetric top, right, bottom, and left borders.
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

/// Shrinks inner corner radii by the larger adjacent border on each corner.
fn inset_radii(radii: [f32; 4], borders: [f32; 4]) -> [f32; 4] {
    let [top, right, bottom, left] = borders;
    [
        (radii[0] - top.max(left)).max(0.0),
        (radii[1] - top.max(right)).max(0.0),
        (radii[2] - bottom.max(right)).max(0.0),
        (radii[3] - bottom.max(left)).max(0.0),
    ]
}

/// Interpolates already premultiplied vertical gradient endpoints with scalar-compatible rounding.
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

/// Combines disjoint inner fill and outer border coverage before source-over blending.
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

/// Blends a run of premultiplied RGBA pixels with one source color.
fn blend_solid_span(destination: &mut [u8], source: [u8; 4], isa: SimdIsa) {
    let vector_bytes = match isa {
        #[cfg(target_arch = "x86_64")]
        SimdIsa::Avx2 if destination.len() >= 32 => {
            // SAFETY: dispatch is gated by runtime AVX2 detection and the function processes complete 8-pixel chunks.
            unsafe { blend_avx2(destination, source) };
            destination.len() / 32 * 32
        }
        #[cfg(all(target_arch = "aarch64", target_endian = "little"))]
        SimdIsa::Neon if destination.len() >= 16 => {
            // SAFETY: AArch64 NEON is detected before dispatch and the function processes complete 4-pixel chunks.
            unsafe { blend_neon(destination, source) };
            destination.len() / 16 * 16
        }
        _ => {
            blend_scalar(destination, source);
            return;
        }
    };
    if vector_bytes < destination.len() {
        blend_scalar(&mut destination[vector_bytes..], source);
    }
}

/// Applies the shared `SrcOver` integer formula to each pixel without architecture intrinsics.
fn blend_scalar(destination: &mut [u8], source: [u8; 4]) {
    for pixel in destination.chunks_exact_mut(4) {
        let output = src_over_premultiplied(source, [pixel[0], pixel[1], pixel[2], pixel[3]]);
        pixel.copy_from_slice(&output);
    }
}

#[cfg(target_arch = "x86_64")]
/// Blends complete groups of eight pixels using AVX2 32-bit channel lanes.
///
/// # Safety
/// The caller must gate this function on AVX2 support. `destination` must contain whole RGBA8
/// pixels; the loop only loads and stores eight complete pixels at a time.
#[target_feature(enable = "avx2")]
unsafe fn blend_avx2(destination: &mut [u8], source: [u8; 4]) {
    use std::arch::x86_64::{
        __m256i, _mm256_loadu_si256, _mm256_min_epu32, _mm256_or_si256, _mm256_set1_epi32,
        _mm256_slli_epi32, _mm256_storeu_si256,
    };
    let count = destination.len() / 4 / 8;
    let pixels = destination.as_mut_ptr().cast::<u32>();
    let mask = _mm256_set1_epi32(255);
    let inverse = _mm256_set1_epi32(i32::from(255 - source[3]));
    let red_source = _mm256_set1_epi32(i32::from(source[0]));
    let green_source = _mm256_set1_epi32(i32::from(source[1]));
    let blue_source = _mm256_set1_epi32(i32::from(source[2]));
    let alpha_source = _mm256_set1_epi32(i32::from(source[3]));
    for index in 0..count {
        // SAFETY: the loop index addresses eight complete pixels within the checked slice; unaligned access is intentional.
        let packed = unsafe { _mm256_loadu_si256(pixels.add(index * 8).cast::<__m256i>()) };
        let red = blend_channel_avx2::<0>(packed, red_source, inverse, mask);
        let green = blend_channel_avx2::<8>(packed, green_source, inverse, mask);
        let blue = blend_channel_avx2::<16>(packed, blue_source, inverse, mask);
        let alpha = blend_channel_avx2::<24>(packed, alpha_source, inverse, mask);
        let red = _mm256_min_epu32(red, alpha);
        let green = _mm256_min_epu32(green, alpha);
        let blue = _mm256_min_epu32(blue, alpha);
        let packed_out = _mm256_or_si256(
            _mm256_or_si256(red, _mm256_slli_epi32::<8>(green)),
            _mm256_or_si256(
                _mm256_slli_epi32::<16>(blue),
                _mm256_slli_epi32::<24>(alpha),
            ),
        );
        // SAFETY: this store writes exactly the same eight in-range pixels loaded above.
        unsafe { _mm256_storeu_si256(pixels.add(index * 8).cast::<__m256i>(), packed_out) };
    }
}

#[cfg(target_arch = "x86_64")]
/// Computes one AVX2 channel of the exact integer source-over equation.
#[target_feature(enable = "avx2")]
fn blend_channel_avx2<const SHIFT: i32>(
    packed: std::arch::x86_64::__m256i,
    source: std::arch::x86_64::__m256i,
    inverse: std::arch::x86_64::__m256i,
    mask: std::arch::x86_64::__m256i,
) -> std::arch::x86_64::__m256i {
    use std::arch::x86_64::{
        _mm256_add_epi32, _mm256_and_si256, _mm256_mullo_epi32, _mm256_srli_epi32,
    };
    let destination = _mm256_and_si256(_mm256_srli_epi32::<SHIFT>(packed), mask);
    let product = _mm256_mullo_epi32(destination, inverse);
    let rounded = round_div_255_avx2(product);
    _mm256_add_epi32(source, rounded)
}

#[cfg(target_arch = "x86_64")]
/// Computes the exact `(x + 128 + ((x + 128) >> 8)) >> 8` byte division in AVX2 lanes.
#[target_feature(enable = "avx2")]
fn round_div_255_avx2(product: std::arch::x86_64::__m256i) -> std::arch::x86_64::__m256i {
    use std::arch::x86_64::{_mm256_add_epi32, _mm256_set1_epi32, _mm256_srli_epi32};
    let biased = _mm256_add_epi32(product, _mm256_set1_epi32(128));
    _mm256_srli_epi32::<8>(_mm256_add_epi32(biased, _mm256_srli_epi32::<8>(biased)))
}

#[cfg(all(target_arch = "aarch64", target_endian = "little"))]
/// Blends complete groups of four pixels using NEON 32-bit channel lanes.
///
/// # Safety
/// The caller must gate this function on AArch64 NEON support. `destination` must contain whole
/// RGBA8 pixels; the loop only loads and stores four complete pixels at a time.
#[target_feature(enable = "neon")]
unsafe fn blend_neon(destination: &mut [u8], source: [u8; 4]) {
    use std::arch::aarch64::{
        uint32x4_t, vaddq_u32, vandq_u32, vdupq_n_u32, vld1q_u32, vminq_u32, vmulq_u32, vorrq_u32,
        vshlq_n_u32, vshrq_n_u32, vst1q_u32,
    };
    let count = destination.len() / 4 / 4;
    let pixels = destination.as_mut_ptr().cast::<u32>();
    let mask = vdupq_n_u32(255);
    let inverse = vdupq_n_u32(u32::from(255 - source[3]));
    let red_source = vdupq_n_u32(u32::from(source[0]));
    let green_source = vdupq_n_u32(u32::from(source[1]));
    let blue_source = vdupq_n_u32(u32::from(source[2]));
    let alpha_source = vdupq_n_u32(u32::from(source[3]));
    for index in 0..count {
        // SAFETY: the loop index addresses four complete pixels within the checked slice.
        let packed = unsafe { vld1q_u32(pixels.add(index * 4)) };
        let red = blend_channel_neon::<0>(packed, red_source, inverse, mask);
        let green = blend_channel_neon::<8>(packed, green_source, inverse, mask);
        let blue = blend_channel_neon::<16>(packed, blue_source, inverse, mask);
        let alpha = blend_channel_neon::<24>(packed, alpha_source, inverse, mask);
        let red = vminq_u32(red, alpha);
        let green = vminq_u32(green, alpha);
        let blue = vminq_u32(blue, alpha);
        let packed_out = vorrq_u32(
            vorrq_u32(red, vshlq_n_u32::<8>(green)),
            vorrq_u32(vshlq_n_u32::<16>(blue), vshlq_n_u32::<24>(alpha)),
        );
        // SAFETY: this store writes exactly the same four in-range pixels loaded above.
        unsafe { vst1q_u32(pixels.add(index * 4), packed_out) };
    }
}

#[cfg(all(target_arch = "aarch64", target_endian = "little"))]
/// Computes one NEON channel of the exact integer source-over equation.
#[target_feature(enable = "neon")]
fn blend_channel_neon<const SHIFT: i32>(
    packed: std::arch::aarch64::uint32x4_t,
    source: std::arch::aarch64::uint32x4_t,
    inverse: std::arch::aarch64::uint32x4_t,
    mask: std::arch::aarch64::uint32x4_t,
) -> std::arch::aarch64::uint32x4_t {
    use std::arch::aarch64::{vaddq_u32, vandq_u32, vdupq_n_u32, vmulq_u32, vshrq_n_u32};
    let destination = match SHIFT {
        0 => vandq_u32(packed, mask),
        8 => vandq_u32(vshrq_n_u32::<8>(packed), mask),
        16 => vandq_u32(vshrq_n_u32::<16>(packed), mask),
        _ => vandq_u32(vshrq_n_u32::<24>(packed), mask),
    };
    let biased = vaddq_u32(vmulq_u32(destination, inverse), vdupq_n_u32(128));
    let rounded = vshrq_n_u32::<8>(vaddq_u32(biased, vshrq_n_u32::<8>(biased)));
    vaddq_u32(source, rounded)
}

/// Applies mono glyph coverage with the shared contrast curve and exact byte blend.
#[allow(
    dead_code,
    reason = "Reserved as the common mono glyph pixel kernel for typed tile batches"
)]
#[must_use]
pub(crate) fn blend_mono_pixel(
    destination: [u8; 4],
    foreground: [u8; 4],
    coverage: u8,
    foreground_luma: u8,
) -> [u8; 4] {
    let source = apply_mono_coverage(foreground, coverage, foreground_luma);
    src_over_premultiplied(source, destination)
}

/// Applies opaque-backdrop ClearType coverage while keeping the destination alpha unchanged.
#[allow(
    dead_code,
    reason = "Reserved as the common ClearType pixel kernel for typed tile batches"
)]
#[must_use]
pub(crate) fn blend_cleartype_pixel(
    destination: [u8; 4],
    foreground: [u8; 4],
    coverage: [u8; 3],
) -> Option<[u8; 4]> {
    cleartype_blend_opaque(destination, foreground, coverage)
}

/// Composites an isolated layer after applying group opacity exactly once.
#[allow(
    dead_code,
    reason = "Reserved as the shared isolated-layer pixel kernel"
)]
#[must_use]
pub(crate) fn composite_group_pixel(destination: [u8; 4], layer: [u8; 4], opacity: u8) -> [u8; 4] {
    let scaled = layer.map(|channel| round_div_255(u32::from(channel) * u32::from(opacity)));
    src_over_premultiplied(scaled, destination)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Checks that mono, ClearType, and isolated layer kernels retain the shared equations.
    #[test]
    fn coverage_and_isolated_composite_kernels_keep_shared_semantics() {
        assert_eq!(blend_mono_pixel([0; 4], [255; 4], 255, 255), [255; 4]);
        assert_eq!(
            blend_cleartype_pixel([20, 40, 60, 255], [255, 255, 255, 255], [255; 3]),
            Some([255; 4])
        );
        assert_eq!(
            composite_group_pixel([0; 4], [255, 255, 255, 255], 128),
            [128; 4]
        );
    }
}
