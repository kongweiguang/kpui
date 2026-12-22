// @author kongweiguang

//! DirectWrite glyph-run analysis and on-demand grayscale or ClearType textures.

use crate::TextError;
use crate::cache_bridge::BackendInner;
use crate::com::{self, vtables::DWriteRect};
use crate::{GlyphBitmap, GlyphPixelFormat, GlyphRasterRequest};

/// Rasterizes the cached one-glyph DirectWrite descriptor at the requested phase and format.
pub(crate) fn rasterize(
    inner: &BackendInner,
    request: &GlyphRasterRequest,
) -> Result<GlyphBitmap, TextError> {
    if !request.font_size().0.is_finite() || request.font_size().0 <= 0.0 {
        return Err(TextError::InvalidRasterRequest);
    }
    let descriptor = inner
        .descriptor(request.cache_id())
        .ok_or(TextError::BackendUnavailable)?;
    if u32::from(descriptor.glyph_id) != request.glyph_id()
        || !descriptor.font_em_size.is_finite()
        || descriptor.font_em_size <= 0.0
    {
        return Err(TextError::InvalidRasterRequest);
    }
    let analysis = com::create_glyph_analysis(
        &inner.factory,
        com::GlyphAnalysisInput {
            face: descriptor.face.as_ref(),
            glyph: descriptor.glyph_id,
            em_size: descriptor.font_em_size,
            advance: descriptor.advance,
            offset: descriptor.offset,
            scale: descriptor.scale,
            phase_q2: request.subpixel_phase_q2(),
        },
    )?;
    let bounds = com::alpha_bounds(&analysis, true)?;
    let width = bounds.right.saturating_sub(bounds.left);
    let height = bounds.bottom.saturating_sub(bounds.top);
    if width < 0 || height < 0 {
        return Err(TextError::InvalidRasterBuffer);
    }
    let width = u16::try_from(width).map_err(|_| TextError::InvalidRasterBuffer)?;
    let height = u16::try_from(height).map_err(|_| TextError::InvalidRasterBuffer)?;
    let bytes = usize::from(width)
        .checked_mul(usize::from(height))
        .and_then(|pixels| pixels.checked_mul(3))
        .ok_or(TextError::InvalidRasterBuffer)?;
    let mut clear_coverage = vec![0; bytes];
    if !clear_coverage.is_empty() {
        com::create_alpha_texture(&analysis, bounds, true, &mut clear_coverage)?;
    }
    verify_coverage_in_bounds(
        &clear_coverage,
        width,
        height,
        bounds,
        descriptor.ink_bounds,
        descriptor.scale,
    )?;
    let bearing_x = i16::try_from(bounds.left).map_err(|_| TextError::InvalidRasterBuffer)?;
    let bearing_y =
        i16::try_from(bounds.top.saturating_neg()).map_err(|_| TextError::InvalidRasterBuffer)?;
    match request.pixel_format() {
        GlyphPixelFormat::ClearTypeRgb8 => {
            GlyphBitmap::new_cleartype(width, height, bearing_x, bearing_y, clear_coverage)
        }
        GlyphPixelFormat::Grayscale8 => {
            let grayscale = clear_coverage
                .chunks_exact(3)
                .map(|channels| {
                    let luminance = u16::from(channels[0]) * 54
                        + u16::from(channels[1]) * 183
                        + u16::from(channels[2]) * 19;
                    ((luminance + 128) / 256) as u8
                })
                .collect();
            GlyphBitmap::new(width, height, bearing_x, bearing_y, grayscale)
        }
        _ => Err(TextError::InvalidRasterRequest),
    }
}

/// Confirms every nonzero ClearType channel is inside the texture rectangle DirectWrite returned.
fn verify_coverage_in_bounds(
    coverage: &[u8],
    width: u16,
    height: u16,
    bounds: DWriteRect,
    ink: kpui_types::Rect<kpui_types::Px>,
    scale: f32,
) -> Result<(), TextError> {
    let expected = usize::from(width)
        .checked_mul(usize::from(height))
        .and_then(|pixels| pixels.checked_mul(3))
        .ok_or(TextError::InvalidRasterBuffer)?;
    if coverage.len() != expected || !scale.is_finite() || scale <= 0.0 {
        return Err(TextError::InvalidRasterBuffer);
    }
    if bounds.right < bounds.left || bounds.bottom < bounds.top {
        return Err(TextError::InvalidRasterBuffer);
    }
    let tolerance = 1.0 / scale.max(1.0);
    for (index, pixel) in coverage.chunks_exact(3).enumerate() {
        if pixel.iter().all(|channel| *channel == 0) {
            continue;
        }
        let x = (index % usize::from(width)) as f32;
        let y = (index / usize::from(width)) as f32;
        let center_x = (bounds.left as f32 + x + 0.5) / scale;
        let center_y = (bounds.top as f32 + y + 0.5) / scale;
        if center_x < ink.origin.x.0 - tolerance
            || center_x > ink.max_x() + tolerance
            || center_y < ink.origin.y.0 - tolerance
            || center_y > ink.max_y() + tolerance
        {
            return Err(TextError::InvalidLayoutMetrics);
        }
    }
    Ok(())
}
