// @author kongweiguang
#![deny(unsafe_code)]

//! Exact-key `/llms.txt` header parsing and five-field validation.

use std::fs;
use std::path::Path;

/// The five required keys are matched against the complete trimmed key before the colon.
pub(crate) const REQUIRED_HEADER_KEYS: [&str; 5] = [
    "version",
    "compatible_kpui_rev",
    "kpui_docs_version",
    "package_inventory",
    "active_milestone_baseline",
];

/// Loads and validates a public `/llms.txt` file, returning its UTF-8 byte length.
pub(crate) fn verify_llms_file(path: &Path, violations: &mut Vec<String>) -> usize {
    match fs::read_to_string(path) {
        Ok(text) => {
            audit_llms_header(path, &text, violations);
            audit_stale_strings(path, &text, violations);
            text.len()
        }
        Err(error) => {
            violations.push(format!(
                "missing or unreadable public/llms.txt {}: {error}",
                path.display()
            ));
            0
        }
    }
}

/// Parses only the initial header block and rejects missing, repeated, empty, or malformed values.
pub(crate) fn audit_llms_header(path: &Path, text: &str, violations: &mut Vec<String>) {
    let label = path.display().to_string();
    if text.trim().is_empty() {
        violations.push(format!("public/llms.txt is empty: {label}"));
        return;
    }
    let mut values = std::collections::BTreeMap::<&str, Vec<&str>>::new();
    for line in text.lines().take_while(|line| !line.trim().is_empty()) {
        let Some((raw_key, raw_value)) = line.split_once(':') else {
            continue;
        };
        let key = raw_key.trim();
        if REQUIRED_HEADER_KEYS.contains(&key) {
            values.entry(key).or_default().push(raw_value.trim());
        }
    }
    for key in REQUIRED_HEADER_KEYS {
        match values.get(key) {
            None => violations.push(format!(
                "public/llms.txt missing required header field '{key}' in {label}"
            )),
            Some(entries) if entries.len() > 1 => violations.push(format!(
                "public/llms.txt duplicate header field '{key}' in {label}"
            )),
            Some(entries) if entries[0].is_empty() => violations.push(format!(
                "public/llms.txt header field '{key}' is empty in {label}"
            )),
            Some(_) => {}
        }
    }
    if let Some(revisions) = values.get("compatible_kpui_rev")
        && let Some(revision) = revisions.first()
        && !is_full_hex_revision(revision)
    {
        violations.push(format!("public/llms.txt compatible_kpui_rev must contain exactly 40 hexadecimal characters in {label}"));
    }
}

/// Returns whether a revision is exactly forty ASCII hexadecimal characters.
fn is_full_hex_revision(value: &str) -> bool {
    value.len() == 40 && value.bytes().all(|byte| byte.is_ascii_hexdigit())
}

/// Rejects identifiers retired from the current project inventory.
fn audit_stale_strings(path: &Path, text: &str, violations: &mut Vec<String>) {
    const STALE: [&str; 5] = [
        "PluginValidator",
        "kpui_editors",
        "kpui_terminal",
        "apps/workbench",
        "--example hello_counter",
    ];
    for (line, content) in text.lines().enumerate() {
        for stale in STALE {
            if content.contains(stale) {
                violations.push(format!(
                    "stale identifier '{stale}' at {}:{}",
                    path.display(),
                    line + 1
                ));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Confirms a longer key name cannot satisfy the exact `version` field.
    #[test]
    fn header_keys_use_exact_names_and_validate_full_sha() {
        let header = "kpui_docs_version: 0.1.0\ncompatible_kpui_rev: abc1234\npackage_inventory: 27\nactive_milestone_baseline: Wave-0\n";
        let mut errors = Vec::new();
        audit_llms_header(Path::new("llms.txt"), header, &mut errors);
        assert!(
            errors
                .iter()
                .any(|error| error.contains("missing required header field 'version'"))
        );
        assert!(
            errors
                .iter()
                .any(|error| error.contains("exactly 40 hexadecimal"))
        );
    }
}
