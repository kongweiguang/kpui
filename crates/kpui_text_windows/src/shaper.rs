// @author kongweiguang

//! DirectWrite paragraph shaping, hard-break handling, and checked layout assembly.

#![allow(
    unsafe_code,
    reason = "This module is the DirectWrite glyph analyzer FFI boundary."
)]

pub(crate) mod analysis;
pub(crate) mod fallback;
pub(crate) mod grapheme;
mod layout;
pub(crate) mod runs;
pub(crate) mod wrapping;
pub(crate) use layout::shape_paragraph;

use crate::TextError;
use crate::com::ComPtr;
use crate::com::vtables::*;
use core::mem::size_of;
use kpui_text::{AllocationReservation, ReservationBackedBuilder};

#[derive(Debug)]
pub(crate) struct NativeGlyphs {
    pub(crate) clusters: Vec<u16>,
    pub(crate) text_properties: Vec<DWriteShapingTextProperties>,
    pub(crate) indices: Vec<u16>,
    pub(crate) properties: Vec<DWriteShapingGlyphProperties>,
    pub(crate) advances: Vec<f32>,
    pub(crate) offsets: Vec<DWriteGlyphOffset>,
    pub(crate) count: usize,
    _reservation: AllocationReservation,
}

/// DirectWrite shaping inputs for one homogeneous run.
pub(crate) struct GlyphShapeInput<'a> {
    pub(crate) analyzer: &'a ComPtr<IDWriteTextAnalyzer1>,
    pub(crate) text: &'a [u16],
    pub(crate) face: &'a ComPtr<IDWriteFontFace>,
    pub(crate) script: &'a DWriteScriptAnalysis,
    pub(crate) rtl: bool,
    pub(crate) locale: &'a [u16],
    pub(crate) em_size: f32,
    pub(crate) reservation: &'a ReservationBackedBuilder,
}

/// Calls DirectWrite's two analyzer methods with checked, growable output buffers.
pub(crate) fn shape_glyphs(input: GlyphShapeInput<'_>) -> Result<NativeGlyphs, TextError> {
    if input.text.is_empty() || !input.em_size.is_finite() || input.em_size <= 0.0 {
        return Err(TextError::InvalidFontSize);
    }
    let mut capacity = input
        .text
        .len()
        .saturating_mul(2)
        .saturating_add(16)
        .max(16);
    for _ in 0..4 {
        if capacity > 1_000_000 {
            return Err(TextError::BudgetExhausted);
        }
        if let Some(shaped) = shape_at_capacity(&input, capacity)? {
            return Ok(shaped);
        }
        capacity = capacity.saturating_mul(2);
    }
    Err(TextError::BudgetExhausted)
}

/// Performs one bounded `GetGlyphs` and `GetGlyphPlacements` attempt.
fn shape_at_capacity(
    input: &GlyphShapeInput<'_>,
    capacity: usize,
) -> Result<Option<NativeGlyphs>, TextError> {
    let text_len = u32::try_from(input.text.len()).map_err(|_| TextError::BudgetExhausted)?;
    let mut locale_z = input.locale.to_vec();
    locale_z.push(0);
    let mut features = [
        DWriteFontFeature {
            name_tag: open_type_tag(*b"liga"),
            parameter: 1,
        },
        DWriteFontFeature {
            name_tag: open_type_tag(*b"calt"),
            parameter: 1,
        },
    ];
    let feature_set = DWriteTypographicFeatures {
        features: features.as_mut_ptr(),
        feature_count: features.len() as u32,
    };
    let feature_sets = [&feature_set as *const DWriteTypographicFeatures];
    let feature_lengths = [text_len];
    let text_bytes = input
        .text
        .len()
        .saturating_mul(size_of::<u16>() + size_of::<DWriteShapingTextProperties>());
    let glyph_bytes = capacity.saturating_mul(
        size_of::<u16>()
            + size_of::<DWriteShapingGlyphProperties>()
            + size_of::<f32>()
            + size_of::<DWriteGlyphOffset>(),
    );
    let reservation = input
        .reservation
        .reserve_allocation(text_bytes.saturating_add(glyph_bytes))?;
    let mut output = empty_native_glyphs(input.text.len(), capacity, reservation);
    let mut count = 0u32;
    let base = input.analyzer.as_ptr().cast::<IDWriteTextAnalyzer>();
    // SAFETY: Text and output slices cover the declared ranges for this synchronous call.
    let result = unsafe {
        ((*(*input.analyzer.as_ptr()).vtable).base.get_glyphs)(
            base,
            input.text.as_ptr(),
            text_len,
            input.face.as_ptr(),
            0,
            i32::from(input.rtl),
            input.script,
            locale_z.as_ptr(),
            core::ptr::null_mut(),
            feature_sets.as_ptr(),
            feature_lengths.as_ptr(),
            1,
            capacity as u32,
            output.clusters.as_mut_ptr(),
            output.text_properties.as_mut_ptr(),
            output.indices.as_mut_ptr(),
            output.properties.as_mut_ptr(),
            &mut count,
        )
    };
    if result == 0x8007_007au32 as i32 {
        return Ok(None);
    }
    if result < 0 {
        return Err(TextError::BackendUnavailable);
    }
    let count = count as usize;
    output.indices.truncate(count);
    output.properties.truncate(count);
    output.advances.truncate(count);
    output.offsets.truncate(count);
    output.count = count;
    place_glyphs(
        input,
        text_len,
        &locale_z,
        &feature_sets,
        &feature_lengths,
        &mut output,
        count,
    )?;
    Ok(Some(output))
}

/// Applies placement data to the glyph indices returned by `GetGlyphs`.
fn place_glyphs(
    input: &GlyphShapeInput<'_>,
    text_len: u32,
    locale: &[u16],
    feature_sets: &[*const DWriteTypographicFeatures; 1],
    feature_lengths: &[u32; 1],
    output: &mut NativeGlyphs,
    count: usize,
) -> Result<(), TextError> {
    let base = input.analyzer.as_ptr().cast::<IDWriteTextAnalyzer>();
    // SAFETY: GetGlyphs initialized these arrays and their retained capacities cover `count`.
    let placed = unsafe {
        ((*(*input.analyzer.as_ptr()).vtable)
            .base
            .get_glyph_placements)(
            base,
            input.text.as_ptr(),
            output.clusters.as_ptr(),
            output.text_properties.as_mut_ptr(),
            text_len,
            output.indices.as_ptr(),
            output.properties.as_ptr(),
            count as u32,
            input.face.as_ptr(),
            input.em_size,
            0,
            i32::from(input.rtl),
            input.script,
            locale.as_ptr(),
            feature_sets.as_ptr(),
            feature_lengths.as_ptr(),
            1,
            output.advances.as_mut_ptr(),
            output.offsets.as_mut_ptr(),
        )
    };
    if placed < 0 {
        Err(TextError::BackendUnavailable)
    } else {
        Ok(())
    }
}

/// Allocates zeroed DirectWrite output buffers for one shaping attempt.
fn empty_native_glyphs(
    text_len: usize,
    glyph_capacity: usize,
    reservation: AllocationReservation,
) -> NativeGlyphs {
    NativeGlyphs {
        clusters: vec![0; text_len],
        text_properties: vec![DWriteShapingTextProperties::default(); text_len],
        indices: vec![0; glyph_capacity],
        properties: vec![DWriteShapingGlyphProperties::default(); glyph_capacity],
        advances: vec![0.0; glyph_capacity],
        offsets: vec![DWriteGlyphOffset::default(); glyph_capacity],
        count: 0,
        _reservation: reservation,
    }
}

/// Encodes an OpenType feature tag in the little-endian form used by DirectWrite.
const fn open_type_tag(bytes: [u8; 4]) -> u32 {
    u32::from_le_bytes(bytes)
}

/// Resolves a requested family and style directly from the current system collection.
pub(crate) fn find_requested_font(
    collection: &ComPtr<IDWriteFontCollection>,
    family: &[u16],
    style: kpui_text::TextSpanStyle,
) -> Result<Option<ComPtr<IDWriteFont>>, TextError> {
    let mut name = family.to_vec();
    name.push(0);
    let mut index = u32::MAX;
    let mut exists = 0;
    // SAFETY: The collection is live and the null-terminated name and outputs are valid.
    let result = unsafe {
        ((*(*collection.as_ptr()).vtable).find_family_name)(
            collection.as_ptr(),
            name.as_ptr(),
            &mut index,
            &mut exists,
        )
    };
    if result < 0 {
        return Err(TextError::BackendUnavailable);
    }
    if exists == 0 {
        return Ok(None);
    }
    let mut raw_family = core::ptr::null_mut();
    // SAFETY: The returned index belongs to this collection and the output pointer is writable.
    let result = unsafe {
        ((*(*collection.as_ptr()).vtable).get_font_family)(
            collection.as_ptr(),
            index,
            &mut raw_family,
        )
    };
    if result < 0 {
        return Err(TextError::BackendUnavailable);
    }
    // SAFETY: A successful call returns one owned family reference.
    let family =
        unsafe { ComPtr::from_owned_raw(raw_family) }.ok_or(TextError::BackendUnavailable)?;
    let font_style = if style.is_italic() { 2 } else { 0 };
    let mut raw_font = core::ptr::null_mut();
    // SAFETY: The family is live and DirectWrite writes one font interface to `raw_font`.
    let result = unsafe {
        ((*(*family.as_ptr()).vtable).get_first_matching_font)(
            family.as_ptr(),
            u32::from(style.weight().clamp(1, 999)),
            5,
            font_style,
            &mut raw_font,
        )
    };
    if result < 0 {
        return Err(TextError::BackendUnavailable);
    }
    // SAFETY: A successful call returns one owned font reference.
    unsafe { ComPtr::from_owned_raw(raw_font) }
        .map(Some)
        .ok_or(TextError::BackendUnavailable)
}

/// Checks every scalar through `IDWriteFont::HasCharacter` before retaining the requested face.
pub(crate) fn font_supports_text(
    font: &ComPtr<IDWriteFont>,
    text: &[u16],
) -> Result<bool, TextError> {
    let mut position = 0usize;
    while position < text.len() {
        let first = text[position];
        let (codepoint, width) = if (0xd800..=0xdbff).contains(&first)
            && text
                .get(position + 1)
                .is_some_and(|second| (0xdc00..=0xdfff).contains(second))
        {
            let second = text[position + 1];
            (
                0x10000 + ((u32::from(first) - 0xd800) << 10) + (u32::from(second) - 0xdc00),
                2,
            )
        } else {
            (u32::from(first), 1)
        };
        let mut exists = 0;
        // SAFETY: The font reference is live and `exists` is a writable BOOL out-parameter.
        let result = unsafe {
            ((*(*font.as_ptr()).vtable).has_character)(font.as_ptr(), codepoint, &mut exists)
        };
        if result < 0 {
            return Err(TextError::BackendUnavailable);
        }
        if exists == 0 {
            return Ok(false);
        }
        position += width;
    }
    Ok(true)
}
