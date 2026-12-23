// @author kongweiguang
#![deny(unsafe_code)]

//! Workspace static policy gate split by Rust scanning, manifest rules, and lockfile reachability.

mod dependency_allowlist;
mod dependency_graph;
mod manifest;
mod rust_scan;
mod unsafe_scan;

use manifest::{
    ManifestAuditContext, audit_kpui_diagnostics_feature, audit_manifest_text, parse_manifest_text,
};
use rust_scan::{find_cjk_comment_line, has_author_header};
use std::fs;
use std::path::{Path, PathBuf};
pub(crate) use unsafe_scan::WorkspaceProfile;
use unsafe_scan::{
    contains_unsafe_usage, find_undocumented_unsafe_block_line, is_approved_unsafe_path,
};

/// Hard line-count ceiling per Rust source file.
pub(crate) const MAX_RS_FILE_LINES: usize = 500;

/// Summary returned only when every workspace policy rule passes.
#[derive(Clone, Debug)]
pub(crate) struct PolicyReport {
    pub(crate) rs_files_checked: usize,
    pub(crate) max_rs_lines_seen: usize,
    pub(crate) manifests_checked: usize,
    pub(crate) family_manifests_checked: usize,
    pub(crate) profile: WorkspaceProfile,
}

/// Audits one selected repository profile's manifests, Rust source, lockfile, and unsafe boundaries.
pub(crate) fn check_workspace_policy(
    workspace_root: &Path,
    profile: WorkspaceProfile,
) -> Result<PolicyReport, Vec<String>> {
    let mut violations = Vec::new();
    if !workspace_root.is_dir() {
        return Err(vec![format!(
            "workspace directory does not exist: {}",
            workspace_root.display()
        )]);
    }
    validate_profile_manifests(workspace_root, profile, &mut violations);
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
            profile,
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
                        ManifestAuditContext { family, profile },
                        &mut violations,
                    );
                    manifests.push((path.clone(), text.clone(), parse_manifest_text(&text)));
                }
            }
            Err(error) => violations.push(format!("failed reading {}: {error}", path.display())),
        }
    }
    if profile == WorkspaceProfile::Kpui {
        audit_kpui_diagnostics_feature(&manifests, &mut violations);
    }
    dependency_graph::audit_dependency_graph(workspace_root, &manifests, profile, &mut violations);

    if violations.is_empty() {
        Ok(PolicyReport {
            rs_files_checked: rust_files.len(),
            max_rs_lines_seen,
            manifests_checked,
            family_manifests_checked,
            profile,
        })
    } else {
        Err(violations)
    }
}

/// Reads source once and applies line-count, attribution, comment-language, and unsafe-boundary checks.
fn audit_rs_file(
    root: &Path,
    path: &Path,
    profile: WorkspaceProfile,
    max_lines: &mut usize,
    violations: &mut Vec<String>,
) {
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
    if contains_unsafe_usage(&content) {
        if !is_approved_unsafe_path(&relative, profile) {
            violations.push(format!(
                "unauthorized `unsafe` or `allow(unsafe_code)` outside the active {profile:?} boundaries: {relative}"
            ));
        }
        if let Some(line) = find_undocumented_unsafe_block_line(&content) {
            violations.push(format!(
                "unsafe block is missing a preceding safety justification comment at {relative}:{line}"
            ));
        }
    }
}

/// Validates that the selected repository's root, member manifests, and lockfile agree.
fn validate_profile_manifests(
    root: &Path,
    profile: WorkspaceProfile,
    violations: &mut Vec<String>,
) {
    let root_manifest_path = root.join("Cargo.toml");
    let lock_path = root.join("Cargo.lock");
    let root_manifest = match fs::read_to_string(&root_manifest_path) {
        Ok(text) => text,
        Err(error) => {
            violations.push(format!(
                "selected {profile:?} profile requires readable root manifest {}: {error}",
                root_manifest_path.display()
            ));
            return;
        }
    };
    let lock_text = match fs::read_to_string(&lock_path) {
        Ok(text) => text,
        Err(error) => {
            violations.push(format!(
                "selected {profile:?} profile requires readable lockfile {}: {error}",
                lock_path.display()
            ));
            return;
        }
    };
    let expected: Vec<(&str, &str)> = match profile {
        WorkspaceProfile::Kpui => vec![("crates/kpui", "kpui")],
        WorkspaceProfile::Kode => vec![
            ("crates/kode_buffer", "kode_buffer"),
            ("crates/kode_terminal", "kode_terminal"),
            ("apps/kode", "kode"),
        ],
    };
    if !root_manifest.contains("[workspace]") {
        violations.push(format!(
            "selected {profile:?} profile root is not a Cargo workspace: {}",
            root_manifest_path.display()
        ));
    }
    for (member, package) in expected {
        let member_ref = format!("\"{member}\"");
        if !root_manifest.contains(&member_ref) {
            violations.push(format!(
                "selected {profile:?} profile manifest mismatch: root workspace does not list '{member}'"
            ));
        }
        let member_manifest_path = root.join(member).join("Cargo.toml");
        match fs::read_to_string(&member_manifest_path) {
            Ok(text) if package_name(&text).as_deref() == Some(package) => {}
            Ok(_) => violations.push(format!(
                "selected {profile:?} profile manifest mismatch: {} must declare package '{package}'",
                member_manifest_path.display()
            )),
            Err(error) => violations.push(format!(
                "selected {profile:?} profile requires member manifest {}: {error}",
                member_manifest_path.display()
            )),
        }
        let locked_package = format!("name = \"{package}\"");
        if !lock_text.contains(&locked_package) {
            violations.push(format!(
                "selected {profile:?} profile manifest mismatch: Cargo.lock does not contain package '{package}'"
            ));
        }
    }
}

/// Reads a package name only from the manifest's top-level `[package]` section.
fn package_name(text: &str) -> Option<String> {
    let mut in_package = false;
    for line in text.lines() {
        let line = line.trim();
        if line.starts_with('[') {
            in_package = line == "[package]";
        } else if in_package
            && let Some((key, value)) = line.split_once('=')
            && key.trim() == "name"
        {
            return Some(value.trim().trim_matches('\"').to_owned());
        }
    }
    None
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
