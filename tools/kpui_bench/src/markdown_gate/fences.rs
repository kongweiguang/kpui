// @author kongweiguang
#![deny(unsafe_code)]

//! Markdown fence pairing, stale identifier, and non-test `.unwrap()` checks.

const STALE_DOC_STRINGS: [&str; 5] = [
    "PluginValidator",
    "kpui_editors",
    "kpui_terminal",
    "apps/workbench",
    "--example hello_counter",
];

/// Audits code fences and retired identifiers and reports whether an active Rust fence exists.
pub(crate) fn audit_markdown_content(
    label: &str,
    text: &str,
    violations: &mut Vec<String>,
) -> bool {
    audit_stale_strings(label, text, violations);
    let mut checked_rust = false;
    let mut active: Option<(u8, usize, usize, bool, String)> = None;
    for (index, raw_line) in text.lines().enumerate() {
        let line = raw_line.trim_start();
        if let Some((fence_char, fence_len, opened_at, is_rust, ref mut snippet)) = active {
            if let Some((close_char, close_len, suffix)) = parse_fence_marker(line)
                && fence_char == close_char
                && close_len >= fence_len
                && suffix.is_empty()
            {
                checked_rust |= is_rust;
                let is_test = snippet.contains("#[test]") || snippet.contains("#[cfg(test)]");
                if !is_test && snippet.contains(".unwrap()") {
                    violations.push(format!("forbidden `.unwrap()` in non-test code snippet starting at {label}:{opened_at}"));
                }
                active = None;
            } else {
                snippet.push_str(raw_line);
                snippet.push('\n');
            }
        } else if let Some((fence_char, fence_len, info)) = parse_fence_marker(line)
            && !info.contains('`')
        {
            active = Some((
                fence_char,
                fence_len,
                index + 1,
                is_checked_rust_fence(info),
                String::new(),
            ));
        }
    }
    if let Some((_, _, opened_at, _, _)) = active {
        violations.push(format!(
            "unclosed markdown code fence opened at {label}:{opened_at}"
        ));
    }
    checked_rust
}

/// Checks whether the text has a non-ignored Rust fence eligible for `rustdoc --test`.
pub(crate) fn contains_checked_rust_fence(text: &str) -> bool {
    text.lines()
        .filter_map(|line| parse_fence_marker(line.trim_start()))
        .any(|(_, _, info)| is_checked_rust_fence(info))
}

/// Detects KPUI imports only inside active Rust fences so ignored target sketches need no artifacts.
pub(crate) fn checked_rust_fence_uses_kpui(text: &str) -> bool {
    checked_rust_fence_uses(text, contains_kpui_import)
}

/// Detects `kpui_test` imports only inside active Rust fences.
pub(crate) fn checked_rust_fence_uses_kpui_test(text: &str) -> bool {
    checked_rust_fence_uses(text, |snippet| snippet.contains("kpui_test::"))
}

/// Searches active Rust fence bodies with one crate-specific import predicate.
fn checked_rust_fence_uses(text: &str, predicate: impl Fn(&str) -> bool) -> bool {
    let mut active: Option<(u8, usize, bool, String)> = None;
    for raw_line in text.lines() {
        let line = raw_line.trim_start();
        if let Some((fence_char, fence_len, is_rust, ref mut snippet)) = active {
            if let Some((close_char, close_len, suffix)) = parse_fence_marker(line)
                && close_char == fence_char
                && close_len >= fence_len
                && suffix.is_empty()
            {
                if is_rust && predicate(snippet) {
                    return true;
                }
                active = None;
            } else {
                snippet.push_str(raw_line);
                snippet.push('\n');
            }
        } else if let Some((fence_char, fence_len, info)) = parse_fence_marker(line)
            && !info.contains('`')
        {
            active = Some((
                fence_char,
                fence_len,
                is_checked_rust_fence(info),
                String::new(),
            ));
        }
    }
    false
}

/// Recognizes facade and test-support imports in one active code sample.
fn contains_kpui_import(snippet: &str) -> bool {
    snippet.contains("kpui::")
        || snippet.contains("use kpui ")
        || snippet.contains("use kpui::")
        || snippet.contains("extern crate kpui")
        || snippet.contains("kpui_test::")
}

/// Parses a backtick or tilde fence with at least three repeated marker characters.
fn parse_fence_marker(line: &str) -> Option<(u8, usize, &str)> {
    let first = *line.as_bytes().first()?;
    if first != b'`' && first != b'~' {
        return None;
    }
    let count = line.bytes().take_while(|byte| *byte == first).count();
    (count >= 3).then(|| (first, count, line[count..].trim()))
}

/// Identifies compile-eligible Rust fences while excluding explicitly ignored or text-only blocks.
fn is_checked_rust_fence(info: &str) -> bool {
    let mut tokens = info
        .split(|character: char| character == ',' || character.is_ascii_whitespace())
        .filter(|token| !token.is_empty());
    let rust = tokens
        .next()
        .is_some_and(|token| token == "rust" || token == "rs");
    rust && !tokens.any(|token| token == "ignore" || token == "text")
}

/// Reports retired symbols with stable source line numbers.
fn audit_stale_strings(label: &str, text: &str, violations: &mut Vec<String>) {
    for (index, line) in text.lines().enumerate() {
        for stale in STALE_DOC_STRINGS {
            if line.contains(stale) {
                violations.push(format!(
                    "stale identifier '{stale}' at {label}:{}",
                    index + 1
                ));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Confirms ignored Rust fences do not compile while active fences receive syntax and unwrap checks.
    #[test]
    fn fence_audit_pairs_markers_and_rejects_unclosed_active_examples() {
        let text = "```rust,ignore\nlet future = 1;\n```\n~~~rust\nlet value = call().unwrap();\n~~~\n```text\nunfinished\n";
        let mut errors = Vec::new();
        assert!(audit_markdown_content("guide.md", text, &mut errors));
        assert!(errors.iter().any(|error| error.contains(".unwrap()")));
        assert!(
            errors
                .iter()
                .any(|error| error.contains("unclosed markdown code fence"))
        );
        assert!(!contains_checked_rust_fence(
            "```rust,ignore\nlet future = 1;\n```"
        ));
    }

    /// Ensures ignored code does not demand a built facade rlib.
    #[test]
    fn ignored_kpui_fence_does_not_require_artifacts() {
        assert!(!checked_rust_fence_uses_kpui(
            "```rust,ignore\nuse kpui::prelude::*;\n```"
        ));
    }
}
