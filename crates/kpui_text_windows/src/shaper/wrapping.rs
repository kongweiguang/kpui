// @author kongweiguang

//! DirectWrite width-driven soft wrapping over native break opportunities.

use crate::com::vtables::DWriteLineBreakpoint;
use crate::utf16::Utf16Text;
use kpui_text::{TextError, WrapMode};

#[derive(Clone, Copy, Debug)]
pub(super) struct HardLine {
    pub(super) start_byte: usize,
    pub(super) end_byte: usize,
}

/// Splits all mandatory separators and retains the terminal empty visual line.
pub(super) fn split_hard_lines(text: &str) -> Result<Vec<HardLine>, TextError> {
    let mut result = Vec::new();
    let mut line_start = 0usize;
    let mut chars = text.char_indices().peekable();
    while let Some((byte, scalar)) = chars.next() {
        let separator_end = if scalar == '\n' || scalar == '\u{2028}' || scalar == '\u{2029}' {
            Some(byte + scalar.len_utf8())
        } else if scalar == '\r' && chars.peek().is_some_and(|(_, next)| *next == '\n') {
            let (next_byte, next) = chars.next().ok_or(TextError::InvalidLayoutMetrics)?;
            Some(next_byte + next.len_utf8())
        } else {
            None
        };
        if let Some(after) = separator_end {
            result.push(HardLine {
                start_byte: line_start,
                end_byte: byte,
            });
            line_start = after;
        }
    }
    result.push(HardLine {
        start_byte: line_start,
        end_byte: text.len(),
    });
    Ok(result)
}

pub(super) struct WrapInput<'a> {
    pub(super) text: &'a str,
    pub(super) start: usize,
    pub(super) end: usize,
    pub(super) max_width: Option<f32>,
    pub(super) mode: WrapMode,
    pub(super) mapped: &'a Utf16Text,
    pub(super) breakpoints: &'a [DWriteLineBreakpoint],
}

/// Greedily selects visual line ranges by measuring actual DirectWrite advances.
pub(super) fn wrap_hard_line(
    input: WrapInput<'_>,
    mut measure: impl FnMut(usize, usize) -> Result<f32, TextError>,
) -> Result<Vec<(usize, usize)>, TextError> {
    let WrapInput {
        text,
        start,
        end,
        max_width,
        mode,
        mapped,
        breakpoints,
    } = input;
    let Some(limit) = max_width else {
        return Ok(vec![(start, end)]);
    };
    if mode == WrapMode::NoWrap || start == end {
        return Ok(vec![(start, end)]);
    }
    let limit = if limit.is_finite() && limit >= 0.0 {
        limit
    } else {
        return Err(TextError::InvalidMaxWidth);
    };
    if measure(start, end)? <= limit {
        return Ok(vec![(start, end)]);
    }
    let word_mode = matches!(mode, WrapMode::Word | WrapMode::WordWrap);
    let text_slice = &text[start..end];
    let mut candidates = Vec::with_capacity(text_slice.chars().count());
    for (offset, scalar) in text_slice.char_indices() {
        let candidate_end = start + offset + scalar.len_utf8();
        let unit_end = mapped
            .byte_to_unit(candidate_end)
            .ok_or(TextError::InvalidLayoutMetrics)? as usize;
        let word_break = breakpoints
            .get(unit_end.saturating_sub(1))
            .is_some_and(is_break_after);
        candidates.push((candidate_end, word_break));
    }
    let mut output = Vec::new();
    let mut line_start = start;
    while line_start < end {
        let mut last_fit = line_start;
        let mut last_word = line_start;
        let mut first_candidate = None;
        for (candidate_end, word_break) in candidates
            .iter()
            .copied()
            .filter(|(candidate, _)| *candidate > line_start)
        {
            first_candidate.get_or_insert(candidate_end);
            if measure(line_start, candidate_end)? > limit {
                break;
            }
            last_fit = candidate_end;
            if word_break {
                last_word = candidate_end;
            }
        }
        let split = if word_mode && last_word > line_start {
            last_word
        } else if last_fit > line_start {
            last_fit
        } else {
            first_candidate.ok_or(TextError::InvalidLayoutMetrics)?
        };
        output.push((line_start, split));
        line_start = split;
    }
    Ok(output)
}

/// Recognizes a DirectWrite break opportunity after the current UTF-16 unit.
fn is_break_after(breakpoint: &DWriteLineBreakpoint) -> bool {
    let condition = (breakpoint.bits >> 2) & 0b11;
    breakpoint.bits & 0b0001_0000 != 0 || condition == 1 || condition == 3
}
