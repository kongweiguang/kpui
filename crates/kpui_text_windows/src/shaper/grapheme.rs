// @author kongweiguang

//! Grapheme boundaries and per-cluster `BiDi` levels for checked paragraph layouts.

use crate::com::analysis_sink::AnalysisData;
use crate::utf16::Utf16Text;

/// Returns a scalar-boundary table that keeps combining, variation, modifier, and ZWJ sequences together.
pub(crate) fn grapheme_boundaries(text: &str) -> Vec<u32> {
    let mut boundaries = vec![0];
    let mut previous = None;
    let mut regional_count = 0usize;
    for (byte, scalar) in text.char_indices() {
        if let Some(prior) = previous
            && grapheme_break(prior, scalar, regional_count)
        {
            boundaries.push(byte as u32);
        }
        if is_regional_indicator(scalar) {
            regional_count = if previous.is_some_and(is_regional_indicator) {
                regional_count + 1
            } else {
                1
            };
        } else if !is_grapheme_extend(scalar) {
            regional_count = 0;
        }
        previous = Some(scalar);
    }
    if boundaries.last().copied() != Some(text.len() as u32) {
        boundaries.push(text.len() as u32);
    }
    boundaries
}

/// Applies the local no-break rules used for common extended grapheme sequences.
fn grapheme_break(previous: char, current: char, regional_count: usize) -> bool {
    if previous == '\r' && current == '\n' {
        return false;
    }
    if previous == '\u{200d}' || current == '\u{200d}' || is_grapheme_extend(current) {
        return false;
    }
    if is_regional_indicator(previous) && is_regional_indicator(current) {
        return regional_count.is_multiple_of(2);
    }
    true
}

/// Recognizes combining marks, variation selectors, emoji modifiers, and tag characters.
fn is_grapheme_extend(scalar: char) -> bool {
    matches!(scalar as u32,
        0x0300..=0x036f | 0x0483..=0x0489 | 0x0591..=0x05bd | 0x05bf | 0x05c1..=0x05c2 |
        0x0610..=0x061a | 0x064b..=0x065f | 0x0670 | 0x06d6..=0x06ed | 0x0900..=0x0903 |
        0x093a..=0x094f | 0x1ab0..=0x1aff | 0x1dc0..=0x1dff | 0x20d0..=0x20ff |
        0xfe00..=0xfe0f | 0xfe20..=0xfe2f | 0x1f3fb..=0x1f3ff | 0xe0100..=0xe01ef |
        0xe0020..=0xe007f)
}

/// Recognizes regional indicator symbols used in flag pairs.
fn is_regional_indicator(scalar: char) -> bool {
    matches!(scalar as u32, 0x1f1e6..=0x1f1ff)
}

/// Reads the resolved embedding level at each grapheme's first UTF-16 unit.
pub(crate) fn grapheme_bidi_levels(
    boundaries: &[u32],
    analysis: &AnalysisData,
    mapped: &Utf16Text,
) -> Vec<u8> {
    boundaries
        .windows(2)
        .map(|pair| {
            mapped
                .byte_to_unit(pair[0] as usize)
                .and_then(|unit| analysis.bidi_levels.get(unit as usize).copied())
                .unwrap_or(0)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::grapheme_boundaries;

    /// Confirms UTF-8 boundaries include the entire family emoji as one grapheme.
    #[test]
    fn grapheme_table_keeps_zwj_family_intact() {
        let text = "A👨‍👩‍👧‍👦B";
        let boundaries = grapheme_boundaries(text);
        assert_eq!(boundaries.len(), 4);
        assert_eq!(boundaries[2] as usize - boundaries[1] as usize, "👨‍👩‍👧‍👦".len());
    }
}
