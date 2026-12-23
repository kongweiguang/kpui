// @author kongweiguang

//! Allocation-light Unicode grapheme and word navigation for text sessions.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum WordClass {
    Whitespace,
    Word,
    Cjk,
    Punctuation,
}

/// Returns the UTF-8 byte offset at the start of the preceding extended grapheme cluster.
#[must_use]
pub fn prev_grapheme(text: &str, byte_offset: usize) -> usize {
    let boundaries = grapheme_boundaries(text);
    if byte_offset == 0 {
        return 0;
    }
    let offset = byte_offset.min(text.len());
    let index = boundaries.partition_point(|boundary| *boundary < offset);
    boundaries[index.saturating_sub(1)]
}

/// Returns the UTF-8 byte offset at the end of the next extended grapheme cluster.
#[must_use]
pub fn next_grapheme(text: &str, byte_offset: usize) -> usize {
    let boundaries = grapheme_boundaries(text);
    let offset = byte_offset.min(text.len());
    if offset >= text.len() {
        return text.len();
    }
    let index = boundaries.partition_point(|boundary| *boundary <= offset);
    boundaries.get(index).copied().unwrap_or(text.len())
}

/// Moves right across one word class and the following whitespace run.
#[must_use]
pub fn next_word(text: &str, byte_offset: usize) -> usize {
    let boundaries = grapheme_boundaries(text);
    if byte_offset >= text.len() {
        return text.len();
    }
    let start_index = boundaries
        .partition_point(|boundary| *boundary <= byte_offset)
        .saturating_sub(1)
        .min(boundaries.len().saturating_sub(1));
    let mut index = start_index;
    let class = class_at(text, boundaries[index]);
    while index + 1 < boundaries.len() && class_at(text, boundaries[index]) == class {
        index += 1;
    }
    while index + 1 < boundaries.len() && class_at(text, boundaries[index]) == WordClass::Whitespace
    {
        index += 1;
    }
    boundaries[index]
}

/// Moves left across one word class and any whitespace immediately before it.
#[must_use]
pub fn prev_word(text: &str, byte_offset: usize) -> usize {
    let boundaries = grapheme_boundaries(text);
    let offset = byte_offset.min(text.len());
    if offset == 0 || boundaries.len() <= 1 {
        return 0;
    }
    let end_index = boundaries.partition_point(|boundary| *boundary < offset);
    let mut index = end_index.saturating_sub(1).min(boundaries.len() - 1);
    if index == 0 {
        return 0;
    }
    let class = class_at(text, boundaries[index]);
    while index > 0 && class_at(text, boundaries[index - 1]) == class {
        index -= 1;
    }
    if class == WordClass::Whitespace && index > 0 {
        let previous_class = class_at(text, boundaries[index - 1]);
        while index > 0 && class_at(text, boundaries[index - 1]) == previous_class {
            index -= 1;
        }
    }
    boundaries[index]
}

/// Builds legal extended grapheme starts using the Unicode rules needed by UI navigation.
fn grapheme_boundaries(text: &str) -> Vec<usize> {
    let chars: Vec<(usize, char)> = text.char_indices().collect();
    let mut boundaries = Vec::with_capacity(chars.len().saturating_add(1));
    boundaries.push(0);
    for index in 1..chars.len() {
        if should_break(&chars, index) {
            boundaries.push(chars[index].0);
        }
    }
    if boundaries.last().copied() != Some(text.len()) {
        boundaries.push(text.len());
    }
    boundaries
}

/// Applies control, extending-mark, emoji-ZWJ, and regional-indicator cluster rules.
fn should_break(chars: &[(usize, char)], index: usize) -> bool {
    let previous = chars[index - 1].1;
    let current = chars[index].1;
    if previous == '\r' && current == '\n' {
        return false;
    }
    if previous.is_control() || current.is_control() {
        return true;
    }
    if is_extend(current) || current == '\u{200d}' || is_spacing_mark(current) {
        return false;
    }
    if is_prepend(previous) {
        return false;
    }
    if is_extended_pictographic(current) && follows_emoji_zwj(chars, index) {
        return false;
    }
    if is_regional_indicator(previous) && is_regional_indicator(current) {
        let run = chars[..index]
            .iter()
            .rev()
            .take_while(|(_, ch)| is_regional_indicator(*ch))
            .count();
        return run % 2 == 0;
    }
    true
}

/// Recognizes an extended pictographic after `Extended_Pictographic Extend* ZWJ`.
fn follows_emoji_zwj(chars: &[(usize, char)], index: usize) -> bool {
    if index < 2 || chars[index - 1].1 != '\u{200d}' {
        return false;
    }
    let mut scan = index - 1;
    while scan > 0 && is_extend(chars[scan - 1].1) {
        scan -= 1;
    }
    scan > 0 && is_extended_pictographic(chars[scan - 1].1)
}

/// Classifies one grapheme for deterministic word-run movement without locale tables.
fn class_at(text: &str, byte_offset: usize) -> WordClass {
    let Some(ch) = text.get(byte_offset..).and_then(|tail| tail.chars().next()) else {
        return WordClass::Whitespace;
    };
    if ch.is_whitespace() {
        WordClass::Whitespace
    } else if is_cjk(ch) {
        WordClass::Cjk
    } else if ch.is_alphanumeric() || ch == '_' {
        WordClass::Word
    } else {
        WordClass::Punctuation
    }
}

/// Recognizes combining marks, variation selectors, emoji modifiers, and tag characters.
fn is_extend(ch: char) -> bool {
    let code = ch as u32;
    matches!(code,
        0x0300..=0x036f | 0x0483..=0x0489 | 0x0591..=0x05bd | 0x05bf | 0x05c1..=0x05c2 |
        0x0610..=0x061a | 0x064b..=0x065f | 0x0670 | 0x06d6..=0x06ed | 0x0711 |
        0x0730..=0x074a | 0x07a6..=0x07b0 | 0x07eb..=0x07f3 | 0x0816..=0x082d |
        0x0859..=0x085b | 0x08d3..=0x0902 | 0x093a..=0x093c | 0x0941..=0x0948 |
        0x094d | 0x0951..=0x0957 | 0x0962..=0x0963 | 0x1ab0..=0x1aff | 0x1dc0..=0x1dff |
        0x20d0..=0x20ff | 0xfe00..=0xfe0f | 0xfe20..=0xfe2f | 0x1f3fb..=0x1f3ff |
        0xe0100..=0xe01ef | 0xe0020..=0xe007f)
}

/// Recognizes the common spacing-mark ranges needed to keep Indic syllables together.
fn is_spacing_mark(ch: char) -> bool {
    matches!(ch as u32,
        0x0903 | 0x093b | 0x093e..=0x0940 | 0x0949..=0x094c | 0x0982..=0x0983 |
        0x09be..=0x09c0 | 0x0a3e..=0x0a40 | 0x0abe..=0x0ac0 | 0x0b3e..=0x0b40 |
        0x0bbe..=0x0bc2 | 0x0c01..=0x0c03 | 0x0d3e..=0x0d40 | 0x102b..=0x1031)
}

/// Recognizes prepend characters that bind to the following cluster.
fn is_prepend(ch: char) -> bool {
    matches!(ch as u32, 0x0600..=0x0605 | 0x06dd | 0x070f | 0x0890..=0x0891 | 0x08e2 | 0x110bd)
}

/// Recognizes regional-indicator symbols used in flag pairs.
fn is_regional_indicator(ch: char) -> bool {
    matches!(ch as u32, 0x1f1e6..=0x1f1ff)
}

/// Recognizes emoji and pictographic symbol ranges for ZWJ joining.
fn is_extended_pictographic(ch: char) -> bool {
    matches!(ch as u32,
        0x00a9 | 0x00ae | 0x203c | 0x2049 | 0x2122 | 0x2139 | 0x2194..=0x21ff |
        0x2300..=0x23ff | 0x2460..=0x24ff | 0x25a0..=0x27bf | 0x2934..=0x2935 |
        0x2b00..=0x2bff | 0x3030 | 0x303d | 0x3297 | 0x3299 | 0x1f000..=0x1faff)
}

/// Recognizes CJK ideographs and kana as a single navigable word run.
fn is_cjk(ch: char) -> bool {
    matches!(ch as u32,
        0x2e80..=0x2fff | 0x3000..=0x30ff | 0x3100..=0x312f | 0x3130..=0x318f |
        0x31a0..=0x31bf | 0x31f0..=0x31ff | 0x3400..=0x4dbf | 0x4e00..=0x9fff |
        0xf900..=0xfaff | 0x20000..=0x323af)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Keeps a family ZWJ emoji and combining marks intact beside CJK text.
    #[test]
    fn emoji_zwj_combining_and_cjk_navigation_keeps_clusters() {
        let family = "👨‍👩‍👧‍👦";
        let text = format!("A{family}e\u{301}中文");
        let family_start = 1;
        let family_end = family_start + family.len();
        assert_eq!(next_grapheme(&text, family_start), family_end);
        assert_eq!(prev_grapheme(&text, family_end), family_start);
        assert_eq!(
            next_grapheme(&text, family_end),
            family_end + "e\u{301}".len()
        );
        assert_eq!(next_word("中文测试", 0), "中文测试".len());
        let profession = "👩🏽‍💻";
        assert_eq!(next_grapheme(profession, 0), profession.len());
    }

    /// Keeps a combining skin-tone modifier and emoji ZWJ profession in one cluster.
    #[test]
    fn skin_tone_and_profession_emoji_stay_together() {
        let text = "👩🏽‍💻A";
        assert_eq!(next_grapheme(text, 0), "👩🏽‍💻".len());
        assert_eq!(prev_grapheme(text, text.len()), "👩🏽‍💻".len());
    }

    /// Treats ASCII identifiers, punctuation, whitespace, and CJK runs as separate word classes.
    #[test]
    fn word_navigation_groups_cjk_and_skips_whitespace() {
        let text = "hello, 中文 world";
        let cjk_start = "hello, ".len();
        let world_start = "hello, 中文 ".len();
        assert_eq!(next_word(text, 0), 5);
        assert_eq!(next_word(text, 5), cjk_start);
        assert_eq!(next_word(text, cjk_start), world_start);
        assert_eq!(prev_word(text, text.len()), world_start);
        assert_eq!(prev_word(text, world_start), cjk_start);
    }

    /// Pairs regional indicators into flags while leaving the next flag separate.
    #[test]
    fn regional_indicators_form_pairs() {
        let text = "🇨🇳🇯🇵";
        let one_flag = "🇨🇳".len();
        assert_eq!(next_grapheme(text, 0), one_flag);
        assert_eq!(next_grapheme(text, one_flag), text.len());
    }
}
