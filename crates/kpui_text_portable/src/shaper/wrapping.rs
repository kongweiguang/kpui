// @author kongweiguang

//! Hard-break tokenization and UAX #14 guided grapheme-safe wrapping.

use kpui_text::{TextError, WrapMode};
use unicode_linebreak::{BreakOpportunity, linebreaks};
use unicode_segmentation::UnicodeSegmentation;

/// Splits all four mandatory text separators while retaining trailing empty lines.
pub(crate) fn hard_line_ranges(text: &str) -> Vec<(usize, usize)> {
    let mut ranges = Vec::new();
    let mut line_start = 0usize;
    let mut cursor = 0usize;
    while cursor < text.len() {
        let rest = &text[cursor..];
        let separator_len = if rest.starts_with("\r\n") {
            2
        } else if rest.starts_with('\n') {
            1
        } else if rest.starts_with('\u{2028}') || rest.starts_with('\u{2029}') {
            3
        } else {
            0
        };
        if separator_len == 0 {
            let ch = rest.chars().next().unwrap_or('\0');
            cursor += ch.len_utf8();
        } else {
            ranges.push((line_start, cursor));
            cursor += separator_len;
            line_start = cursor;
        }
    }
    ranges.push((line_start, text.len()));
    ranges
}

/// Wraps one hard line on UAX #14 opportunities or grapheme boundaries.
pub(crate) fn wrap_segment(
    text: &str,
    base_offset: usize,
    max_width: Option<f32>,
    mode: WrapMode,
    font_size: f32,
) -> Result<Vec<(usize, usize)>, TextError> {
    if mode == WrapMode::NoWrap || max_width.is_none() || text.is_empty() {
        return Ok(vec![(base_offset, base_offset.saturating_add(text.len()))]);
    }
    let width_limit = max_width
        .filter(|value| value.is_finite() && *value >= 0.0)
        .ok_or(TextError::InvalidMaxWidth)?;
    let graphemes: Vec<(usize, usize, f32)> = text
        .grapheme_indices(true)
        .map(|(start, cluster)| {
            let end = start + cluster.len();
            let width = estimated_cluster_width(cluster, font_size);
            (start, end, width)
        })
        .collect();
    let line_breaks: Vec<usize> = linebreaks(text)
        .filter_map(|(offset, opportunity)| {
            (opportunity == BreakOpportunity::Allowed || offset == text.len()).then_some(offset)
        })
        .collect();
    let mut output = Vec::new();
    let mut index = 0usize;
    while index < graphemes.len() {
        let first = index;
        let mut end_index = index;
        let mut width = 0.0f32;
        let mut last_word_break = None;
        while end_index < graphemes.len() {
            let (cluster_start, cluster_end, cluster_width) = graphemes[end_index];
            if end_index > first && width + cluster_width > width_limit {
                break;
            }
            width += cluster_width;
            end_index += 1;
            if matches!(mode, WrapMode::Word | WrapMode::WordWrap)
                && line_breaks.binary_search(&cluster_end).is_ok()
            {
                last_word_break = Some(end_index);
            }
            if width > width_limit {
                break;
            }
            let _ = cluster_start;
        }
        if end_index < graphemes.len()
            && matches!(mode, WrapMode::Word | WrapMode::WordWrap)
            && let Some(word_end) = last_word_break.filter(|word_end| *word_end > first)
        {
            end_index = word_end;
        }
        if end_index == first {
            end_index += 1;
        }
        let start = graphemes[first].0;
        let end = graphemes[end_index - 1].1;
        output.push((base_offset + start, base_offset + end));
        index = end_index;
    }
    Ok(output)
}

/// Estimates wrapping width only; final advances always come from HarfRust and Skrifa.
fn estimated_cluster_width(cluster: &str, font_size: f32) -> f32 {
    let ch = cluster.chars().find(|ch| !ch.is_control()).unwrap_or(' ');
    let factor = if ch.is_ascii() {
        0.55
    } else if matches!(ch as u32, 0x1f000..=0x1faff | 0x2e80..=0x9fff) {
        1.0
    } else {
        0.62
    };
    (font_size * factor).max(1.0)
}
