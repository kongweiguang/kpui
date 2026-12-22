// @author kongweiguang
#![deny(unsafe_code)]

//! Workspace static policy gate split by Rust scanning, manifest rules, and lockfile reachability.

mod dependency_graph;
mod manifest;
mod rust_scan;

use manifest::{audit_kpui_diagnostics_feature, audit_manifest_text, parse_manifest_text};
use rust_scan::{
    contains_unsafe_usage, find_cjk_comment_line, has_author_header, is_approved_unsafe_path,
};
use std::fs;
use std::path::{Path, PathBuf};

/// Hard line-count ceiling per Rust source file.
pub(crate) const MAX_RS_FILE_LINES: usize = 500;

/// Summary returned only when every workspace policy rule passes.
#[derive(Clone, Debug)]
pub(crate) struct PolicyReport {
    pub(crate) rs_files_checked: usize,
    pub(crate) max_rs_lines_seen: usize,
    pub(crate) manifests_checked: usize,
    pub(crate) family_manifests_checked: usize,
}

/// Audits Rust source, Cargo manifests, lockfile dependencies, and the facade diagnostics feature.
pub(crate) fn check_workspace_policy(workspace_root: &Path) -> Result<PolicyReport, Vec<String>> {
    let mut violations = Vec::new();
    if !workspace_root.is_dir() {
        return Err(vec![format!(
            "workspace directory does not exist: {}",
            workspace_root.display()
        )]);
    }
    let mut rust_files = Vec::new();
    let mut toml_files = Vec::new();
    collect_workspace_files(
        workspace_root,
        &mut rust_files,
        &mut toml_files,
        &mut violations,
    );
    let mut max_rs_lines_seen = 0;
    for path in &rust_files {
        audit_rs_file(
            workspace_root,
            path,
            &mut max_rs_lines_seen,
            &mut violations,
        );
    }

    let mut manifests_checked = 0;
    let mut family_manifests_checked = 0;
    let mut manifests = Vec::new();
    for path in &toml_files {
        match fs::read_to_string(path) {
            Ok(text) => {
                if !has_author_header(&text) {
                    violations.push(format!(
                        "missing `@author kongweiguang` in first 3 lines: {}",
                        path.display()
                    ));
                }
                if path.file_name().and_then(|name| name.to_str()) == Some("Cargo.toml") {
                    manifests_checked += 1;
                    let family = is_family_manifest(workspace_root, path);
                    family_manifests_checked += usize::from(family);
                    audit_manifest_text(
                        &path.display().to_string(),
                        &text,
                        family,
                        &mut violations,
                    );
                    manifests.push((path.clone(), text.clone(), parse_manifest_text(&text)));
                }
            }
            Err(error) => violations.push(format!("failed reading {}: {error}", path.display())),
        }
    }
    audit_kpui_diagnostics_feature(&manifests, &mut violations);
    dependency_graph::audit_dependency_graph(workspace_root, &manifests, &mut violations);

    if violations.is_empty() {
        Ok(PolicyReport {
            rs_files_checked: rust_files.len(),
            max_rs_lines_seen,
            manifests_checked,
            family_manifests_checked,
        })
    } else {
        Err(violations)
    }
}

/// Reads source once and applies line-count, attribution, comment-language, and unsafe-boundary checks.
fn audit_rs_file(root: &Path, path: &Path, max_lines: &mut usize, violations: &mut Vec<String>) {
    if path.file_name().and_then(|name| name.to_str()) == Some("mod.rs") {
        violations.push(format!("forbidden legacy mod.rs file: {}", path.display()));
    }
    let content = match fs::read_to_string(path) {
        Ok(content) => content,
        Err(error) => {
            violations.push(format!("failed reading {}: {error}", path.display()));
            return;
        }
    };
    if !has_author_header(&content) {
        violations.push(format!(
            "missing `@author kongweiguang` in first 3 lines: {}",
            path.display()
        ));
    }
    let line_count = content.lines().count();
    *max_lines = (*max_lines).max(line_count);
    if line_count > MAX_RS_FILE_LINES {
        violations.push(format!(
            "file exceeds {MAX_RS_FILE_LINES} lines ({line_count} lines): {}",
            path.display()
        ));
    }
    let relative = normalize_rel_path(root, path);
    if let Some(line) = find_cjk_comment_line(&content) {
        violations.push(format!(
            "non-English (CJK) comment at line {line}: {relative}"
        ));
    }
    if contains_unsafe_usage(&content) && !is_approved_unsafe_path(&relative) {
        violations.push(format!(
            "unauthorized `unsafe` or `allow(unsafe_code)` outside approved boundaries: {relative}"
        ));
    }
}

/// Collects tracked source-like files while skipping build and VCS trees.
fn collect_workspace_files(
    root: &Path,
    rust: &mut Vec<PathBuf>,
    toml: &mut Vec<PathBuf>,
    violations: &mut Vec<String>,
) {
    let entries = match fs::read_dir(root) {
        Ok(entries) => entries,
        Err(error) => {
            violations.push(format!("cannot read directory {}: {error}", root.display()));
            return;
        }
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let name = entry.file_name();
        let Some(name) = name.to_str() else { continue };
        if path.is_dir() {
            if !matches!(name, "target" | ".git" | "node_modules") {
                collect_workspace_files(&path, rust, toml, violations);
            }
        } else {
            match Path::new(name)
                .extension()
                .and_then(|extension| extension.to_str())
            {
                Some(extension) if extension.eq_ignore_ascii_case("rs") => rust.push(path),
                Some(extension) if extension.eq_ignore_ascii_case("toml") => toml.push(path),
                _ => {}
            }
        }
    }
}

/// Converts a path to slash-separated workspace-relative form for exact allowlist matching.
fn normalize_rel_path(root: &Path, path: &Path) -> String {
    path.strip_prefix(root)
        .unwrap_or(path)
        .components()
        .filter_map(|component| component.as_os_str().to_str())
        .collect::<Vec<_>>()
        .join("/")
}

/// Identifies family manifests by their exact workspace-relative directory prefix.
fn is_family_manifest(root: &Path, path: &Path) -> bool {
    normalize_rel_path(root, path).starts_with("crates/families/")
}

#[cfg(test)]
#[path = "policy/tests.rs"]
mod tests;
