// @author kongweiguang

//! Font fallback mapping and coalesced handling for unsupported text.

use crate::TextError;
use crate::cache_bridge::{BackendInner, FontSnapshot};
use crate::com::analysis_sink::AnalysisSource;
use crate::com::{
    self, ComPtr,
    analysis_sink::AnalysisData,
    vtables::{DWriteScriptAnalysis, IDWriteFont, IDWriteFontFace},
};
use crate::utf16::Utf16Text;
use kpui_text::{FontLookupResult, FontResourceLease, ParagraphRequest, TextSpanStyle};
use kpui_types::Revision;
use std::hash::{Hash, Hasher};
use std::sync::Arc;

const MAX_ZERO_PROGRESS_RETRIES: usize = 4;

/// One style, script, direction, and fallback-font run in source order.
#[derive(Debug)]
pub(crate) struct FontSegment {
    pub(crate) start_unit: usize,
    pub(crate) end_unit: usize,
    pub(crate) start_byte: usize,
    pub(crate) style: TextSpanStyle,
    pub(crate) face: Arc<ComPtr<IDWriteFontFace>>,
    pub(crate) resource: FontResourceLease,
    pub(crate) font_scale: f32,
    pub(crate) script: DWriteScriptAnalysis,
    pub(crate) bidi_level: u8,
}

/// Inputs for fallback mapping of one hard-line UTF-16 range.
pub(crate) struct FallbackLine<'a> {
    pub(crate) inner: &'a BackendInner,
    pub(crate) snapshot: &'a FontSnapshot,
    pub(crate) request: &'a ParagraphRequest,
    pub(crate) source: &'a AnalysisSource,
    pub(crate) analysis: &'a AnalysisData,
    pub(crate) mapped: &'a Utf16Text,
    pub(crate) start_unit: usize,
    pub(crate) end_unit: usize,
    pub(crate) font_revision: Revision,
}

/// Resolves the requested range into bounded runs that always advance by a full scalar.
pub(crate) fn map_line(input: FallbackLine<'_>) -> Result<Vec<FontSegment>, TextError> {
    let requested_family = if input.request.font_family() == "system-ui" {
        "Segoe UI"
    } else {
        input.request.font_family()
    };
    let family: Vec<u16> = requested_family.encode_utf16().collect();
    let family_hash = family_hash(input.request.font_family());
    let mut result = Vec::new();
    let mut position = input.start_unit;
    while position < input.end_unit {
        let step = map_one_range(&input, &family, family_hash, position)?;
        if let Some(segment) = step.segment {
            result.push(segment);
        }
        position = step.next_unit;
    }
    Ok(result)
}

#[derive(Debug)]
struct FallbackStep {
    segment: Option<FontSegment>,
    next_unit: usize,
}

/// Resolves one style and script slice through the requested face and system fallback.
fn map_one_range(
    input: &FallbackLine<'_>,
    family: &[u16],
    family_hash: u64,
    position: usize,
) -> Result<FallbackStep, TextError> {
    let byte = input
        .mapped
        .unit_to_byte(position)
        .ok_or(TextError::InvalidLayoutMetrics)?;
    let style = style_at(input.request, byte);
    let range_end = run_boundary(
        input.request,
        input.analysis,
        input.mapped,
        position,
        input.end_unit,
        style,
    );
    let range_length =
        u32::try_from(range_end - position).map_err(|_| TextError::BudgetExhausted)?;
    let base_font = super::find_requested_font(&input.snapshot.collection, family, style)?;
    let (mapped_length, font, scale) = map_with_progress(
        input.snapshot,
        input.source,
        position,
        range_length,
        family,
        style,
    )?;
    let base_supported = match base_font.as_ref() {
        Some(base) => super::font_supports_text(base, &input.mapped.units()[position..range_end])?,
        None => false,
    };
    let count = if base_supported {
        range_end - position
    } else {
        safe_mapping_length(input.mapped, position, range_end, mapped_length as usize)
    };
    if !base_supported && (count == 0 || font.is_none()) {
        return Ok(skip_missing_range(input, position, count, family_hash));
    }
    let (face, font_scale) = select_font_face(base_font, font, base_supported, scale)?;
    let resource = FontResourceLease::from_arc(Arc::clone(&face));
    let next_unit = if base_supported {
        range_end
    } else {
        position.saturating_add(count).min(input.end_unit)
    };
    let start_byte = input
        .mapped
        .unit_to_byte(position)
        .ok_or(TextError::InvalidLayoutMetrics)?;
    let segment = FontSegment {
        start_unit: position,
        end_unit: next_unit,
        start_byte,
        style,
        face,
        resource,
        font_scale,
        script: resolved_script(
            input.request,
            input.analysis,
            input.mapped,
            position,
            input.end_unit,
        ),
        bidi_level: input
            .analysis
            .bidi_levels
            .get(position)
            .copied()
            .unwrap_or(0),
    };
    Ok(FallbackStep {
        segment: Some(segment),
        next_unit,
    })
}

/// Skips one unsupported mapping while recording its scalar range in the coalesced cache.
fn skip_missing_range(
    input: &FallbackLine<'_>,
    position: usize,
    count: usize,
    family_hash: u64,
) -> FallbackStep {
    record_missing_range(
        input.inner,
        input.mapped,
        position,
        position.saturating_add(count.max(1)),
        family_hash,
        input.font_revision,
    );
    let next_unit = input
        .mapped
        .next_scalar_unit(position)
        .unwrap_or(input.end_unit)
        .min(input.end_unit);
    FallbackStep {
        segment: None,
        next_unit,
    }
}

/// Selects the requested face when it covers the run, otherwise the DirectWrite fallback face.
fn select_font_face(
    base_font: Option<ComPtr<IDWriteFont>>,
    mapped_font: Option<ComPtr<IDWriteFont>>,
    use_base: bool,
    scale: f32,
) -> Result<(Arc<ComPtr<IDWriteFontFace>>, f32), TextError> {
    if use_base {
        let font = base_font.ok_or(TextError::BackendUnavailable)?;
        return Ok((Arc::new(com::font_face(&font)?), 1.0));
    }
    if !scale.is_finite() || scale <= 0.0 {
        return Err(TextError::InvalidFontSize);
    }
    let font = mapped_font.ok_or(TextError::BackendUnavailable)?;
    Ok((Arc::new(com::font_face(&font)?), scale))
}

/// Retries zero-length fallback results a fixed number of times without looping on a missing font.
fn map_with_progress(
    snapshot: &FontSnapshot,
    source: &AnalysisSource,
    position: usize,
    length: u32,
    family: &[u16],
    style: TextSpanStyle,
) -> Result<(u32, Option<ComPtr<IDWriteFont>>, f32), TextError> {
    for _ in 0..MAX_ZERO_PROGRESS_RETRIES {
        let mapped = com::map_characters(
            &snapshot.fallback,
            com::MapCharactersInput {
                source: source.as_raw(),
                position: u32::try_from(position).map_err(|_| TextError::BudgetExhausted)?,
                length,
                collection: &snapshot.collection,
                family,
                weight: style.weight(),
                italic: style.is_italic(),
            },
        )?;
        if mapped.0 != 0 {
            return Ok(mapped);
        }
    }
    Ok((0, None, 1.0))
}

/// Clips DirectWrite's mapped length to a valid UTF-16 scalar boundary and the requested run.
fn safe_mapping_length(mapped: &Utf16Text, position: usize, end: usize, count: usize) -> usize {
    let mut safe = count.min(end.saturating_sub(position));
    while safe > 0 && mapped.unit_to_byte(position.saturating_add(safe)).is_none() {
        safe -= 1;
    }
    if safe == 0 {
        mapped
            .next_scalar_unit(position)
            .unwrap_or(end)
            .min(end)
            .saturating_sub(position)
    } else {
        safe
    }
}

/// Records each unsupported scalar through the controller's coalesced bounded negative cache.
fn record_missing_range(
    inner: &BackendInner,
    mapped: &Utf16Text,
    start: usize,
    end: usize,
    family_hash: u64,
    revision: Revision,
) {
    let mut position = start;
    while position < end {
        let Some(next) = mapped.next_scalar_unit(position) else {
            break;
        };
        let codepoint = codepoint_at(mapped, position);
        match inner
            .controller
            .begin_missing_font_lookup(codepoint, family_hash, revision)
        {
            FontLookupResult::Leader(guard) => guard.finish(true),
            FontLookupResult::KnownMissing | FontLookupResult::Found | FontLookupResult::Stale => {}
            _ => {}
        }
        position = next.min(end);
    }
}

/// Returns the scalar value starting at a valid UTF-16 boundary.
fn codepoint_at(mapped: &Utf16Text, position: usize) -> u32 {
    let first = mapped.units().get(position).copied().unwrap_or(0xfffd);
    if (0xd800..=0xdbff).contains(&first) {
        let second = mapped.units().get(position + 1).copied().unwrap_or(0xfffd);
        0x10000 + ((u32::from(first) - 0xd800) << 10) + (u32::from(second) - 0xdc00)
    } else {
        u32::from(first)
    }
}

/// Chooses the active style for a valid UTF-8 byte position.
fn style_at(request: &ParagraphRequest, byte: usize) -> TextSpanStyle {
    request
        .spans()
        .iter()
        .find(|span| span.range().start <= byte && byte < span.range().end)
        .map_or_else(|| request.base_style(), |span| *span.style())
}

/// Finds the next style, script, or `BiDi` boundary without crossing the hard line.
fn run_boundary(
    request: &ParagraphRequest,
    analysis: &AnalysisData,
    mapped: &Utf16Text,
    position: usize,
    line_end: usize,
    style: TextSpanStyle,
) -> usize {
    let byte = mapped.unit_to_byte(position).unwrap_or(0);
    let mut end = line_end;
    for span in request.spans() {
        if span.range().start > byte {
            end = end.min(
                mapped
                    .byte_to_unit(span.range().start)
                    .map_or(line_end, |unit| unit as usize),
            );
        }
        if span.range().end > byte {
            end = end.min(
                mapped
                    .byte_to_unit(span.range().end)
                    .map_or(line_end, |unit| unit as usize),
            );
        }
        if span.range().start <= byte && byte < span.range().end && *span.style() != style {
            end = end.min(
                mapped
                    .byte_to_unit(span.range().end)
                    .map_or(line_end, |unit| unit as usize),
            );
        }
    }
    let script = resolved_script(request, analysis, mapped, position, line_end);
    let level = analysis.bidi_levels.get(position).copied();
    for index in position.saturating_add(1)..line_end {
        if analysis.bidi_levels.get(index).copied() != level {
            end = end.min(index);
            break;
        }
        if !is_script_neutral(request, mapped, index)
            && analysis
                .scripts
                .get(index)
                .is_some_and(|next| next.script != script.script)
        {
            end = end.min(index);
            break;
        }
    }
    if end <= position {
        mapped
            .next_scalar_unit(position)
            .unwrap_or(line_end)
            .min(line_end)
    } else {
        end
    }
}

/// Resolves common punctuation and symbols to the next strong script in the line.
fn resolved_script(
    request: &ParagraphRequest,
    analysis: &AnalysisData,
    mapped: &Utf16Text,
    position: usize,
    line_end: usize,
) -> DWriteScriptAnalysis {
    if !is_script_neutral(request, mapped, position) {
        return analysis
            .scripts
            .get(position)
            .copied()
            .unwrap_or(DWriteScriptAnalysis {
                script: 0,
                shapes: 0,
            });
    }
    for index in position.saturating_add(1)..line_end {
        if !is_script_neutral(request, mapped, index)
            && let Some(script) = analysis.scripts.get(index)
        {
            return *script;
        }
    }
    analysis
        .scripts
        .get(position)
        .copied()
        .unwrap_or(DWriteScriptAnalysis {
            script: 0,
            shapes: 0,
        })
}

/// Identifies common punctuation, numbers, symbols, and spacing that inherit nearby script context.
fn is_script_neutral(request: &ParagraphRequest, mapped: &Utf16Text, unit: usize) -> bool {
    let Some(byte) = mapped.unit_to_byte(unit) else {
        return true;
    };
    request.text()[byte..]
        .chars()
        .next()
        .is_none_or(|scalar| !scalar.is_alphabetic())
}

/// Hashes the requested family name for negative lookup identity.
fn family_hash(family: &str) -> u64 {
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    family.hash(&mut hasher);
    hasher.finish()
}
