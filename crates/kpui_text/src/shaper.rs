// @author kongweiguang

//! Shared deterministic line breaking (supporting `\n` hard breaks without `max_width`), glyph ink overhang calculation, and bitmap rasterization kernel.

mod wrapping;

use crate::keys::{GlyphRasterKey, global_glyph_key_registry, hash_text_context, quantize_px_q6};
use crate::paragraph::{
    LineMetrics, ParagraphLayout, ParagraphLayoutParts, ParagraphRequest, PositionedGlyph,
    PositionedGlyphRun, TextRange, TextSpanStyle, WrapMode,
};
use crate::{
    FontResourceLease, GlyphBitmap, GlyphKeyLease, GlyphRasterRequest, ParagraphMetrics,
    ReservationBackedBuilder, RunFontBinding, TextError, TextMemoryController,
};
use kpui_types::{Px, Rect, Size};
use std::sync::Arc;
use wrapping::{char_advance, split_hard_lines, wrap_segment};

/// Geometric coefficient config for backends, keeping hard line breaks and ink overhang invariants consistent between `PinnedPortable` and `DirectWrite` before native shaping is wired in.
#[derive(Clone, Copy, Debug)]
pub struct DeterministicMetricsModel {
    pub ascii_width_factor: f32,
    pub wide_width_factor: f32,
    pub line_height_min_factor: f32,
    pub aa_fringe_px: f32,
    pub italic_overhang_factor: f32,
    pub backend_salt: u64,
}

#[derive(Clone, Copy)]
struct ResolvedLineParams {
    style: TextSpanStyle,
    font_px: f32,
    size_q6: u16,
    font_context_hash: u64,
    line_h: f32,
    baseline_offset: f32,
    left_overhang: f32,
    right_overhang: f32,
    wrap_limit: Option<f32>,
}

fn validate_and_resolve_params(
    request: &ParagraphRequest,
    model: DeterministicMetricsModel,
) -> Result<ResolvedLineParams, TextError> {
    let style = request.base_style();
    let font_px = style.font_size().0;
    if !font_px.is_finite()
        || font_px <= 0.0
        || !style.line_height_factor().is_finite()
        || style.line_height_factor() <= 0.0
    {
        return Err(TextError::InvalidFontSize);
    }
    let size_q6 = quantize_px_q6(style.font_size(), request.scale_factor())?;
    if let Some(limit) = request.max_width()
        && (!limit.0.is_finite() || limit.0 < 0.0)
    {
        return Err(TextError::InvalidMaxWidth);
    }
    let line_h = (font_px * style.line_height_factor().max(model.line_height_min_factor)).ceil();
    let baseline_offset = (font_px * 0.82).round().clamp(1.0, line_h);
    let left_overhang = model.aa_fringe_px
        + if style.is_italic() {
            font_px * 0.08
        } else {
            0.0
        };
    let right_overhang = model.aa_fringe_px
        + if style.is_italic() {
            font_px * model.italic_overhang_factor
        } else {
            font_px * 0.04
        };
    let wrap_limit = match (request.wrap_mode(), request.max_width()) {
        (WrapMode::NoWrap, _) | (_, None) => None,
        (_, Some(w)) => Some(w.0.max(font_px * model.ascii_width_factor)),
    };
    Ok(ResolvedLineParams {
        style,
        font_px,
        size_q6,
        font_context_hash: hash_text_context(request),
        line_h,
        baseline_offset,
        left_overhang,
        right_overhang,
        wrap_limit,
    })
}

/// Lays out a paragraph with exact `\n` / `\r\n` hard breaks, optional width-based soft wrapping, and italic/AA overhang expansion of `ink_bounds`.
///
/// Invariants:
/// 1. Even when `max_width == None` or `WrapMode::NoWrap`, every `\n` splits a distinct visual line (`"a\nb"` yields 2 lines, `"a\nb\n"` yields 3 lines);
/// 2. `ink_bounds` strictly encloses all glyphs' anti-aliasing subpixel fringes and italic right overhang (non-empty lines satisfy `ink_bounds.origin.x <= 0` and `ink_bounds.max_x() > advance_bounds.width`).
pub fn layout_with_metrics_model(
    request: &ParagraphRequest,
    model: DeterministicMetricsModel,
) -> Result<Arc<ParagraphLayout>, TextError> {
    let reservation_capacity = request
        .text()
        .len()
        .checked_mul(96)
        .and_then(|bytes| bytes.checked_add(2048))
        .ok_or(TextError::BudgetExhausted)?;
    let _intermediate_reservation =
        ReservationBackedBuilder::new_transient(TextMemoryController::new(), reservation_capacity)?;
    let params = validate_and_resolve_params(request, model)?;
    let geometry = build_synthetic_geometry(request.text(), params, model)?;
    let line_count = (geometry.lines.len() as u32).max(1);
    let total_h = params.line_h * line_count as f32;
    let ink_bounds = geometry.ink_x_span.map_or_else(
        || Rect::from_xywh(0.0, 0.0, 0.0, total_h),
        |(min_x, max_x)| {
            Rect::from_xywh(
                min_x,
                -model.aa_fringe_px,
                (max_x - min_x).max(0.0),
                total_h + model.aa_fringe_px * 2.0,
            )
        },
    );
    let first_base = geometry
        .lines
        .first()
        .map_or(Px(params.baseline_offset), |line| line.baseline_y);
    let last_base = geometry
        .lines
        .last()
        .map_or(first_base, |line| line.baseline_y);
    let parts = ParagraphLayoutParts::new(
        Arc::clone(request.shared_text()),
        ParagraphMetrics::new(
            Size::new(Px(geometry.max_advance), Px(total_h)),
            ink_bounds,
            first_base,
            last_base,
            line_count,
        ),
        geometry.lines,
        geometry.runs,
    )
    .with_source_revision(request.revision())
    .with_scale_factor(request.scale_factor());
    Ok(Arc::new(ParagraphLayout::build_checked(parts)?))
}

struct SyntheticLayoutGeometry {
    lines: Vec<LineMetrics>,
    runs: Vec<PositionedGlyphRun>,
    max_advance: f32,
    ink_x_span: Option<(f32, f32)>,
}

/// Builds visual lines and their stable synthetic font and glyph leases.
fn build_synthetic_geometry(
    text: &str,
    params: ResolvedLineParams,
    model: DeterministicMetricsModel,
) -> Result<SyntheticLayoutGeometry, TextError> {
    let logical_segments = split_hard_lines(text);
    let mut lines = Vec::with_capacity(logical_segments.len());
    let mut runs = Vec::with_capacity(text.chars().count().saturating_add(1));
    let mut max_advance = 0.0f32;
    let mut ink_x_span: Option<(f32, f32)> = None;
    for (seg_start, seg_end) in logical_segments {
        for (line_start, line_end) in wrap_segment(
            &text[seg_start..seg_end],
            seg_start,
            params.font_px,
            params.wrap_limit,
            model,
        ) {
            let line_index = lines.len() as u32;
            let top_y = line_index as f32 * params.line_h;
            let baseline_y = top_y + params.baseline_offset;
            let resource = FontResourceLease::new(params.font_context_hash ^ model.backend_salt);
            let shaped = build_line_glyphs(
                &text[line_start..line_end],
                line_start,
                top_y,
                baseline_y,
                params,
                model,
                &resource,
            )?;
            max_advance = max_advance.max(shaped.advance);
            if !shaped.glyphs.is_empty() {
                ink_x_span = Some(match ink_x_span {
                    None => (shaped.ink_bounds.origin.x.0, shaped.ink_bounds.max_x()),
                    Some((left, right)) => (
                        left.min(shaped.ink_bounds.origin.x.0),
                        right.max(shaped.ink_bounds.max_x()),
                    ),
                });
            }
            lines.push(LineMetrics {
                line_index,
                range: TextRange::new(line_start, line_end),
                top_y: Px(top_y),
                height: Px(params.line_h),
                baseline_y: Px(baseline_y),
                advance_width: Px(shaped.advance),
                ink_bounds: shaped.ink_bounds,
            });
            let binding = RunFontBinding::new(
                resource.resource_id(),
                0,
                0,
                params.style.variation_instance(),
                params.size_q6,
                u16::from(params.style.is_italic()),
            );
            runs.push(
                PositionedGlyphRun::new(line_index, params.style, shaped.glyphs)
                    .with_font_binding(binding, resource)
                    .with_glyph_key_leases(shaped.key_leases),
            );
        }
    }
    Ok(SyntheticLayoutGeometry {
        lines,
        runs,
        max_advance,
        ink_x_span,
    })
}

struct SyntheticLineGlyphs {
    glyphs: Vec<PositionedGlyph>,
    key_leases: Vec<GlyphKeyLease>,
    advance: f32,
    ink_bounds: Rect<Px>,
}

/// Builds glyph records and exact key leases for one synthetic visual line.
fn build_line_glyphs(
    line_str: &str,
    base_offset: usize,
    top_y: f32,
    baseline_y: f32,
    params: ResolvedLineParams,
    model: DeterministicMetricsModel,
    resource: &FontResourceLease,
) -> Result<SyntheticLineGlyphs, TextError> {
    let mut glyphs = Vec::with_capacity(line_str.len());
    let mut key_leases = Vec::with_capacity(line_str.len());
    let mut cursor_x = 0.0f32;
    for (rel_idx, ch) in line_str.char_indices() {
        let adv = char_advance(ch, params.font_px, model);
        let glyph_id = u32::from(ch);
        let raster_key = GlyphRasterKey::new(
            resource.resource_id().get(),
            u16::try_from(glyph_id).unwrap_or(u16::MAX),
            params.size_q6,
        )
        .with_weight(params.style.weight())
        .with_italic(params.style.is_italic())
        .with_variation_hash(params.style.variation_hash())
        .with_variation_instance(params.style.variation_instance())
        .with_font_resource_revision(0);
        let key_lease = global_glyph_key_registry().intern_lease(&raster_key)?;
        let cache_id = key_lease.glyph_id();
        key_leases.push(key_lease);
        let ink_rect = Rect::from_xywh(
            cursor_x - params.left_overhang,
            top_y - model.aa_fringe_px,
            adv + params.left_overhang + params.right_overhang,
            params.line_h + model.aa_fringe_px * 2.0,
        );
        glyphs.push(PositionedGlyph {
            cache_id,
            glyph_id,
            byte_offset: base_offset + rel_idx,
            char_byte_len: ch.len_utf8() as u8,
            x: Px(cursor_x),
            baseline_y: Px(baseline_y),
            advance: Px(adv),
            ink_rect,
        });
        cursor_x += adv;
    }
    let line_ink = if glyphs.is_empty() {
        Rect::from_xywh(0.0, top_y, 0.0, params.line_h)
    } else {
        Rect::from_xywh(
            -params.left_overhang,
            top_y - model.aa_fringe_px,
            cursor_x + params.left_overhang + params.right_overhang,
            params.line_h + model.aa_fringe_px * 2.0,
        )
    };
    Ok(SyntheticLineGlyphs {
        glyphs,
        key_leases,
        advance: cursor_x,
        ink_bounds: line_ink,
    })
}

/// Generates a cross-machine deterministic nonzero-coverage synthetic glyph bitmap (shared by headless rendering and atlas eviction regression tests).
pub fn rasterize_synthetic_glyph(request: &GlyphRasterRequest) -> Result<GlyphBitmap, TextError> {
    let font_px = request.font_size().0;
    if !font_px.is_finite() || font_px <= 0.0 {
        return Err(TextError::InvalidRasterRequest);
    }
    let scale = request.scale_factor().get() as f32;
    let slant_extra = if request.is_italic() {
        (font_px * scale * 0.22).ceil()
    } else {
        1.0
    };
    let w = ((font_px * scale * 0.6 + slant_extra).ceil() as u16).clamp(1, 512);
    let h = ((font_px * scale).ceil() as u16).clamp(1, 512);
    let len = usize::from(w) * usize::from(h);
    let fill_alpha = 180u8.saturating_add((request.glyph_id() as u8) & 0x3F);
    let coverage = vec![fill_alpha; len];
    GlyphBitmap::new(w, h, -1, h as i16, coverage)
}

#[cfg(test)]
mod tests {
    use super::*;
    use kpui_types::{GlyphCacheId, Point, Revision, ScaleFactor};

    const TEST_MODEL: DeterministicMetricsModel = DeterministicMetricsModel {
        ascii_width_factor: 0.5,
        wide_width_factor: 1.0,
        line_height_min_factor: 1.4,
        aa_fringe_px: 1.0,
        italic_overhang_factor: 0.2,
        backend_salt: 0x1234_5678,
    };

    #[test]
    fn italic_weight_and_scale_factor_produce_distinct_glyph_cache_ids() {
        let reg = ParagraphRequest::new("A", TextSpanStyle::new(Px(16.0)));
        let ita = ParagraphRequest::new("A", TextSpanStyle::new(Px(16.0)).with_italic(true));
        let bold = ParagraphRequest::new("A", TextSpanStyle::new(Px(16.0)).with_weight(700));
        let scaled = reg
            .clone()
            .with_scale_factor(ScaleFactor::new(1.25).unwrap());

        let id_reg =
            layout_with_metrics_model(&reg, TEST_MODEL).unwrap().runs()[0].glyphs()[0].cache_id;
        let id_ita =
            layout_with_metrics_model(&ita, TEST_MODEL).unwrap().runs()[0].glyphs()[0].cache_id;
        let id_bold =
            layout_with_metrics_model(&bold, TEST_MODEL).unwrap().runs()[0].glyphs()[0].cache_id;
        let id_scaled = layout_with_metrics_model(&scaled, TEST_MODEL)
            .unwrap()
            .runs()[0]
            .glyphs()[0]
            .cache_id;

        assert_ne!(id_reg, id_ita);
        assert_ne!(id_reg, id_bold);
        assert_ne!(id_reg, id_scaled);
    }

    #[test]
    fn multi_run_hit_test_scans_all_runs_and_build_checked_rejects_bad_offsets() {
        let style_a = TextSpanStyle::new(Px(14.0));
        let style_b = TextSpanStyle::new(Px(14.0)).with_weight(700);
        let line = LineMetrics {
            line_index: 0,
            range: TextRange::new(0, 4),
            top_y: Px(0.0),
            height: Px(20.0),
            baseline_y: Px(14.0),
            advance_width: Px(40.0),
            ink_bounds: Rect::from_xywh(0.0, 0.0, 40.0, 20.0),
        };
        let mk_glyph = |ch: char, byte_offset: usize, x: f32| PositionedGlyph {
            cache_id: GlyphCacheId::new(1 + byte_offset as u64).unwrap(),
            glyph_id: u32::from(ch),
            byte_offset,
            char_byte_len: ch.len_utf8() as u8,
            x: Px(x),
            baseline_y: Px(14.0),
            advance: Px(10.0),
            ink_rect: Rect::from_xywh(x, 0.0, 10.0, 20.0),
        };
        let run0 = PositionedGlyphRun::new(
            0,
            style_a,
            vec![mk_glyph('a', 0, 0.0), mk_glyph('b', 1, 10.0)],
        );
        let run1 = PositionedGlyphRun::new(
            0,
            style_b,
            vec![mk_glyph('c', 2, 20.0), mk_glyph('d', 3, 30.0)],
        );
        let metrics = ParagraphMetrics::new(
            Size::new(Px(40.0), Px(20.0)),
            Rect::from_xywh(0.0, 0.0, 40.0, 20.0),
            Px(14.0),
            Px(14.0),
            1,
        );
        let layout = ParagraphLayout::build_checked(
            ParagraphLayoutParts::new("abcd", metrics.clone(), vec![line], vec![run0, run1])
                .with_source_revision(Revision(1)),
        )
        .unwrap();

        // Hit inside second run ('c' at [20..30) and 'd' at [30..40)) must resolve to byte_offset 2 and 3!
        assert_eq!(
            layout
                .hit_test_point(Point::new(Px(22.0), Px(8.0)))
                .byte_offset(),
            2
        );
        assert_eq!(
            layout
                .hit_test_point(Point::new(Px(32.0), Px(8.0)))
                .byte_offset(),
            3
        );
        assert_eq!(
            layout
                .hit_test_point(Point::new(Px(38.0), Px(8.0)))
                .byte_offset(),
            4
        );

        // Mid-codepoint UTF-8 range on a 2-char CJK string (6 bytes) must be rejected by build_checked.
        let bad_line = LineMetrics {
            range: TextRange::new(0, 2),
            ..line
        };
        assert!(matches!(
            ParagraphLayout::build_checked(
                ParagraphLayoutParts::new("中文", metrics, vec![bad_line], vec![])
                    .with_source_revision(Revision(1)),
            ),
            Err(TextError::InvalidTextRange { .. })
        ));
    }
}
