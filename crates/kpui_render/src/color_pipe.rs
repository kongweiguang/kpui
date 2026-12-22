// @author kongweiguang

//! Seven-step premultiplied sRGB compositing primitives shared by CPU and GPU backends.

/// Divides an 8-bit channel product by 255 with the specified unbiased integer rounding.
#[must_use]
pub const fn round_div_255(value: u32) -> u8 {
    let rounded = value + 128 + ((value + 128) >> 8);
    let result = rounded >> 8;
    if result > 255 { 255 } else { result as u8 }
}

/// Converts straight sRGB RGBA bytes to premultiplied sRGB bytes.
#[must_use]
pub const fn premul_srgb(color: [u8; 4]) -> [u8; 4] {
    [
        round_div_255(color[0] as u32 * color[3] as u32),
        round_div_255(color[1] as u32 * color[3] as u32),
        round_div_255(color[2] as u32 * color[3] as u32),
        color[3],
    ]
}

/// Adjusts grayscale edge coverage with a closed integer S-curve controlled by foreground luma.
///
/// The cubic term pushes midrange coverage away from one half; its strength is zero at neutral
/// luma and grows symmetrically toward black or white so dark and light stems keep comparable edge contrast.
#[must_use]
pub fn stem_contrast_adjust(cov: u8, fg_luma: u8) -> u8 {
    let c = i64::from(cov);
    let luma_distance = (i64::from(fg_luma) * 2 - 255).abs();
    let polynomial = c * (255 - c) * (2 * c - 255) * luma_distance;
    let denominator = 4 * 255_i64 * 255 * 255;
    let delta = round_signed_ratio(polynomial, denominator);
    (c + delta).clamp(0, 255) as u8
}

/// Computes an sRGB-weighted foreground luma byte for the stem-contrast adjustment.
#[must_use]
pub const fn srgb_luma(color: [u8; 3]) -> u8 {
    ((77u32 * color[0] as u32 + 150u32 * color[1] as u32 + 29u32 * color[2] as u32 + 128) >> 8)
        as u8
}

/// Applies corrected grayscale coverage to a premultiplied source RGBA value.
#[must_use]
pub fn apply_mono_coverage(source: [u8; 4], coverage: u8, fg_luma: u8) -> [u8; 4] {
    let cov = u32::from(stem_contrast_adjust(coverage, fg_luma));
    let alpha = round_div_255(u32::from(source[3]) * cov);
    [
        round_div_255(u32::from(source[0]) * cov).min(alpha),
        round_div_255(u32::from(source[1]) * cov).min(alpha),
        round_div_255(u32::from(source[2]) * cov).min(alpha),
        alpha,
    ]
}

/// Porter-Duff source-over blend for premultiplied sRGB byte channels.
#[must_use]
pub fn src_over_premultiplied(source: [u8; 4], destination: [u8; 4]) -> [u8; 4] {
    let inverse_alpha = 255 - u32::from(source[3]);
    let alpha =
        u32::from(source[3]) + u32::from(round_div_255(u32::from(destination[3]) * inverse_alpha));
    let out_alpha = alpha.min(255) as u8;
    let mut output = [0; 4];
    for channel in 0..3 {
        let value = u32::from(source[channel])
            + u32::from(round_div_255(
                u32::from(destination[channel]) * inverse_alpha,
            ));
        output[channel] = (value.min(255) as u8).min(out_alpha);
    }
    output[3] = out_alpha;
    output
}

/// Blends linear ClearType RGB coverage over an opaque sRGB destination without touching alpha.
///
/// Returns `None` unless both the destination and foreground are fully opaque; callers then use `MonoGlyph`.
#[must_use]
pub fn cleartype_blend_opaque(
    destination: [u8; 4],
    foreground: [u8; 4],
    coverage_rgb: [u8; 3],
) -> Option<[u8; 4]> {
    if destination[3] != 255 || foreground[3] != 255 {
        return None;
    }
    let mut output = [0; 4];
    for channel in 0..3 {
        let cov = u32::from(coverage_rgb[channel]);
        let weighted =
            u32::from(foreground[channel]) * cov + u32::from(destination[channel]) * (255 - cov);
        output[channel] = round_div_255(weighted);
    }
    output[3] = destination[3];
    Some(output)
}

/// Clamps one normalized channel and quantizes with `floor(value * 255 + 0.5)`.
#[must_use]
pub fn clamp_quantize(value: f64, alpha: u8) -> u8 {
    if !value.is_finite() {
        return 0;
    }
    (value.clamp(0.0, f64::from(alpha) / 255.0) * 255.0 + 0.5).floor() as u8
}

fn round_signed_ratio(numerator: i64, denominator: i64) -> i64 {
    if numerator < 0 {
        -((-numerator + denominator / 2) / denominator)
    } else {
        (numerator + denominator / 2) / denominator
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn seven_step_premultiplied_srgb_vectors_are_stable() {
        assert_eq!(round_div_255(200 * 128), 100);
        assert_eq!(premul_srgb([200, 100, 50, 128]), [100, 50, 25, 128]);
        assert_eq!(stem_contrast_adjust(64, 0), 58);
        assert_eq!(stem_contrast_adjust(192, 255), 198);
        assert_eq!(
            apply_mono_coverage([100, 50, 25, 128], 64, 0),
            [23, 11, 6, 29]
        );
        assert_eq!(
            src_over_premultiplied([40, 20, 10, 64], [20, 30, 40, 128]),
            [55, 42, 40, 160]
        );
        assert_eq!(
            cleartype_blend_opaque([0, 80, 255, 255], [255, 120, 0, 255], [128, 64, 200]),
            Some([128, 90, 55, 255])
        );
        assert_eq!(
            cleartype_blend_opaque([0, 0, 0, 128], [255, 255, 255, 255], [255; 3]),
            None
        );
        assert_eq!(clamp_quantize(1.2, 200), 200);
    }
}
