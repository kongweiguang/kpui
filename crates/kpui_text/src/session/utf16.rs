// @author kongweiguang

//! Strict UTF-16 boundary conversion and explicit clamping for untrusted IME offsets.

use crate::{TextError, TextRange};

/// Converts an ordered UTF-16 code-unit range to UTF-8 bytes without splitting a scalar.
pub fn utf16_range_to_utf8(
    text: &str,
    start_utf16: usize,
    end_utf16: usize,
) -> Result<TextRange, TextError> {
    let total_utf16 = text.encode_utf16().count();
    if start_utf16 > end_utf16 || end_utf16 > total_utf16 {
        return Err(TextError::InvalidUtf16Range {
            start_utf16,
            end_utf16,
            total_utf16,
        });
    }
    let start = strict_offset_to_utf8(text, start_utf16)?;
    let end = strict_offset_to_utf8(text, end_utf16)?;
    Ok(TextRange::new(start, end))
}

/// Clamps an untrusted UTF-16 offset down to the preceding valid UTF-8 scalar boundary.
#[must_use]
pub fn clamp_utf16_offset(text: &str, utf16_offset: usize) -> (usize, bool) {
    let total_utf16 = text.encode_utf16().count();
    let bounded = utf16_offset.min(total_utf16);
    let was_clamped = bounded != utf16_offset;
    match strict_offset_to_utf8(text, bounded) {
        Ok(byte_offset) => (byte_offset, was_clamped),
        Err(TextError::SurrogateMidpointUtf16(_)) => {
            (preceding_scalar_boundary(text, bounded), true)
        }
        Err(_) => (text.len(), true),
    }
}

/// Resolves an exact UTF-16 scalar boundary and distinguishes a split surrogate pair.
fn strict_offset_to_utf8(text: &str, target: usize) -> Result<usize, TextError> {
    if target == 0 {
        return Ok(0);
    }
    let mut utf16_offset = 0;
    for (byte_offset, ch) in text.char_indices() {
        if utf16_offset == target {
            return Ok(byte_offset);
        }
        let width = ch.len_utf16();
        let next = utf16_offset + width;
        if target < next {
            return Err(TextError::SurrogateMidpointUtf16(target));
        }
        utf16_offset = next;
    }
    if utf16_offset == target {
        Ok(text.len())
    } else {
        Err(TextError::InvalidUtf16Range {
            start_utf16: target,
            end_utf16: target,
            total_utf16: utf16_offset,
        })
    }
}

/// Finds the byte boundary before the scalar containing a malformed UTF-16 midpoint.
fn preceding_scalar_boundary(text: &str, target_utf16: usize) -> usize {
    let mut consumed = 0;
    for (byte_offset, ch) in text.char_indices() {
        let next = consumed + ch.len_utf16();
        if target_utf16 < next {
            return byte_offset;
        }
        consumed = next;
    }
    text.len()
}
