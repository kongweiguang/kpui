// @author kongweiguang

//! Font selection, HarfRust run shaping, and Skrifa advance and outline-bound metrics.

use crate::fonts::{FONTS, FontAsset, FontKind};
use harfrust::{
    BufferClusterLevel, Direction, GlyphInfo, GlyphPosition, ShaperData, ShaperInstance,
    UnicodeBuffer,
};
use kpui_text::{
    FontResourceLease, GlyphKeyLease, GlyphKeyRegistry, GlyphRasterKey, PositionedGlyph,
    RunFontBinding, TextError, TextSpanStyle, VariationAxisCoordinate, VariationInstanceId,
};
use kpui_types::{GlyphCacheId, Px, Rect, ScaleFactor};
use skrifa::{FontRef, GlyphId, MetadataProvider, instance::Size};
use std::collections::HashMap;
use std::sync::{Mutex, MutexGuard};

#[derive(Clone, Copy, Debug)]
pub(crate) struct GlyphRasterDescriptor {
    pub font_id: u64,
    pub weight: u16,
    pub italic: bool,
    pub missing: bool,
    pub variation_instance: VariationInstanceId,
}

#[derive(Clone, Debug)]
pub(crate) struct ShapedRun {
    pub glyphs: Vec<PositionedGlyph>,
    pub advance: f32,
    pub ink_bounds: Rect<Px>,
    pub resource: FontResourceLease,
    pub binding: RunFontBinding,
    pub key_leases: Vec<GlyphKeyLease>,
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct FontChoice {
    pub asset: FontAsset,
    pub missing: bool,
}

/// Chooses a pinned face by script and falls back only to a face that maps the base scalar.
pub(crate) fn choose_font(cluster: &str, style: TextSpanStyle) -> FontChoice {
    let primary = cluster.chars().find(|ch| !is_ignorable(*ch)).unwrap_or(' ');
    let desired = preferred_kind(primary, style);
    if let Some(asset) = FONTS
        .iter()
        .find(|asset| asset.kind == desired && font_covers(asset, primary))
    {
        return FontChoice {
            asset: *asset,
            missing: false,
        };
    }
    if let Some(asset) = FONTS.iter().find(|asset| font_covers(asset, primary)) {
        return FontChoice {
            asset: *asset,
            missing: false,
        };
    }
    FontChoice {
        asset: FONTS[0],
        missing: true,
    }
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct RunShapeContext<'a> {
    pub choice: FontChoice,
    pub global_start: usize,
    pub baseline: f32,
    pub x_origin: f32,
    pub bidi_level: u8,
    pub locale: &'a str,
    pub scale_factor: ScaleFactor,
    pub style: TextSpanStyle,
    pub reservation: &'a kpui_text::ReservationBackedBuilder,
}

#[derive(Clone, Copy)]
struct GlyphPositionContext<'a, 'font> {
    text: &'a str,
    infos: &'a [GlyphInfo],
    info: &'a GlyphInfo,
    position: &'a GlyphPosition,
    run: RunShapeContext<'a>,
    metrics: &'a skrifa::metrics::GlyphMetrics<'font>,
    upem: f32,
    pen_x: f32,
}

/// Shapes one homogeneous directional run and attaches precise glyph cache identities.
pub(crate) fn shape_run(
    text: &str,
    context: RunShapeContext<'_>,
    registry: &GlyphKeyRegistry,
    descriptors: &Mutex<HashMap<GlyphCacheId, GlyphRasterDescriptor>>,
) -> Result<ShapedRun, TextError> {
    let estimated = text
        .len()
        .checked_mul(96)
        .and_then(|bytes| bytes.checked_add(1024))
        .ok_or(TextError::BudgetExhausted)?;
    let _run_reservation = context.reservation.reserve_allocation(estimated)?;
    let font =
        FontRef::new(context.choice.asset.bytes).map_err(|_| TextError::BackendUnavailable)?;
    let shaper_data = ShaperData::new(&font);
    let instance = (context.choice.asset.kind == FontKind::Variable).then(|| {
        ShaperInstance::from_variations(&font, [("wght", f32::from(context.style.weight()))])
    });
    let variation = variation_instance(context.choice.asset.kind, context.style)?;
    let resource = portable_resource(context.choice.asset.id);
    let raster_size_q6 =
        kpui_text::quantize_px_q6(context.style.font_size(), context.scale_factor)?;
    let shaper = shaper_data
        .shaper(&font)
        .instance(instance.as_ref())
        .build();
    let shaped = shaper.shape(make_buffer(text, context), &[]);
    let skrifa_bytes: &[u8] = context.choice.asset.bytes;
    let skrifa_font = FontRef::new(skrifa_bytes).map_err(|_| TextError::BackendUnavailable)?;
    let location = variation_location(
        &skrifa_font,
        context.choice.asset.kind,
        context.style.weight(),
        variation,
    );
    let metrics = skrifa_font.glyph_metrics(Size::new(context.style.font_size().0), &location);
    let positions = shaped.glyph_positions();
    let infos = shaped.glyph_infos();
    let upem = shaper.units_per_em().max(1) as f32;
    let total_advance = positions
        .iter()
        .map(|position| (position.x_advance as f32 / upem * context.style.font_size().0).abs())
        .sum();
    let mut pen_x = 0.0f32;
    let mut glyphs = Vec::with_capacity(infos.len());
    let mut key_leases = Vec::with_capacity(infos.len());
    let mut ink = None;
    for (info, position) in infos.iter().zip(positions) {
        let input = GlyphPositionContext {
            text,
            infos,
            info,
            position,
            run: context,
            metrics: &metrics,
            upem,
            pen_x,
        };
        let (glyph, glyph_ink, key_lease) =
            position_glyph(input, registry, descriptors, &resource, variation)?;
        merge_ink(&mut ink, glyph_ink);
        pen_x += glyph.advance.0;
        glyphs.push(glyph);
        key_leases.push(key_lease);
    }
    let mut paired: Vec<_> = glyphs.into_iter().zip(key_leases).collect();
    paired.sort_by(|left, right| left.0.x.0.total_cmp(&right.0.x.0));
    let (glyphs, key_leases): (Vec<_>, Vec<_>) = paired.into_iter().unzip();
    Ok(ShapedRun {
        glyphs,
        advance: total_advance,
        ink_bounds: ink_rect(ink, context.x_origin, context.baseline),
        resource: resource.clone(),
        binding: RunFontBinding::new(
            resource.resource_id(),
            1,
            0,
            variation,
            raster_size_q6,
            u16::from(context.style.is_italic())
                | (u16::from(context.choice.asset.kind == FontKind::Emoji) << 1)
                | (u16::from(context.choice.missing) << 2),
        ),
        key_leases,
    })
}

/// Creates a HarfRust buffer with explicit script direction before inferring script and language.
fn make_buffer(text: &str, context: RunShapeContext<'_>) -> UnicodeBuffer {
    let mut buffer = UnicodeBuffer::new();
    for (offset, ch) in text.char_indices() {
        buffer.add(ch, offset as u32);
    }
    buffer.set_direction(if context.bidi_level % 2 == 1 {
        Direction::RightToLeft
    } else {
        Direction::LeftToRight
    });
    buffer.set_cluster_level(BufferClusterLevel::MonotoneGraphemes);
    if let Ok(language) = context.locale.parse() {
        buffer.set_language(language);
    }
    buffer.guess_segment_properties();
    buffer
}

/// Positions and keys one glyph using a compact borrowed placement context.
fn position_glyph(
    input: GlyphPositionContext<'_, '_>,
    registry: &GlyphKeyRegistry,
    descriptors: &Mutex<HashMap<GlyphCacheId, GlyphRasterDescriptor>>,
    resource: &FontResourceLease,
    variation: VariationInstanceId,
) -> Result<(PositionedGlyph, Rect<Px>, GlyphKeyLease), TextError> {
    let context = input.run;
    let glyph_id = input.info.glyph_id;
    let advance =
        (input.position.x_advance as f32 / input.upem * context.style.font_size().0).abs();
    let glyph_x = context.x_origin
        + input.pen_x
        + input.position.x_offset as f32 / input.upem * context.style.font_size().0;
    let baseline = context.baseline
        - input.position.y_offset as f32 / input.upem * context.style.font_size().0;
    let ink = glyph_ink_bounds(
        input.metrics,
        GlyphId::new(glyph_id),
        context.choice.missing,
        glyph_x,
        baseline,
        context.style,
    );
    let key_lease = intern_glyph(
        context,
        glyph_id,
        registry,
        descriptors,
        resource,
        variation,
    )?;
    let glyph = PositionedGlyph {
        cache_id: key_lease.glyph_id(),
        glyph_id,
        byte_offset: context.global_start + input.info.cluster as usize,
        char_byte_len: cluster_length(input.text, input.infos, input.info.cluster as usize),
        x: Px(glyph_x),
        baseline_y: Px(baseline),
        advance: Px(advance),
        ink_rect: ink,
    };
    Ok((glyph, ink, key_lease))
}

/// Interns the full raster key and records the font data needed to rasterize it.
fn intern_glyph(
    context: RunShapeContext<'_>,
    glyph_id: u32,
    registry: &GlyphKeyRegistry,
    descriptors: &Mutex<HashMap<GlyphCacheId, GlyphRasterDescriptor>>,
    resource: &FontResourceLease,
    variation: VariationInstanceId,
) -> Result<GlyphKeyLease, TextError> {
    let gid = u16::try_from(glyph_id).map_err(|_| TextError::InvalidRasterRequest)?;
    let key = GlyphRasterKey::new(
        resource.resource_id().get(),
        gid,
        kpui_text::quantize_px_q6(context.style.font_size(), context.scale_factor)?,
    )
    .with_font_resource_revision(1)
    .with_variation_hash(context.style.variation_hash())
    .with_variation_instance(variation)
    .with_weight(context.style.weight())
    .with_italic(context.style.is_italic())
    .with_raster_mode(if context.choice.asset.kind == FontKind::Emoji {
        kpui_text::RasterMode::Color
    } else {
        kpui_text::RasterMode::Grayscale
    });
    let key_lease = registry.intern_lease(&key)?;
    lock_descriptors(descriptors).insert(
        key_lease.glyph_id(),
        GlyphRasterDescriptor {
            font_id: context.choice.asset.id,
            weight: context.style.weight(),
            italic: context.style.is_italic(),
            missing: context.choice.missing,
            variation_instance: variation,
        },
    );
    Ok(key_lease)
}

/// Resolves the exact font lease retained for one pinned embedded asset.
fn portable_resource(asset_id: u64) -> FontResourceLease {
    static RESOURCES: std::sync::OnceLock<[FontResourceLease; 7]> = std::sync::OnceLock::new();
    let resources = RESOURCES
        .get_or_init(|| std::array::from_fn(|index| FontResourceLease::new(index as u64 + 1)));
    usize::try_from(asset_id.saturating_sub(1))
        .ok()
        .and_then(|index| resources.get(index))
        .cloned()
        .unwrap_or_else(|| FontResourceLease::new(asset_id))
}

/// Interns the resolved normalized weight coordinate for variable font instances.
fn variation_instance(
    kind: FontKind,
    style: TextSpanStyle,
) -> Result<VariationInstanceId, TextError> {
    if !style.variation_instance().is_empty() {
        return Ok(style.variation_instance());
    }
    if kind != FontKind::Variable {
        return Ok(VariationInstanceId::NONE);
    }
    let normalized_weight = ((f32::from(style.weight()) - 500.0) / 400.0).clamp(-1.0, 1.0);
    kpui_text::global_variation_registry().intern(&[VariationAxisCoordinate::new(
        u32::from_be_bytes(*b"wght"),
        normalized_weight,
    )])
}

/// Converts accumulated outline bounds into a paragraph-local rectangle.
fn ink_rect(ink: Option<(f32, f32, f32, f32)>, x: f32, y: f32) -> Rect<Px> {
    ink.map_or(
        Rect::from_xywh(x, y, 0.0, 0.0),
        |(left, top, right, bottom)| Rect::from_xywh(left, top, right - left, bottom - top),
    )
}

/// Returns the preferred subset font class for one representative scalar.
fn preferred_kind(ch: char, style: TextSpanStyle) -> FontKind {
    let value = ch as u32;
    if matches!(value, 0x1f000..=0x1faff | 0x2600..=0x27bf) {
        FontKind::Emoji
    } else if matches!(value, 0x0600..=0x08ff | 0xfb50..=0xfdff | 0xfe70..=0xfeff) {
        FontKind::Arabic
    } else if matches!(value, 0x0590..=0x05ff | 0xfb1d..=0xfb4f) {
        FontKind::Hebrew
    } else if matches!(value, 0x2e80..=0x9fff | 0xf900..=0xfaff) {
        FontKind::Cjk
    } else if style.is_italic() {
        FontKind::Italic
    } else if style.weight() != 400 {
        FontKind::Variable
    } else {
        FontKind::Regular
    }
}

/// Tests whether a pinned font maps the requested scalar through its OpenType cmap.
fn font_covers(asset: &FontAsset, ch: char) -> bool {
    FontRef::new(asset.bytes)
        .ok()
        .is_some_and(|font| font.charmap().map(ch).is_some())
}

/// Filters join controls and variation selectors when choosing a subset face.
fn is_ignorable(ch: char) -> bool {
    ch == '\u{200d}' || matches!(ch as u32, 0xfe00..=0xfe0f | 0xe0100..=0xe01ef)
}

/// Resolves Skrifa normalized coordinates for variable-font metrics.
pub(crate) fn variation_location(
    font: &FontRef<'_>,
    kind: FontKind,
    weight: u16,
    variation: VariationInstanceId,
) -> skrifa::instance::Location {
    if kind == FontKind::Variable {
        let normalized_weight = kpui_text::global_variation_registry()
            .coordinates(variation)
            .and_then(|axes| {
                axes.into_iter()
                    .find(|axis| axis.tag() == u32::from_be_bytes(*b"wght"))
            })
            .map(|axis| axis.value());
        let design_weight = normalized_weight.map_or(f32::from(weight), |value| {
            (500.0 + value * 400.0).clamp(100.0, 900.0)
        });
        font.axes().location([("wght", design_weight)])
    } else {
        skrifa::instance::Location::default()
    }
}

/// Measures the byte span represented by a shaping cluster up to the next cluster start.
fn cluster_length(text: &str, infos: &[GlyphInfo], cluster: usize) -> u8 {
    let end = infos
        .iter()
        .map(|info| info.cluster as usize)
        .filter(|offset| *offset > cluster)
        .min()
        .unwrap_or(text.len());
    end.saturating_sub(cluster).min(usize::from(u8::MAX)) as u8
}

/// Builds an overhang-inclusive logical ink box from Skrifa's scaled outline bounds.
fn glyph_ink_bounds(
    metrics: &skrifa::metrics::GlyphMetrics<'_>,
    glyph: GlyphId,
    missing: bool,
    x: f32,
    baseline: f32,
    style: TextSpanStyle,
) -> Rect<Px> {
    let margin = 1.0
        + if style.is_italic() {
            style.font_size().0 * 0.08
        } else {
            0.0
        };
    if missing {
        let width = style.font_size().0 * 0.62;
        return Rect::from_xywh(
            x - margin,
            baseline - style.font_size().0 * 0.82 - margin,
            width + margin * 2.0,
            style.font_size().0 + margin * 2.0,
        );
    }
    let Some(bounds) = metrics.bounds(glyph) else {
        return Rect::from_xywh(x, baseline, 0.0, 0.0);
    };
    let left = x + bounds.x_min - margin;
    let top = baseline - bounds.y_max - margin;
    Rect::from_xywh(
        left,
        top,
        (bounds.x_max - bounds.x_min + margin * 2.0).max(0.0),
        (bounds.y_max - bounds.y_min + margin * 2.0).max(0.0),
    )
}

/// Expands one line ink accumulator by a glyph's overhang-inclusive rectangle.
fn merge_ink(accumulator: &mut Option<(f32, f32, f32, f32)>, rect: Rect<Px>) {
    if rect.size.width.0 <= 0.0 || rect.size.height.0 <= 0.0 {
        return;
    }
    *accumulator = Some(match *accumulator {
        Some((left, top, right, bottom)) => (
            left.min(rect.origin.x.0),
            top.min(rect.origin.y.0),
            right.max(rect.max_x()),
            bottom.max(rect.max_y()),
        ),
        None => (rect.origin.x.0, rect.origin.y.0, rect.max_x(), rect.max_y()),
    });
}

/// Locks glyph descriptors while recovering poisoned test or worker state.
pub(crate) fn lock_descriptors(
    descriptors: &Mutex<HashMap<GlyphCacheId, GlyphRasterDescriptor>>,
) -> MutexGuard<'_, HashMap<GlyphCacheId, GlyphRasterDescriptor>> {
    descriptors
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}
