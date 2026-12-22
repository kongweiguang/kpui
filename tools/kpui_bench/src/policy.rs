// @author kongweiguang

//! `--check-policy` workspace static audit gate (file length, no `mod.rs`, `@author` header,
//! English-only comments, approved `unsafe` boundary allowlist, transitive/renamed dependency
//! blacklist, family `[features]` ban, and MSRV inheritance).

mod rust_scan;

use rust_scan::{
    contains_unsafe_usage, find_cjk_comment_line, has_author_header, is_approved_unsafe_path,
};
use std::fs;
use std::path::{Path, PathBuf};

/// Hard line-count ceiling per `.rs` file.
pub(crate) const MAX_RS_FILE_LINES: usize = 500;

const FORBIDDEN_DEP_EXACT: &[&str] = &[
    "wgpu",
    "naga",
    "winit",
    "tokio",
    "futures",
    "serde",
    "serde_json",
    "serde_derive",
    "anyhow",
    "thiserror",
    "tracing",
    "log",
    "taffy",
    "stylo",
    "parking_lot",
    "once_cell",
    "smallvec",
    "arc_swap",
    "accesskit",
    "cosmic_text",
    "font_kit",
    "ash",
    "glutin",
    "softbuffer",
];

const FORBIDDEN_DEP_PREFIXES: &[&str] = &["icu_", "icu-"];

/// Summary returned when all workspace policy gates pass.
#[derive(Clone, Debug)]
pub(crate) struct PolicyReport {
    pub(crate) rs_files_checked: usize,
    pub(crate) max_rs_lines_seen: usize,
    pub(crate) manifests_checked: usize,
    pub(crate) family_manifests_checked: usize,
}

/// Scans the `kpui` workspace against all static engineering rules:
/// 1. Every `.rs` and `.toml` file carries `@author kongweiguang` within its first 3 lines;
/// 2. Every `.rs` file is `<= 500` lines and no legacy `mod.rs` exists;
/// 3. All Rust comments are English-only (no CJK characters; literals remain allowed);
/// 4. `unsafe` code or `allow(unsafe_code)` appears only inside approved boundary modules;
/// 5. `crates/families/*/Cargo.toml` declares no `[features]`;
/// 6. `Cargo.toml` (including `package = "..."` renames) and `Cargo.lock` resolve no banned crates;
/// 7. Every member package inherits `rust-version.workspace = true` and `[lints] workspace = true`.
pub(crate) fn check_workspace_policy(workspace_root: &Path) -> Result<PolicyReport, Vec<String>> {
    let mut violations = Vec::new();
    let mut rs_files = Vec::new();
    let mut toml_files = Vec::new();

    collect_workspace_files(
        workspace_root,
        &mut rs_files,
        &mut toml_files,
        &mut violations,
    );

    let mut max_rs_lines_seen = 0usize;
    for rs_path in &rs_files {
        audit_rs_file(
            workspace_root,
            rs_path,
            &mut max_rs_lines_seen,
            &mut violations,
        );
    }

    let mut manifests_checked = 0usize;
    let mut family_manifests_checked = 0usize;
    for toml_path in &toml_files {
        match fs::read_to_string(toml_path) {
            Ok(toml_text) => {
                if !has_author_header(&toml_text) {
                    violations.push(format!(
                        "missing `@author kongweiguang` in first 3 lines: {}",
                        toml_path.display()
                    ));
                }
                if toml_path.file_name().and_then(|n| n.to_str()) == Some("Cargo.toml") {
                    manifests_checked += 1;
                    let is_family = is_family_manifest(workspace_root, toml_path);
                    if is_family {
                        family_manifests_checked += 1;
                    }
                    audit_manifest_text(
                        &toml_path.display().to_string(),
                        &toml_text,
                        is_family,
                        &mut violations,
                    );
                }
            }
            Err(err) => {
                violations.push(format!("failed reading {}: {err}", toml_path.display()));
            }
        }
    }

    let lock_path = workspace_root.join("Cargo.lock");
    if lock_path.is_file() {
        match fs::read_to_string(&lock_path) {
            Ok(lock_text) => {
                audit_cargo_lock_text(
                    &lock_path.display().to_string(),
                    &lock_text,
                    &mut violations,
                );
            }
            Err(err) => {
                violations.push(format!("failed reading {}: {err}", lock_path.display()));
            }
        }
    }

    if violations.is_empty() {
        Ok(PolicyReport {
            rs_files_checked: rs_files.len(),
            max_rs_lines_seen,
            manifests_checked,
            family_manifests_checked,
        })
    } else {
        Err(violations)
    }
}

fn audit_rs_file(
    workspace_root: &Path,
    rs_path: &Path,
    max_rs_lines_seen: &mut usize,
    violations: &mut Vec<String>,
) {
    if rs_path.file_name().and_then(|n| n.to_str()) == Some("mod.rs") {
        violations.push(format!(
            "forbidden legacy mod.rs file: {}",
            rs_path.display()
        ));
    }
    let content = match fs::read_to_string(rs_path) {
        Ok(c) => c,
        Err(err) => {
            violations.push(format!("failed reading {}: {err}", rs_path.display()));
            return;
        }
    };
    if !has_author_header(&content) {
        violations.push(format!(
            "missing `@author kongweiguang` in first 3 lines: {}",
            rs_path.display()
        ));
    }
    let line_count = content.lines().count();
    *max_rs_lines_seen = (*max_rs_lines_seen).max(line_count);
    if line_count > MAX_RS_FILE_LINES {
        violations.push(format!(
            "file exceeds {MAX_RS_FILE_LINES} lines ({line_count} lines): {}",
            rs_path.display()
        ));
    }
    let rel_norm = normalize_rel_path(workspace_root, rs_path);
    if let Some(line) = find_cjk_comment_line(&content) {
        violations.push(format!(
            "non-English (CJK) comment at line {line}: {rel_norm}"
        ));
    }
    if contains_unsafe_usage(&content) && !is_approved_unsafe_path(&rel_norm) {
        violations.push(format!(
            "unauthorized `unsafe` or `allow(unsafe_code)` outside approved boundaries: {rel_norm}"
        ));
    }
}

fn normalize_rel_path(workspace_root: &Path, path: &Path) -> String {
    let rel = path.strip_prefix(workspace_root).unwrap_or(path);
    rel.components()
        .filter_map(|c| c.as_os_str().to_str())
        .collect::<Vec<_>>()
        .join("/")
}

fn collect_workspace_files(
    dir: &Path,
    rs_files: &mut Vec<PathBuf>,
    toml_files: &mut Vec<PathBuf>,
    violations: &mut Vec<String>,
) {
    let entries = match fs::read_dir(dir) {
        Ok(e) => e,
        Err(err) => {
            violations.push(format!("cannot read directory {}: {err}", dir.display()));
            return;
        }
    };
    for entry_res in entries {
        let Ok(entry) = entry_res else {
            continue;
        };
        let path = entry.path();
        let name = entry.file_name();
        let Some(name_str) = name.to_str() else {
            continue;
        };
        if path.is_dir() {
            if matches!(name_str, "target" | ".git" | "node_modules") {
                continue;
            }
            collect_workspace_files(&path, rs_files, toml_files, violations);
        } else if let Some(ext) = Path::new(name_str).extension().and_then(|e| e.to_str()) {
            if ext.eq_ignore_ascii_case("rs") {
                rs_files.push(path);
            } else if ext.eq_ignore_ascii_case("toml") {
                toml_files.push(path);
            }
        }
    }
}

fn is_family_manifest(workspace_root: &Path, manifest: &Path) -> bool {
    let rel = normalize_rel_path(workspace_root, manifest);
    rel.starts_with("crates/families/")
}

fn strip_toml_comment(line: &str) -> &str {
    let mut in_quotes = false;
    let bytes = line.as_bytes();
    let mut i = 0usize;
    while i < bytes.len() {
        if bytes[i] == b'"' && (i == 0 || bytes[i - 1] != b'\\') {
            in_quotes = !in_quotes;
        } else if bytes[i] == b'#' && !in_quotes {
            return line[..i].trim();
        }
        i += 1;
    }
    line.trim()
}

fn is_forbidden_crate_name(raw_name: &str) -> bool {
    let trimmed = raw_name.trim().trim_matches('"');
    let normalized = trimmed.replace('-', "_");
    FORBIDDEN_DEP_EXACT.contains(&trimmed)
        || FORBIDDEN_DEP_EXACT.contains(&normalized.as_str())
        || FORBIDDEN_DEP_PREFIXES
            .iter()
            .any(|p| trimmed.starts_with(p) || normalized.starts_with(p))
}

fn extract_inline_package_rename(rhs: &str) -> Option<&str> {
    let pkg_idx = rhs.find("package")?;
    let after_pkg = rhs[pkg_idx + "package".len()..].trim_start();
    let after_eq = after_pkg.strip_prefix('=')?.trim_start();
    let after_open = after_eq.strip_prefix('"')?;
    let close_idx = after_open.find('"')?;
    Some(&after_open[..close_idx])
}

fn audit_manifest_text(
    display_path: &str,
    toml_text: &str,
    is_family: bool,
    violations: &mut Vec<String>,
) {
    let mut section = String::new();
    let mut is_workspace_root = false;
    let mut has_package = false;
    let mut has_rust_version_ws = false;
    let mut has_lints_ws = false;

    for raw_line in toml_text.lines() {
        let line = strip_toml_comment(raw_line);
        if line.is_empty() {
            continue;
        }
        if line.starts_with('[') && line.ends_with(']') {
            section = line[1..line.len() - 1].trim().to_owned();
            if section == "workspace" || section.starts_with("workspace.") {
                is_workspace_root = true;
            }
            if section == "package" {
                has_package = true;
            }
            if is_family && (section == "features" || section.starts_with("features.")) {
                violations.push(format!(
                    "family crate must NOT define [features]: {display_path}"
                ));
            }
            continue;
        }

        if section == "package"
            && line.starts_with("rust-version")
            && line.contains("workspace")
            && line.contains("true")
        {
            has_rust_version_ws = true;
        }
        if section == "lints" && line.starts_with("workspace") && line.contains("true") {
            has_lints_ws = true;
        }

        if is_dependency_section(&section)
            && let Some((raw_key, rhs)) = line.split_once('=')
        {
            let dep_name = raw_key.trim().trim_matches('"');
            if is_forbidden_crate_name(dep_name) {
                violations.push(format!(
                    "forbidden dependency '{dep_name}' in [{section}] of {display_path}"
                ));
            }
            if let Some(real_pkg) = extract_inline_package_rename(rhs)
                && is_forbidden_crate_name(real_pkg)
            {
                violations.push(format!(
                    "forbidden renamed dependency package = '{real_pkg}' (alias '{dep_name}') in [{section}] of {display_path}"
                ));
            }
        }
    }

    if has_package && !is_workspace_root {
        if !has_rust_version_ws {
            violations.push(format!(
                "missing `rust-version.workspace = true` in {display_path}"
            ));
        }
        if !has_lints_ws {
            violations.push(format!(
                "missing `[lints] workspace = true` in {display_path}"
            ));
        }
    }
}

fn audit_cargo_lock_text(display_path: &str, lock_text: &str, violations: &mut Vec<String>) {
    let mut in_pkg = false;
    for raw_line in lock_text.lines() {
        let line = strip_toml_comment(raw_line);
        if line == "[[package]]" {
            in_pkg = true;
            continue;
        }
        if line.starts_with('[') {
            in_pkg = false;
            continue;
        }
        if in_pkg
            && let Some((k, v)) = line.split_once('=')
            && k.trim() == "name"
        {
            let pkg_name = v.trim().trim_matches('"');
            if is_forbidden_crate_name(pkg_name) {
                violations.push(format!(
                    "forbidden transitive package '{pkg_name}' resolved in {display_path}"
                ));
            }
        }
    }
}

fn is_dependency_section(section: &str) -> bool {
    section == "dependencies"
        || section == "dev-dependencies"
        || section == "build-dependencies"
        || section == "workspace.dependencies"
        || section.ends_with(".dependencies")
        || section.ends_with(".dev-dependencies")
        || section.ends_with(".build-dependencies")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn manifest_and_lockfile_auditors_catch_renamed_and_transitive_blacklisted_packages() {
        let bad_family = r#"
[package]
name = "kpui_bad_family"
edition.workspace = true

[features]
extra = []

[dependencies]
json_alias = { package = "serde_json", version = "1.0" }
icu_segmenter = "2.0"
"#;
        let mut errs = Vec::new();
        audit_manifest_text(
            "crates/families/bad/Cargo.toml",
            bad_family,
            true,
            &mut errs,
        );
        assert!(
            errs.iter()
                .any(|e| e.contains("must NOT define [features]"))
        );
        assert!(errs.iter().any(|e| e.contains("package = 'serde_json'")));
        assert!(errs.iter().any(|e| e.contains("icu_segmenter")));
        assert!(errs.iter().any(|e| e.contains("rust-version.workspace")));
        assert!(errs.iter().any(|e| e.contains("[lints] workspace")));

        let bad_lock = "version = 4\n\n[[package]]\nname = \"tokio\"\nversion = \"1.40.0\"\n";
        let mut lock_errs = Vec::new();
        audit_cargo_lock_text("Cargo.lock", bad_lock, &mut lock_errs);
        assert_eq!(lock_errs.len(), 1);
        assert!(lock_errs[0].contains("tokio"));
    }

    #[test]
    fn author_header_and_unsafe_boundary_scanners_distinguish_comments_from_real_unsafe() {
        assert!(has_author_header("// @author kongweiguang\nfn ok() {}"));
        assert!(!has_author_header("fn missing_author() {}"));

        // Comments or strings mentioning `unsafe` in safe modules must NOT trigger false positives.
        let safe_doc = "// unsafe is forbidden here\nconst S: &str = \"unsafe { }\";\nfn f() {}";
        assert!(!contains_unsafe_usage(safe_doc));

        let real_unsafe_block = "fn bad() { unsafe { core::hint::unreachable_unchecked() } }";
        assert!(contains_unsafe_usage(real_unsafe_block));
        let real_allow_attr = "#![allow(unsafe_code, reason = \"sneaky\")]";
        assert!(contains_unsafe_usage(real_allow_attr));

        assert!(is_approved_unsafe_path(
            "tools/kpui_bench/src/alloc_probe.rs"
        ));
        assert!(is_approved_unsafe_path("crates/kpui_hal_d3d11/src/lib.rs"));
        assert!(!is_approved_unsafe_path("crates/kpui_kernel/src/slot.rs"));
    }

    #[test]
    fn cjk_comment_scanner_rejects_comments_only_and_allows_literals_and_math_symbols() {
        let allowed = concat!(
            "// @author kongweiguang\n",
            "//! English module docs — A → B, x ≤ 10 × 2 ≠ 0…\n",
            "fn demo<'a>(s: &'a str) -> char {\n",
            "    let _ = \"你好世界\";\n",
            "    let _ = r#\"中文 Raw // 注释\"#;\n",
            "    let _ = '中';\n",
            "    let _ = '/';\n",
            "    let _ = '\\'';\n",
            "    let _ = s;\n",
            "    '中'\n",
            "}\n",
        );
        assert_eq!(find_cjk_comment_line(allowed), None);
        assert_eq!(find_cjk_comment_line("fn a() {}\n// 中文注释\n"), Some(2));
        assert_eq!(find_cjk_comment_line("/// 文档注释\nfn a() {}\n"), Some(1));
        assert_eq!(find_cjk_comment_line("//! 模块注释\n"), Some(1));
        assert_eq!(
            find_cjk_comment_line("/* outer\n /* inner */ 中文 */\nfn a() {}\n"),
            Some(2)
        );
    }
}
