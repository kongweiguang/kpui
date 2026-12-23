// @author kongweiguang
#![deny(unsafe_code)]

//! Exact repository unsafe boundaries and source-aware safety-comment checks.

/// Repository boundary selected by the policy CLI.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum WorkspaceProfile {
    Kpui,
    Kode,
}

impl Default for WorkspaceProfile {
    /// Selects the kpui rules when the CLI profile is omitted.
    fn default() -> Self {
        Self::Kpui
    }
}

impl WorkspaceProfile {
    /// Parses only the two active repository profiles.
    pub(crate) fn parse(value: &str) -> Result<Self, String> {
        match value {
            "kpui" => Ok(Self::Kpui),
            "kode" => Ok(Self::Kode),
            other => Err(format!(
                "invalid --profile '{other}'; expected 'kpui' or 'kode'"
            )),
        }
    }

    /// Returns the stable command-line spelling used in JSON reports.
    pub(crate) const fn as_str(self) -> &'static str {
        match self {
            Self::Kpui => "kpui",
            Self::Kode => "kode",
        }
    }
}

/// Checks whether a normalized path belongs to one active profile's exact unsafe rules.
pub(crate) fn is_approved_unsafe_path(path: &str, profile: WorkspaceProfile) -> bool {
    if path
        .split('/')
        .any(|part| matches!(part, "tests" | "examples" | "build.rs"))
    {
        return false;
    }
    match profile {
        WorkspaceProfile::Kpui => {
            path == "crates/kpui_renderer_cpu/src/kernel_simd.rs"
                || path == "tools/kpui_bench/src/alloc_probe.rs"
                || is_src_subtree(path, "crates/kpui_platform_windows/src/")
                || is_src_subtree(path, "crates/kpui_hal_d3d11/src/")
                || is_src_subtree(path, "crates/kpui_text_windows/src/")
                || is_src_subtree(path, "crates/kpui_shader_build/src/")
        }
        WorkspaceProfile::Kode => {
            path == "crates/kode_buffer/src/buffer/mmap_win32.rs"
                || path == "crates/kode_terminal/src/conpty_win32.rs"
        }
    }
}

/// Requires at least one path component below a native FFI crate's `src/` directory.
fn is_src_subtree(path: &str, prefix: &str) -> bool {
    path.strip_prefix(prefix)
        .is_some_and(|relative| !relative.is_empty())
}

/// Detects real `unsafe` tokens and `allow(unsafe_code)` attributes outside comments and strings.
pub(crate) fn contains_unsafe_usage(source: &str) -> bool {
    let code = strip_rust_comments_and_strings(source);
    has_unsafe_allow_attribute(&code) || has_standalone_ident(&code, "unsafe")
}

/// Returns the first unsafe block line that lacks a preceding safety justification comment.
pub(crate) fn find_undocumented_unsafe_block_line(source: &str) -> Option<usize> {
    let code = strip_rust_comments_and_strings(source);
    let bytes = code.as_bytes();
    let mut index = 0;
    while index + 6 <= bytes.len() {
        if bytes.get(index..index + 6) == Some(b"unsafe")
            && (index == 0 || !is_ident_byte(bytes[index - 1]))
            && (index + 6 == bytes.len() || !is_ident_byte(bytes[index + 6]))
        {
            let mut next = index + 6;
            while bytes.get(next).is_some_and(u8::is_ascii_whitespace) {
                next += 1;
            }
            if bytes.get(next) == Some(&b'{') {
                let line = bytes[..index].iter().filter(|&&byte| byte == b'\n').count() + 1;
                if !has_safety_comment_before(source, &code, line) {
                    return Some(line);
                }
            }
            index += 6;
        } else {
            index += 1;
        }
    }
    None
}

/// Scans the enclosing statement for a safety comment while respecting statement boundaries.
fn has_safety_comment_before(source: &str, code: &str, unsafe_line: usize) -> bool {
    let source_lines = source.lines().collect::<Vec<_>>();
    let code_lines = code.lines().collect::<Vec<_>>();
    let mut line = unsafe_line.saturating_sub(1);
    while line > 0 {
        if source_lines
            .get(line - 1)
            .is_some_and(|candidate| candidate.trim_start().starts_with("// SAFETY:"))
        {
            return true;
        }
        let statement_line = code_lines.get(line - 1).copied().unwrap_or("").trim();
        if statement_line.is_empty()
            || has_standalone_ident(statement_line, "unsafe")
            || statement_line
                .bytes()
                .any(|byte| matches!(byte, b';' | b'{' | b'}'))
        {
            return false;
        }
        line -= 1;
    }
    false
}

/// Detects an `allow(...)` attribute only when its own argument list names `unsafe_code`.
fn has_unsafe_allow_attribute(code: &str) -> bool {
    let bytes = code.as_bytes();
    let mut search = 0;
    while let Some(relative) = code[search..].find("allow") {
        let start = search + relative;
        let end = start + "allow".len();
        if (start == 0 || !is_ident_byte(bytes[start - 1]))
            && (end == bytes.len() || !is_ident_byte(bytes[end]))
        {
            let mut open = end;
            while bytes.get(open).is_some_and(u8::is_ascii_whitespace) {
                open += 1;
            }
            if bytes.get(open) == Some(&b'(') {
                let close = code[open + 1..].find(')').map(|offset| open + 1 + offset);
                if close.is_some_and(|close| {
                    has_standalone_ident(&code[open + 1..close], "unsafe_code")
                }) {
                    return true;
                }
            }
        }
        search = end;
        if search >= code.len() {
            break;
        }
    }
    false
}

/// Detects a standalone ASCII identifier without slicing at a Unicode continuation byte.
fn has_standalone_ident(code: &str, target: &str) -> bool {
    let bytes = code.as_bytes();
    let needle = target.as_bytes();
    (0..=bytes.len().saturating_sub(needle.len())).any(|index| {
        bytes.get(index..index + needle.len()) == Some(needle)
            && (index == 0 || !is_ident_byte(bytes[index - 1]))
            && (index + needle.len() == bytes.len() || !is_ident_byte(bytes[index + needle.len()]))
    })
}

/// Returns whether one byte can continue an ASCII Rust identifier.
const fn is_ident_byte(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || byte == b'_'
}

/// Removes comments and quoted strings while preserving byte and line offsets for diagnostics.
fn strip_rust_comments_and_strings(source: &str) -> String {
    let bytes = source.as_bytes();
    let mut output = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] == b'/' && bytes.get(index + 1) == Some(&b'/') {
            while index < bytes.len() && bytes[index] != b'\n' {
                output.push(b' ');
                index += 1;
            }
            if index < bytes.len() {
                output.push(b'\n');
                index += 1;
            }
        } else if bytes[index] == b'/' && bytes.get(index + 1) == Some(&b'*') {
            let start = index;
            index = skip_block_comment(bytes, index);
            output.extend(
                bytes[start..index]
                    .iter()
                    .map(|byte| if *byte == b'\n' { b'\n' } else { b' ' }),
            );
        } else if let Some(end) = skip_raw_string(bytes, index) {
            output.extend(
                bytes[index..end]
                    .iter()
                    .map(|byte| if *byte == b'\n' { b'\n' } else { b' ' }),
            );
            index = end;
        } else if bytes[index] == b'"' {
            let end = skip_quoted_string(bytes, index);
            output.extend(
                bytes[index..end]
                    .iter()
                    .map(|byte| if *byte == b'\n' { b'\n' } else { b' ' }),
            );
            index = end;
        } else {
            let width = utf8_char_len(bytes[index]);
            output.extend_from_slice(&bytes[index..index + width]);
            index += width;
        }
    }
    String::from_utf8_lossy(&output).into_owned()
}

/// Skips nested block-comment bytes and returns the first byte after the outer terminator.
fn skip_block_comment(bytes: &[u8], start: usize) -> usize {
    let mut depth = 1usize;
    let mut index = start + 2;
    while index + 1 < bytes.len() && depth > 0 {
        if bytes[index] == b'/' && bytes[index + 1] == b'*' {
            depth += 1;
            index += 2;
        } else if bytes[index] == b'*' && bytes[index + 1] == b'/' {
            depth -= 1;
            index += 2;
        } else {
            index += 1;
        }
    }
    index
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

#[cfg(test)]
mod tests {
    use super::*;

    /// Confirms exact kpui rules and rejects the kode repository boundary.
    #[test]
    fn kpui_profile_rejects_kode_unsafe_paths() {
        assert!(is_approved_unsafe_path(
            "crates/kpui_platform_windows/src/window.rs",
            WorkspaceProfile::Kpui
        ));
        assert!(!is_approved_unsafe_path(
            "crates/kode_terminal/src/conpty_win32.rs",
            WorkspaceProfile::Kpui
        ));
        assert!(!is_approved_unsafe_path(
            "crates/kpui_platform_windows/src/tests/window.rs",
            WorkspaceProfile::Kpui
        ));
        assert!(!is_approved_unsafe_path(
            "crates/kpui_platform_windows/src/build.rs",
            WorkspaceProfile::Kpui
        ));
    }

    /// Confirms exact kode rules reject the kpui repository boundary.
    #[test]
    fn kode_profile_rejects_kpui_unsafe_paths() {
        assert!(is_approved_unsafe_path(
            "crates/kode_buffer/src/buffer/mmap_win32.rs",
            WorkspaceProfile::Kode
        ));
        assert!(!is_approved_unsafe_path(
            "crates/kpui_renderer_cpu/src/kernel_simd.rs",
            WorkspaceProfile::Kode
        ));
    }

    /// Confirms unknown profiles fail closed.
    #[test]
    fn unknown_profile_is_rejected() {
        assert!(WorkspaceProfile::parse("foo").is_err());
    }

    /// Confirms comments and literals do not trigger unsafe detection.
    #[test]
    fn unsafe_scanner_skips_unicode_literals_and_comments() {
        assert!(!contains_unsafe_usage(
            "// 中文 \nconst TEXT: &str = \"unsafe { }\";\nfn safe() {}"
        ));
        assert!(contains_unsafe_usage(
            "fn bad() { unsafe { core::hint::unreachable_unchecked() } }"
        ));
        assert!(contains_unsafe_usage("#![allow(unsafe_code)]"));
    }

    /// Requires a safety explanation above a direct or wrapped unsafe statement.
    #[test]
    fn unsafe_blocks_require_safety_comments() {
        assert_eq!(
            find_undocumented_unsafe_block_line("fn bad() { unsafe { action() } }"),
            Some(1)
        );
        assert_eq!(
            find_undocumented_unsafe_block_line(
                "// SAFETY: the caller upholds the pointer contract.\nunsafe { action() }"
            ),
            None
        );
        assert_eq!(
            find_undocumented_unsafe_block_line(
                "// SAFETY: the wrapped statement's pointer remains valid.\nlet value =\n    unsafe { action() };"
            ),
            None
        );
        assert_eq!(
            find_undocumented_unsafe_block_line("const S: &str = \\\"unsafe { }\\\";"),
            None
        );
    }
}
