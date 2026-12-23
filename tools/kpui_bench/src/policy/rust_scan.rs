// @author kongweiguang
#![deny(unsafe_code)]

//! Rust lexical scanners for attribution and English-only comment checks.

/// Checks whether the first three lines carry the required author attribution.
pub(crate) fn has_author_header(content: &str) -> bool {
    content
        .lines()
        .take(3)
        .any(|line| line.contains("@author kongweiguang"))
}

/// Returns the one-based first line containing a CJK code point inside a Rust comment token.
pub(crate) fn find_cjk_comment_line(source: &str) -> Option<usize> {
    let bytes = source.as_bytes();
    let mut index = 0;
    let mut line = 1;
    while index < bytes.len() {
        if bytes[index] == b'\n' {
            line += 1;
            index += 1;
        } else if bytes[index] == b'/' && bytes.get(index + 1) == Some(&b'/') {
            index += 2;
            let start = index;
            while index < bytes.len() && bytes[index] != b'\n' {
                index += 1;
            }
            if contains_cjk(&source[start..index]) {
                return Some(line);
            }
        } else if bytes[index] == b'/' && bytes.get(index + 1) == Some(&b'*') {
            let (next, found_line, next_line) = scan_block_comment(source, index, line);
            if found_line.is_some() {
                return found_line;
            }
            index = next;
            line = next_line;
        } else if let Some(end) = skip_raw_string(bytes, index) {
            line += count_newlines(&bytes[index..end]);
            index = end;
        } else if bytes[index] == b'"' {
            let end = skip_quoted_string(bytes, index);
            line += count_newlines(&bytes[index..end]);
            index = end;
        } else if let Some(end) = skip_char_literal(source, index) {
            line += count_newlines(&bytes[index..end]);
            index = end;
        } else {
            index += utf8_char_len(bytes[index]);
        }
    }
    None
}

/// Scans nested block comments and returns the earliest CJK line plus the updated source cursor.
fn scan_block_comment(
    source: &str,
    start: usize,
    mut line: usize,
) -> (usize, Option<usize>, usize) {
    let bytes = source.as_bytes();
    let mut depth = 1usize;
    let mut index = start + 2;
    let mut segment_start = index;
    while index < bytes.len() && depth > 0 {
        if bytes[index] == b'\n' {
            if contains_cjk(&source[segment_start..index]) {
                return (index, Some(line), line);
            }
            line += 1;
            index += 1;
            segment_start = index;
        } else if bytes[index] == b'/' && bytes.get(index + 1) == Some(&b'*') {
            depth += 1;
            index += 2;
        } else if bytes[index] == b'*' && bytes.get(index + 1) == Some(&b'/') {
            if depth == 1 && contains_cjk(&source[segment_start..index]) {
                return (index, Some(line), line);
            }
            depth -= 1;
            index += 2;
        } else {
            index += utf8_char_len(bytes[index]);
        }
    }
    if depth > 0 && contains_cjk(&source[segment_start..index]) {
        return (index, Some(line), line);
    }
    (index, None, line)
}

/// Checks a Unicode slice for CJK unified, compatibility, punctuation, and full-width ranges.
fn contains_cjk(text: &str) -> bool {
    text.chars().any(|character| {
        matches!(character,
        '\u{3000}'..='\u{303F}' | '\u{3400}'..='\u{4DBF}' | '\u{4E00}'..='\u{9FFF}'
        | '\u{F900}'..='\u{FAFF}' | '\u{FF00}'..='\u{FFEF}')
    })
}

/// Counts newline bytes in a valid UTF-8 byte range.
fn count_newlines(bytes: &[u8]) -> usize {
    bytes.iter().filter(|&&byte| byte == b'\n').count()
}

/// Returns the byte length of the UTF-8 scalar beginning at a known character boundary.
const fn utf8_char_len(first: u8) -> usize {
    if first < 0x80 {
        1
    } else if first < 0xE0 {
        2
    } else if first < 0xF0 {
        3
    } else {
        4
    }
}

/// Skips a valid character literal while leaving Rust lifetime apostrophes untouched.
fn skip_char_literal(source: &str, start: usize) -> Option<usize> {
    let bytes = source.as_bytes();
    if bytes.get(start) != Some(&b'\'') {
        return None;
    }
    let rest = source.get(start + 1..)?;
    let mut chars = rest.char_indices();
    let (_, first) = chars.next()?;
    if first == '\\' {
        let mut cursor = start + 2;
        while cursor < bytes.len() && bytes[cursor] != b'\n' {
            if bytes[cursor] == b'\'' {
                return Some(cursor + 1);
            }
            if cursor - start > 16 {
                return None;
            }
            cursor += 1;
        }
        return None;
    }
    if first == '\'' {
        return None;
    }
    let (offset, after) = chars.next()?;
    (after == '\'').then_some(start + 1 + offset + 1)
}

/// Skips a normal quoted string, honoring escaped quote and backslash bytes.
fn skip_quoted_string(bytes: &[u8], start: usize) -> usize {
    let mut index = start + 1;
    while index < bytes.len() {
        if bytes[index] == b'\\' {
            index = (index + 2).min(bytes.len());
        } else if bytes[index] == b'"' {
            return index + 1;
        } else {
            index += 1;
        }
    }
    bytes.len()
}

/// Skips raw, byte-raw, or C-raw string syntax with any number of matching hash marks.
fn skip_raw_string(bytes: &[u8], start: usize) -> Option<usize> {
    let raw_start = if bytes.get(start) == Some(&b'r') {
        start
    } else if matches!(bytes.get(start), Some(b'b' | b'c')) && bytes.get(start + 1) == Some(&b'r') {
        start + 1
    } else {
        return None;
    };
    if start > 0 && is_ident_byte(bytes[start - 1]) {
        return None;
    }
    let mut hashes = 0;
    let mut index = raw_start + 1;
    while bytes.get(index) == Some(&b'#') {
        hashes += 1;
        index += 1;
    }
    if bytes.get(index) != Some(&b'"') {
        return None;
    }
    index += 1;
    while index < bytes.len() {
        if bytes[index] == b'"'
            && (0..hashes).all(|offset| bytes.get(index + 1 + offset) == Some(&b'#'))
        {
            return Some(index + 1 + hashes);
        }
        index += 1;
    }
    Some(bytes.len())
}

/// Returns whether one byte can continue an ASCII Rust identifier.
const fn is_ident_byte(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || byte == b'_'
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Confirms CJK comment scanning allows literal text and rejects actual comment content.
    #[test]
    fn cjk_scanner_distinguishes_comment_tokens_from_literals() {
        assert_eq!(
            find_cjk_comment_line("const TEXT: &str = \"中文\";\n// English -> ok"),
            None
        );
        assert_eq!(
            find_cjk_comment_line("fn demo() {}\n/// 中文注释\n"),
            Some(2)
        );
        assert_eq!(
            find_cjk_comment_line("/* outer\n /* nested */ 中文 */\n"),
            Some(2)
        );
    }
}
