// @author kongweiguang

//! Rust source comment/string lexer for policy checks: approved `unsafe` boundaries and English-only comments.

/// Checks whether the first 3 lines carry the `@author kongweiguang` attribution header.
pub(crate) fn has_author_header(content: &str) -> bool {
    content
        .lines()
        .take(3)
        .any(|line| line.contains("@author kongweiguang"))
}

/// Returns whether a normalized workspace-relative path belongs to the approved `unsafe` boundaries.
pub(crate) fn is_approved_unsafe_path(normalized_rel_path: &str) -> bool {
    normalized_rel_path == "tools/kpui_bench/src/alloc_probe.rs"
        || normalized_rel_path == "crates/kpui_renderer_cpu/src/kernel_simd.rs"
        || normalized_rel_path.starts_with("crates/kpui_platform_windows/")
        || normalized_rel_path.starts_with("crates/kpui_hal_d3d11/")
        || normalized_rel_path.starts_with("crates/kpui_text_windows/")
        || normalized_rel_path.starts_with("crates/kpui_shader_build/")
}

/// Detects `unsafe` keywords or `allow(unsafe_code)` outside comments and string literals.
pub(crate) fn contains_unsafe_usage(rs_source: &str) -> bool {
    let stripped = strip_rust_comments_and_strings(rs_source);
    if stripped.contains("unsafe_code") && stripped.contains("allow") {
        return true;
    }
    has_standalone_ident(&stripped, "unsafe")
}

/// Returns the 1-based line number of the first CJK character inside any Rust comment.
///
/// String, byte-string, raw-string, and char literals are skipped so CJK IME/text tests remain valid.
/// Standard English typography and math symbols (`≤`, `≥`, `×`, `—`, `–`, `→`, `·`, `∪`, `≠`, `…`) are allowed.
pub(crate) fn find_cjk_comment_line(rs_source: &str) -> Option<usize> {
    let bytes = rs_source.as_bytes();
    let mut i = 0usize;
    let mut line = 1usize;

    while i < bytes.len() {
        if bytes[i] == b'\n' {
            line += 1;
            i += 1;
            continue;
        }
        // Line comment (`//`, `///`, `//!`).
        if bytes[i] == b'/' && bytes.get(i + 1) == Some(&b'/') {
            i += 2;
            let start = i;
            while i < bytes.len() && bytes[i] != b'\n' {
                i += 1;
            }
            if contains_cjk(&rs_source[start..i]) {
                return Some(line);
            }
            continue;
        }
        // Nested block comment (`/* ... */`, `/** ... */`, `/*! ... */`).
        if bytes[i] == b'/' && bytes.get(i + 1) == Some(&b'*') {
            let mut depth = 1usize;
            i += 2;
            let mut seg_start = i;
            while i < bytes.len() && depth > 0 {
                if bytes[i] == b'\n' {
                    if contains_cjk(&rs_source[seg_start..i]) {
                        return Some(line);
                    }
                    line += 1;
                    i += 1;
                    seg_start = i;
                } else if bytes[i] == b'/' && bytes.get(i + 1) == Some(&b'*') {
                    depth += 1;
                    i += 2;
                } else if bytes[i] == b'*' && bytes.get(i + 1) == Some(&b'/') {
                    if depth == 1 && contains_cjk(&rs_source[seg_start..i]) {
                        return Some(line);
                    }
                    depth -= 1;
                    i += 2;
                } else {
                    i += 1;
                }
            }
            if depth > 0 && contains_cjk(&rs_source[seg_start..i]) {
                return Some(line);
            }
            continue;
        }
        // Raw string literal (`r#"..."#`, `br#"..."#`, `cr#"..."#`).
        if let Some(next_i) = skip_raw_string(bytes, i) {
            line += count_newlines(&bytes[i..next_i]);
            i = next_i;
            continue;
        }
        // Normal or byte string literal (`"..."`, `b"..."`).
        if bytes[i] == b'"' {
            let next_i = skip_quoted_string(bytes, i);
            line += count_newlines(&bytes[i..next_i]);
            i = next_i;
            continue;
        }
        // Char/byte literal vs lifetime tick (`'a`, `'static`).
        if let Some(next_i) = skip_char_literal(rs_source, i) {
            i = next_i;
            continue;
        }
        i += utf8_char_len(bytes[i]);
    }
    None
}

#[inline]
fn is_cjk_char(ch: char) -> bool {
    matches!(
        ch,
        '\u{3000}'..='\u{303F}'
            | '\u{3400}'..='\u{4DBF}'
            | '\u{4E00}'..='\u{9FFF}'
            | '\u{F900}'..='\u{FAFF}'
            | '\u{FF00}'..='\u{FFEF}'
    )
}

#[inline]
fn contains_cjk(slice: &str) -> bool {
    slice.chars().any(is_cjk_char)
}

#[inline]
fn count_newlines(bytes: &[u8]) -> usize {
    bytes.iter().filter(|&&b| b == b'\n').count()
}

#[inline]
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

/// Skips a valid char literal starting at `start` without consuming Rust lifetimes like `'a`.
fn skip_char_literal(src: &str, start: usize) -> Option<usize> {
    let bytes = src.as_bytes();
    if bytes.get(start) != Some(&b'\'') {
        return None;
    }
    let rest = src.get(start + 1..)?;
    let mut chars = rest.char_indices();
    let (_, first) = chars.next()?;
    if first == '\\' {
        // Escaped char literal such as `'\''`, `'\\'`, `'\n'`, `'\x7f'`, `'\u{4e2d}'`.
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
    let (end_off, after) = chars.next()?;
    if after == '\'' {
        return Some(start + 1 + end_off + 1);
    }
    None
}

fn skip_quoted_string(bytes: &[u8], start: usize) -> usize {
    let mut i = start + 1;
    while i < bytes.len() {
        if bytes[i] == b'\\' {
            i = (i + 2).min(bytes.len());
        } else if bytes[i] == b'"' {
            return i + 1;
        } else {
            i += 1;
        }
    }
    bytes.len()
}

fn has_standalone_ident(code: &str, target: &str) -> bool {
    let bytes = code.as_bytes();
    let tlen = target.len();
    let mut i = 0usize;
    while i + tlen <= bytes.len() {
        if &code[i..i + tlen] == target {
            let prev_ident = i > 0 && is_ident_byte(bytes[i - 1]);
            let next_ident = i + tlen < bytes.len() && is_ident_byte(bytes[i + tlen]);
            if !prev_ident && !next_ident {
                return true;
            }
        }
        i += 1;
    }
    false
}

#[inline]
const fn is_ident_byte(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_'
}

fn strip_rust_comments_and_strings(src: &str) -> String {
    let bytes = src.as_bytes();
    let mut out = String::with_capacity(bytes.len());
    let mut i = 0usize;
    while i < bytes.len() {
        if bytes[i] == b'/' && bytes.get(i + 1) == Some(&b'/') {
            i += 2;
            while i < bytes.len() && bytes[i] != b'\n' {
                i += 1;
            }
            continue;
        }
        if bytes[i] == b'/' && bytes.get(i + 1) == Some(&b'*') {
            let mut depth = 1usize;
            i += 2;
            while i + 1 < bytes.len() && depth > 0 {
                if bytes[i] == b'/' && bytes[i + 1] == b'*' {
                    depth += 1;
                    i += 2;
                } else if bytes[i] == b'*' && bytes[i + 1] == b'/' {
                    depth -= 1;
                    i += 2;
                } else {
                    i += 1;
                }
            }
            out.push(' ');
            continue;
        }
        if let Some(next_i) = skip_raw_string(bytes, i) {
            out.push_str("\"\"");
            i = next_i;
            continue;
        }
        if bytes[i] == b'"' {
            i = skip_quoted_string(bytes, i);
            out.push_str("\"\"");
            continue;
        }
        out.push(bytes[i] as char);
        i += 1;
    }
    out
}

fn skip_raw_string(bytes: &[u8], start: usize) -> Option<usize> {
    let r_pos = if bytes.get(start) == Some(&b'r') {
        start
    } else if matches!(bytes.get(start), Some(b'b' | b'c')) && bytes.get(start + 1) == Some(&b'r') {
        start + 1
    } else {
        return None;
    };
    if start > 0 && is_ident_byte(bytes[start - 1]) {
        return None;
    }
    let mut hashes = 0usize;
    let mut p = r_pos + 1;
    while bytes.get(p) == Some(&b'#') {
        hashes += 1;
        p += 1;
    }
    if bytes.get(p) != Some(&b'"') {
        return None;
    }
    p += 1;
    while p < bytes.len() {
        if bytes[p] == b'"' {
            let mut close_hashes = 0usize;
            while close_hashes < hashes && bytes.get(p + 1 + close_hashes) == Some(&b'#') {
                close_hashes += 1;
            }
            if close_hashes == hashes {
                return Some(p + 1 + hashes);
            }
        }
        p += 1;
    }
    Some(bytes.len())
}
