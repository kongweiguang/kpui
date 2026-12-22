// @author kongweiguang

//! `--verify-markdown <dir>` gate for bilingual docs (`kpui-docs/docs`): 32 routes + built `.html`, `/llms.txt` header keys, and `rustdoc --test` compile checks.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::SystemTime;

/// 16 required bilingual guide and reference routes mandated by `docs/11-KPUI-DOCS-SITE-SPEC.md`.
pub(crate) const REQUIRED_DOC_ROUTES: [&str; 16] = [
    "guide/what-is-kpui.md",
    "guide/quickstart.md",
    "guide/mental-model.md",
    "guide/ai-skill.md",
    "core/slot-and-state.md",
    "core/layout-and-virtualization.md",
    "core/text-and-ime.md",
    "core/scene-and-rendering.md",
    "extensions/overview.md",
    "extensions/headless-base-and-kit.md",
    "extensions/custom-canvas-and-shaders.md",
    "extensions/plugin-sandbox.md",
    "reference/testing-and-linter.md",
    "reference/binary-size-and-perf.md",
    "reference/crates-and-features.md",
    "reference/changelog.md",
];

/// 4 version-anchoring metadata keys required in the `/llms.txt` header per `docs/11` §3.
pub(crate) const REQUIRED_LLMS_HEADER_KEYS: [&str; 4] = [
    "compatible_kpui_rev:",
    "kpui_docs_version:",
    "package_inventory:",
    "active_milestone_baseline:",
];

const STALE_DOC_STRINGS: &[&str] = &[
    "PluginValidator",
    "kpui_editors",
    "kpui_terminal",
    "apps/workbench",
    "--example hello_counter",
];

/// Summary statistics report for a passing docs site audit.
#[derive(Clone, Debug)]
pub(crate) struct MarkdownReport {
    pub(crate) required_routes_verified: usize,
    pub(crate) built_html_routes_verified: usize,
    pub(crate) markdown_files_scanned: usize,
    pub(crate) rustdoc_files_compiled: usize,
    pub(crate) llms_txt_bytes: usize,
}

/// Full audit of `kpui-docs/docs`:
/// 1. All 16 core routes exist 1:1 under `zh-CN` root and `en/` (32 pages);
/// 2. If `docs/.vitepress/dist` exists, verifies all 32 built `.html` pages, both index pages, and `dist/llms.txt`;
/// 3. `public/llms.txt` is non-empty and contains all 4 required header keys;
/// 4. No stale identifiers, strictly paired code fences, and no `.unwrap()` in non-test snippets;
/// 5. If `target/debug/deps` contains `libkpui-*.rlib`, runs `rustdoc --test` on docs with non-`ignore` `rust` fences.
pub(crate) fn verify_markdown_docs(docs_dir: &Path) -> Result<MarkdownReport, Vec<String>> {
    let mut violations = Vec::new();
    if !docs_dir.is_dir() {
        return Err(vec![format!(
            "markdown docs directory does not exist: {}",
            docs_dir.display()
        )]);
    }

    let verified_routes = verify_source_routes(docs_dir, &mut violations);
    let built_html_routes_verified = verify_built_dist_routes(docs_dir, &mut violations);
    let llms_txt_bytes =
        verify_llms_txt(&docs_dir.join("public").join("llms.txt"), &mut violations);

    let mut md_files = Vec::new();
    collect_markdown_files(docs_dir, &mut md_files, &mut violations);
    let mut compilable_md_files = Vec::new();
    for md_path in &md_files {
        match fs::read_to_string(md_path) {
            Ok(content) => {
                let has_checked_rust = audit_markdown_content(
                    &md_path.display().to_string(),
                    &content,
                    &mut violations,
                );
                if has_checked_rust {
                    compilable_md_files.push(md_path.clone());
                }
            }
            Err(err) => violations.push(format!("failed reading {}: {err}", md_path.display())),
        }
    }

    let mut rustdoc_files_compiled = 0usize;
    if let Some(env) = discover_kpui_rustdoc_env() {
        for md_path in &compilable_md_files {
            if let Err(err) = run_rustdoc_compile_test(md_path, &env) {
                violations.push(err);
            } else {
                rustdoc_files_compiled += 1;
            }
        }
    }

    if violations.is_empty() {
        Ok(MarkdownReport {
            required_routes_verified: verified_routes,
            built_html_routes_verified,
            markdown_files_scanned: md_files.len(),
            rustdoc_files_compiled,
            llms_txt_bytes,
        })
    } else {
        Err(violations)
    }
}

fn verify_source_routes(docs_dir: &Path, violations: &mut Vec<String>) -> usize {
    let mut verified = 0usize;
    for route in REQUIRED_DOC_ROUTES {
        let zh_path = docs_dir.join(route);
        let en_path = docs_dir.join("en").join(route);
        if zh_path.is_file() {
            verified += 1;
        } else {
            violations.push(format!(
                "missing zh-CN required route: {}",
                zh_path.display()
            ));
        }
        if en_path.is_file() {
            verified += 1;
        } else {
            violations.push(format!("missing en/ required route: {}", en_path.display()));
        }
    }
    verified
}

fn verify_built_dist_routes(docs_dir: &Path, violations: &mut Vec<String>) -> usize {
    let dist_dir = docs_dir.join(".vitepress").join("dist");
    if !dist_dir.is_dir() {
        return 0;
    }
    let mut verified = 0usize;
    for required_root in ["index.html", "en/index.html", "llms.txt"] {
        let p = dist_dir.join(required_root);
        if !p.is_file() {
            violations.push(format!("missing built VitePress artifact: {}", p.display()));
        }
    }
    for md_route in REQUIRED_DOC_ROUTES {
        let html_route = md_route.trim_end_matches(".md").to_owned() + ".html";
        let zh_html = dist_dir.join(&html_route);
        let en_html = dist_dir.join("en").join(&html_route);
        if zh_html.is_file() {
            verified += 1;
        } else {
            violations.push(format!(
                "missing built zh-CN HTML route: {}",
                zh_html.display()
            ));
        }
        if en_html.is_file() {
            verified += 1;
        } else {
            violations.push(format!(
                "missing built en/ HTML route: {}",
                en_html.display()
            ));
        }
    }
    verified
}

fn verify_llms_txt(llms_path: &Path, violations: &mut Vec<String>) -> usize {
    match fs::read_to_string(llms_path) {
        Ok(text) => {
            let label = llms_path.display().to_string();
            audit_llms_header_keys(&label, &text, violations);
            audit_stale_strings(&label, &text, violations);
            text.len()
        }
        Err(_) => {
            violations.push(format!(
                "missing required public/llms.txt: {}",
                llms_path.display()
            ));
            0
        }
    }
}

fn audit_llms_header_keys(label: &str, text: &str, violations: &mut Vec<String>) {
    if text.trim().is_empty() {
        violations.push(format!("public/llms.txt is empty: {label}"));
        return;
    }
    let header_window: String = text.lines().take(24).collect::<Vec<_>>().join("\n");
    for key in REQUIRED_LLMS_HEADER_KEYS {
        if !header_window.contains(key) {
            violations.push(format!(
                "public/llms.txt missing required header field '{key}' in {label}"
            ));
        }
    }
}

struct RustdocEnv {
    deps_dir: PathBuf,
    kpui_rlib: PathBuf,
    kpui_test_rlib: Option<PathBuf>,
}

fn discover_kpui_rustdoc_env() -> Option<RustdocEnv> {
    let manifest_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let ws_root = manifest_dir.parent().and_then(|p| p.parent())?;
    let mut candidate_dirs = Vec::new();
    if let Ok(custom_target) = std::env::var("CARGO_TARGET_DIR") {
        candidate_dirs.push(PathBuf::from(custom_target).join("debug").join("deps"));
    }
    candidate_dirs.push(ws_root.join("target").join("debug").join("deps"));
    if let Ok(exe) = std::env::current_exe()
        && let Some(parent) = exe.parent()
    {
        candidate_dirs.push(parent.join("deps"));
    }

    for deps_dir in candidate_dirs {
        if let Some(kpui_rlib) = find_newest_rlib(&deps_dir, "libkpui-") {
            let kpui_test_rlib = find_newest_rlib(&deps_dir, "libkpui_test-");
            return Some(RustdocEnv {
                deps_dir,
                kpui_rlib,
                kpui_test_rlib,
            });
        }
    }
    None
}

fn find_newest_rlib(deps_dir: &Path, exact_prefix: &str) -> Option<PathBuf> {
    let entries = fs::read_dir(deps_dir).ok()?;
    let mut best: Option<(SystemTime, u64, PathBuf)> = None;
    for entry in entries.flatten() {
        let name = entry.file_name();
        let Some(s) = name.to_str() else {
            continue;
        };
        if !s.starts_with(exact_prefix) || !s.ends_with(".rlib") {
            continue;
        }
        let Ok(meta) = entry.metadata() else {
            continue;
        };
        let mtime = meta.modified().unwrap_or(SystemTime::UNIX_EPOCH);
        let len = meta.len();
        if best
            .as_ref()
            .is_none_or(|(b_time, b_len, _)| (mtime, len) > (*b_time, *b_len))
        {
            best = Some((mtime, len, entry.path()));
        }
    }
    best.map(|(_, _, p)| p)
}

fn run_rustdoc_compile_test(md_path: &Path, env: &RustdocEnv) -> Result<(), String> {
    let mut cmd = Command::new("rustdoc");
    cmd.arg("--test")
        .arg(md_path)
        .arg("--edition")
        .arg("2024")
        .arg("--test-args=--test-threads=1")
        .arg("-L")
        .arg(format!("dependency={}", env.deps_dir.display()))
        .arg("--extern")
        .arg(format!("kpui={}", env.kpui_rlib.display()));
    if let Some(ref test_rlib) = env.kpui_test_rlib {
        cmd.arg("--extern")
            .arg(format!("kpui_test={}", test_rlib.display()));
    }
    let output = cmd.output().map_err(|e| {
        format!(
            "failed spawning rustdoc --test for {}: {e}",
            md_path.display()
        )
    })?;
    if output.status.success() {
        Ok(())
    } else {
        let stdout = String::from_utf8_lossy(&output.stdout);
        let stderr = String::from_utf8_lossy(&output.stderr);
        Err(format!(
            "rustdoc snippet compilation failed in {}:\n{}{}",
            md_path.display(),
            stdout.trim(),
            stderr.trim()
        ))
    }
}

fn collect_markdown_files(dir: &Path, out: &mut Vec<PathBuf>, violations: &mut Vec<String>) {
    let entries = match fs::read_dir(dir) {
        Ok(e) => e,
        Err(err) => {
            violations.push(format!("cannot read docs dir {}: {err}", dir.display()));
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
            if matches!(name_str, "node_modules" | ".vitepress" | "dist" | ".git") {
                continue;
            }
            collect_markdown_files(&path, out, violations);
        } else if Path::new(name_str)
            .extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("md"))
        {
            out.push(path);
        }
    }
}

fn audit_stale_strings(label: &str, text: &str, violations: &mut Vec<String>) {
    for (line_idx, line) in text.lines().enumerate() {
        for &stale in STALE_DOC_STRINGS {
            if line.contains(stale) {
                violations.push(format!(
                    "stale identifier '{stale}' at {label}:{}",
                    line_idx + 1
                ));
            }
        }
    }
}

fn parse_fence_marker(trimmed: &str) -> Option<(u8, usize, &str)> {
    let first = *trimmed.as_bytes().first()?;
    if first != b'`' && first != b'~' {
        return None;
    }
    let count = trimmed.bytes().take_while(|&b| b == first).count();
    if count < 3 {
        return None;
    }
    Some((first, count, trimmed[count..].trim()))
}

fn is_checked_rust_fence(info: &str) -> bool {
    let tokens: Vec<&str> = info
        .split(|c: char| c == ',' || c.is_ascii_whitespace())
        .filter(|s| !s.is_empty())
        .collect();
    let is_rust = tokens.first().is_some_and(|&t| t == "rust" || t == "rs");
    is_rust && !tokens.iter().any(|&t| t == "ignore" || t == "text")
}

/// Audits markdown syntax, stale symbols, and `.unwrap()`; returns whether the doc has `rust` fences for `rustdoc --test`.
fn audit_markdown_content(label: &str, text: &str, violations: &mut Vec<String>) -> bool {
    audit_stale_strings(label, text, violations);

    let mut has_checked_rust = false;
    let mut active_fence: Option<(u8, usize, usize, bool, String)> = None;
    for (idx, raw_line) in text.lines().enumerate() {
        let line_no = idx + 1;
        let trimmed = raw_line.trim_start();
        if let Some((f_char, f_len, open_line, is_rust_checked, ref mut snippet)) = active_fence {
            if let Some((c_char, c_len, rest)) = parse_fence_marker(trimmed)
                && c_char == f_char
                && c_len >= f_len
                && rest.is_empty()
            {
                if is_rust_checked {
                    has_checked_rust = true;
                }
                let is_test_snippet =
                    snippet.contains("#[test]") || snippet.contains("#[cfg(test)]");
                if !is_test_snippet && snippet.contains(".unwrap()") {
                    violations.push(format!(
                        "forbidden `.unwrap()` in non-test code snippet starting at {label}:{open_line}"
                    ));
                }
                active_fence = None;
                continue;
            }
            snippet.push_str(raw_line);
            snippet.push('\n');
        } else if let Some((o_char, o_len, info)) = parse_fence_marker(trimmed)
            && !info.contains('`')
        {
            active_fence = Some((
                o_char,
                o_len,
                line_no,
                is_checked_rust_fence(info),
                String::new(),
            ));
        }
    }

    if let Some((_, _, open_line, _, _)) = active_fence {
        violations.push(format!(
            "unclosed markdown code fence opened at {label}:{open_line}"
        ));
    }
    has_checked_rust
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn markdown_and_llms_auditors_enforce_header_keys_fences_and_non_ignore_rust_detection() {
        let bad_doc = "Intro mentioning PluginValidator\n```rust\nlet x = foo().unwrap();\n```\n```rust\nunclosed";
        let mut errs = Vec::new();
        let has_rust = audit_markdown_content("guide/bad.md", bad_doc, &mut errs);
        assert!(has_rust);
        assert!(errs.iter().any(|e| e.contains("PluginValidator")));
        assert!(errs.iter().any(|e| e.contains(".unwrap()")));
        assert!(
            errs.iter()
                .any(|e| e.contains("unclosed markdown code fence"))
        );

        let ignored_doc = "```rust,ignore\nlet future_api = 1;\n```";
        let mut ig_errs = Vec::new();
        assert!(!audit_markdown_content(
            "guide/blueprint.md",
            ignored_doc,
            &mut ig_errs
        ));
        assert!(ig_errs.is_empty());

        let mut llms_errs = Vec::new();
        audit_llms_header_keys(
            "public/llms.txt",
            "# KPUI\nversion: 0.1.0\n",
            &mut llms_errs,
        );
        assert_eq!(llms_errs.len(), 4);

        let valid_llms = "compatible_kpui_rev: abc1234\nkpui_docs_version: 0.1.0\npackage_inventory: 27\nactive_milestone_baseline: Wave-0\n";
        let mut ok_llms = Vec::new();
        audit_llms_header_keys("public/llms.txt", valid_llms, &mut ok_llms);
        assert!(ok_llms.is_empty());

        if let Some(env) = discover_kpui_rustdoc_env() {
            let tmp = std::env::temp_dir();
            let ok_md = tmp.join("kpui_bench_doctest_ok.md");
            let bad_md = tmp.join("kpui_bench_doctest_bad.md");
            fs::write(
                &ok_md,
                "# Demo\n```rust\nuse kpui::prelude::*;\nlet k = NodeKey::from_str(\"ok\");\nassert!(k.is_defined());\n```\n",
            )
            .unwrap();
            fs::write(
                &bad_md,
                "# Broken\n```rust\nlet x: kpui::prelude::NonExistentType = 1;\n```\n",
            )
            .unwrap();
            let ok_res = run_rustdoc_compile_test(&ok_md, &env);
            let bad_res = run_rustdoc_compile_test(&bad_md, &env);
            let _ = fs::remove_file(&ok_md);
            let _ = fs::remove_file(&bad_md);
            assert!(ok_res.is_ok(), "expected rustdoc pass, got {ok_res:?}");
            assert!(bad_res.is_err());
        }
    }
}
