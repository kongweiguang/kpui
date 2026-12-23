// @author kongweiguang

//! Hard-break and deterministic width wrapping for the compatibility shaper.

use super::DeterministicMetricsModel;

/// Splits mandatory separators and preserves a trailing empty visual line.
pub(super) fn split_hard_lines(text: &str) -> Vec<(usize, usize)> {
    let mut out = Vec::new();
    let mut line_start = 0usize;
    let mut cursor = 0usize;
    while cursor < text.len() {
        let ch = text[cursor..].chars().next().unwrap_or('\0');
        let width = ch.len_utf8();
        let break_width = if ch == '\r' && text[cursor..].starts_with("\r\n") {
            2
        } else if matches!(ch, '\n' | '\u{2028}' | '\u{2029}') {
            width
        } else {
            0
        };
        if break_width != 0 {
            out.push((line_start, cursor));
            cursor += break_width;
            line_start = cursor;
        } else {
            cursor += width;
        }
    }
    out.push((line_start, text.len()));
    out
}

/// Estimates one scalar's advance for deterministic soft wrapping.
pub(super) fn char_advance(ch: char, font_px: f32, model: DeterministicMetricsModel) -> f32 {
    let factor = if ch.is_ascii() {
        model.ascii_width_factor
    } else {
        model.wide_width_factor
    };
    (font_px * factor).max(1.0)
}

/// Wraps one hard line at scalar boundaries using the configured width estimate.
pub(super) fn wrap_segment(
    seg: &str,
    base_offset: usize,
    font_px: f32,
    wrap_limit: Option<f32>,
    model: DeterministicMetricsModel,
) -> Vec<(usize, usize)> {
    let Some(limit) = wrap_limit else {
        return vec![(base_offset, base_offset + seg.len())];
    };
    if seg.is_empty() {
        return vec![(base_offset, base_offset)];
    }
    let mut slices = Vec::new();
    let mut cur_start = 0usize;
    let mut cur_w = 0.0f32;
    for (rel_idx, ch) in seg.char_indices() {
        let adv = char_advance(ch, font_px, model);
        if rel_idx > cur_start && cur_w + adv > limit {
            slices.push((base_offset + cur_start, base_offset + rel_idx));
            cur_start = rel_idx;
            cur_w = adv;
        } else {
            cur_w += adv;
        }
    }
    slices.push((base_offset + cur_start, base_offset + seg.len()));
    slices
}
