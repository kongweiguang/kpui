// @author kongweiguang
#![deny(unsafe_code)]

//! Documentation audit orchestration for bilingual routes, exact metadata headers, and baseline Rust fences.

mod fences;
mod routes;
mod rustdoc;
mod skill;

use std::fs;
use std::path::{Path, PathBuf};

/// Summary statistics returned only when every source, header, and applicable Rust fence passes.
#[derive(Clone, Debug)]
pub(crate) struct MarkdownReport {
    pub(crate) required_routes_verified: usize,
    pub(crate) built_html_routes_verified: usize,
    pub(crate) markdown_files_scanned: usize,
    pub(crate) rustdoc_files_compiled: usize,
    pub(crate) skill_files_verified: usize,
}

/// Verifies bilingual routes, Agent Skill bundle, stale identifiers, fence shape, and rustdoc compilation.
pub(crate) fn verify_markdown_docs(
    docs_dir: &Path,
    require_dist: bool,
) -> Result<MarkdownReport, Vec<String>> {
    if !docs_dir.is_dir() {
        return Err(vec![format!(
            "markdown docs directory does not exist: {}",
            docs_dir.display()
        )]);
    }
    let mut violations = Vec::new();
    let routes_verified = routes::verify_source_routes(docs_dir, &mut violations);
    let built_html_routes_verified =
        routes::verify_built_dist_routes(docs_dir, require_dist, &mut violations);
    let (skill_files_verified, mut rustdoc_files_compiled) =
        skill::verify_skill_bundle(docs_dir, &mut violations);
    let mut markdown_files = Vec::new();
    collect_markdown_files(docs_dir, &mut markdown_files, &mut violations);

    for path in &markdown_files {
        match fs::read_to_string(path) {
            Ok(text) => {
                let label = path.display().to_string();
                if fences::audit_markdown_content(&label, &text, &mut violations)
                    && let Err(error) = rustdoc::run_rustdoc_compile_test(path)
                {
                    violations.push(error);
                } else if fences::contains_checked_rust_fence(&text) {
                    rustdoc_files_compiled += 1;
                }
            }
            Err(error) => violations.push(format!("failed reading {}: {error}", path.display())),
        }
    }

    if violations.is_empty() {
        Ok(MarkdownReport {
            required_routes_verified: routes_verified,
            built_html_routes_verified,
            markdown_files_scanned: markdown_files.len(),
            rustdoc_files_compiled,
            skill_files_verified,
        })
    } else {
        Err(violations)
    }
}

/// Collects Markdown source pages without descending into generated or dependency directories.
fn collect_markdown_files(
    directory: &Path,
    files: &mut Vec<PathBuf>,
    violations: &mut Vec<String>,
) {
    let entries = match fs::read_dir(directory) {
        Ok(entries) => entries,
        Err(error) => {
            violations.push(format!(
                "cannot read docs dir {}: {error}",
                directory.display()
            ));
            return;
        }
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let name = entry.file_name();
        let Some(name) = name.to_str() else { continue };
        if path.is_dir() {
            if !matches!(name, "node_modules" | ".vitepress" | "dist" | ".git") {
                collect_markdown_files(&path, files, violations);
            }
        } else if Path::new(name)
            .extension()
            .is_some_and(|extension| extension.eq_ignore_ascii_case("md"))
        {
            files.push(path);
        }
    }
}

#[cfg(test)]
#[path = "markdown_gate/tests.rs"]
mod tests;
