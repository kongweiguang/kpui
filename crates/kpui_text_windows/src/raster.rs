// @author kongweiguang

//! Canonical-origin DirectWrite glyph rasterization and explicit coverage formats.

use crate::TextError;
use crate::cache_bridge::BackendInner;
use crate::com::{self, ComPtr, vtables::DWriteRect};
use crate::{GlyphBitmap, GlyphPixelFormat, GlyphRasterRequest};
use kpui_text::RasterMode;

/// Rasterizes a retained glyph from its run lease or the bounded compatibility descriptor cache.
pub(crate) fn rasterize(
    inner: &BackendInner,
    request: &GlyphRasterRequest,
) -> Result<GlyphBitmap, TextError> {
    if !request.font_size().0.is_finite() || request.font_size().0 <= 0.0 {
        return Err(TextError::InvalidRasterRequest);
    }
    let cached = inner.descriptor(request.cache_id());
    let raster = retained_raster_inputs(inner, request, cached.as_deref())?;
    if u32::from(raster.glyph_id) != request.glyph_id()
        || !raster.em_size.is_finite()
        || raster.em_size <= 0.0
        || !raster.scale.is_finite()
        || raster.scale <= 0.0
    {
        return Err(TextError::InvalidRasterRequest);
    }
    validate_coverage_mode(request.pixel_format(), raster.key_mode)?;
    let clear_source = true;
    let canonical_advance =
        com::canonical_glyph_advance(raster.face, raster.glyph_id, raster.em_size)?;
    let analysis = com::create_glyph_analysis(
        &inner.factory,
        com::GlyphAnalysisInput {
            face: raster.face,
            glyph: raster.glyph_id,
            em_size: raster.em_size,
            advance: canonical_advance,
            offset: Default::default(),
            scale: raster.scale,
            phase_q2: request.subpixel_phase_q2(),
        },
    )?;
    let bounds = com::alpha_bounds(&analysis, clear_source)?;
    let width = bounds.right.saturating_sub(bounds.left);
    let height = bounds.bottom.saturating_sub(bounds.top);
    if width < 0 || height < 0 {
        return Err(TextError::InvalidRasterBuffer);
    }
    let width = u16::try_from(width).map_err(|_| TextError::InvalidRasterBuffer)?;
    let height = u16::try_from(height).map_err(|_| TextError::InvalidRasterBuffer)?;
    let channels = 3usize;
    let bytes = usize::from(width)
        .checked_mul(usize::from(height))
        .and_then(|pixels| pixels.checked_mul(channels))
        .ok_or(TextError::InvalidRasterBuffer)?;
    let mut coverage = vec![0; bytes];
    if !coverage.is_empty() {
        com::create_alpha_texture(&analysis, bounds, clear_source, &mut coverage)?;
    }
    verify_coverage_in_bounds(
        &coverage,
        width,
        height,
        channels,
        bounds,
        raster.ink_bounds,
        raster.scale,
    )?;
    let bearing_x = i16::try_from(bounds.left).map_err(|_| TextError::InvalidRasterBuffer)?;
    let bearing_y =
        i16::try_from(bounds.top.saturating_neg()).map_err(|_| TextError::InvalidRasterBuffer)?;
    if request.pixel_format() == GlyphPixelFormat::ClearTypeRgb8 {
        GlyphBitmap::new_cleartype(width, height, bearing_x, bearing_y, coverage)
    } else {
        let grayscale = coverage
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
}

/// Borrowed raster inputs resolved from the retained lease or compatibility descriptor.
struct RetainedRasterInputs<'a> {
    face: &'a ComPtr<com::vtables::IDWriteFontFace>,
    glyph_id: u16,
    em_size: f32,
    scale: f32,
    ink_bounds: Option<kpui_types::Rect<kpui_types::Px>>,
    key_mode: RasterMode,
}

/// Resolves the immutable run lease and checks that every retained key dimension agrees.
fn retained_raster_inputs<'a>(
    inner: &BackendInner,
    request: &'a GlyphRasterRequest,
    cached: Option<&'a crate::cache_bridge::GlyphRunDescriptor>,
) -> Result<RetainedRasterInputs<'a>, TextError> {
    match (
        request.font_binding(),
        request.font_resource_lease(),
        request.glyph_key_lease(),
    ) {
        (Some(binding), Some(resource), Some(key_lease)) => {
            let key = key_lease.key().ok_or(TextError::InvalidRasterRequest)?;
            let face = resource
                .resource::<ComPtr<com::vtables::IDWriteFontFace>>()
                .ok_or(TextError::InvalidRasterRequest)?;
            if !binding.matches(resource)
                || key_lease.glyph_id() != request.cache_id()
                || key_lease.registry_id() != inner.registry.registry_id()
                || key.font_id() != binding.resource().get()
                || key.font_resource_revision() != binding.resource_revision()
                || key.variation_instance() != binding.variation_instance()
                || key.size_q6() != binding.raster_size_q6()
                || u32::from(key.glyph_id()) != request.glyph_id()
            {
                return Err(TextError::InvalidRasterRequest);
            }
            Ok(RetainedRasterInputs {
                face,
                glyph_id: key.glyph_id(),
                em_size: f32::from(binding.raster_size_q6())
                    / 64.0
                    / request.scale_factor().get() as f32,
                scale: request.scale_factor().get() as f32,
                ink_bounds: cached.map(|descriptor| descriptor.ink_bounds),
                key_mode: key.raster_mode(),
            })
        }
        _ => {
            let descriptor = cached.ok_or(TextError::BackendUnavailable)?;
            let key_lease = descriptor
                .key_lease
                .as_ref()
                .ok_or(TextError::BackendUnavailable)?;
            let key = key_lease.key().ok_or(TextError::BackendUnavailable)?;
            let face = descriptor
                .resource
                .resource::<ComPtr<com::vtables::IDWriteFontFace>>()
                .ok_or(TextError::BackendUnavailable)?;
            if !descriptor.binding.matches(&descriptor.resource)
                || key_lease.registry_id() != inner.registry.registry_id()
                || key.glyph_id() != descriptor.glyph_id
            {
                return Err(TextError::InvalidRasterRequest);
            }
            Ok(RetainedRasterInputs {
                face,
                glyph_id: descriptor.glyph_id,
                em_size: descriptor.font_em_size,
                scale: descriptor.scale,
                ink_bounds: Some(descriptor.ink_bounds),
                key_mode: key.raster_mode(),
            })
        }
    }
}
fn validate_coverage_mode(format: GlyphPixelFormat, mode: RasterMode) -> Result<(), TextError> {
    let valid = matches!(
        (format, mode),
        (GlyphPixelFormat::Grayscale8, RasterMode::Grayscale)
            | (GlyphPixelFormat::ClearTypeRgb8, RasterMode::Subpixel)
    );
    if valid {
        Ok(())
    } else {
        Err(TextError::InvalidRasterRequest)
    }
}

/// Verifies all nonzero coverage remains inside DirectWrite's canonical texture rectangle.
fn verify_coverage_in_bounds(
    coverage: &[u8],
    width: u16,
    height: u16,
    channels: usize,
    bounds: DWriteRect,
    ink: Option<kpui_types::Rect<kpui_types::Px>>,
    scale: f32,
) -> Result<(), TextError> {
    let expected = usize::from(width)
        .checked_mul(usize::from(height))
        .and_then(|pixels| pixels.checked_mul(channels))
        .ok_or(TextError::InvalidRasterBuffer)?;
    if coverage.len() != expected || !scale.is_finite() || scale <= 0.0 {
        return Err(TextError::InvalidRasterBuffer);
    }
    if bounds.right < bounds.left || bounds.bottom < bounds.top {
        return Err(TextError::InvalidRasterBuffer);
    }
    let Some(ink) = ink else { return Ok(()) };
    let tolerance = 1.0 / scale.max(1.0);
    for (index, pixel) in coverage.chunks_exact(channels).enumerate() {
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
