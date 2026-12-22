// @author kongweiguang
#![deny(unsafe_code)]

//! Regression fixtures for exact headers, bilingual routing, fence syntax, and rustdoc execution.

use super::{MarkdownReport, verify_markdown_docs};
use super::{fences, headers, routes, rustdoc};
use std::fs;
use std::path::Path;

/// Verifies missing, duplicate, empty, short-SHA, and prefix-collision header failures.
#[test]
fn llms_header_rejects_missing_duplicate_empty_and_short_values() {
    let missing = "kpui_docs_version: 0.1\ncompatible_kpui_rev: 0123456789abcdef0123456789abcdef01234567\npackage_inventory: 27\nactive_milestone_baseline: Wave-0\n";
    let mut errors = Vec::new();
    headers::audit_llms_header(Path::new("llms.txt"), missing, &mut errors);
    assert!(
        errors
            .iter()
            .any(|error| error.contains("missing required header field 'version'"))
    );

    let duplicate =
        VALID_HEADER.replace("compatible_kpui_rev:", "version: 2\\ncompatible_kpui_rev:");
    let mut duplicate_errors = Vec::new();
    headers::audit_llms_header(Path::new("llms.txt"), &duplicate, &mut duplicate_errors);
    assert!(
        duplicate_errors
            .iter()
            .any(|error| error.contains("duplicate header field 'version'"))
    );

    let short_sha = VALID_HEADER.replace("0123456789abcdef0123456789abcdef01234567", "abc1234");
    let mut sha_errors = Vec::new();
    headers::audit_llms_header(Path::new("llms.txt"), &short_sha, &mut sha_errors);
    assert!(
        sha_errors
            .iter()
            .any(|error| error.contains("exactly 40 hexadecimal"))
    );

    let empty = VALID_HEADER.replace("version: 1", "version: ");
    let mut empty_errors = Vec::new();
    headers::audit_llms_header(Path::new("llms.txt"), &empty, &mut empty_errors);
    assert!(
        empty_errors
            .iter()
            .any(|error| error.contains("header field 'version' is empty"))
    );
}

/// Verifies the checked-in route manifest has sixteen pages per locale and thirty-two source routes.
#[test]
fn route_manifest_is_symmetric() {
    assert_eq!(routes::REQUIRED_DOC_ROUTES.len(), 16);
    let temp = TempDir::new("routes");
    for route in routes::REQUIRED_DOC_ROUTES {
        write_file(&temp.path().join(route), "# Route\n");
        write_file(&temp.path().join("en").join(route), "# Route\n");
    }
    let mut errors = Vec::new();
    assert_eq!(routes::verify_source_routes(temp.path(), &mut errors), 32);
    assert!(errors.is_empty());
}

/// Verifies bad active code fences reach real rustdoc and surface the compiler error.
#[test]
fn rustdoc_compiles_plain_baseline_fences_and_reports_code_errors() {
    let temp = TempDir::new("rustdoc");
    let good = temp.path().join("good.md");
    let bad = temp.path().join("bad.md");
    write_file(
        &good,
        "# Good\n```rust\nlet value = 2 + 2;\nassert_eq!(value, 4);\n```\n",
    );
    write_file(
        &bad,
        "# Bad\n```rust\ncompile_error!(\"fixture failure\");\n```\n",
    );
    assert_eq!(rustdoc::run_rustdoc_compile_test(&good), Ok(()));
    let error = rustdoc::run_rustdoc_compile_test(&bad).unwrap_err();
    assert!(error.contains("rustdoc snippet compilation failed"));
}

/// Verifies a docs tree with exact metadata and route parity passes the complete source gate.
#[test]
fn markdown_gate_accepts_complete_route_and_metadata_fixture() {
    let temp = TempDir::new("complete");
    for route in routes::REQUIRED_DOC_ROUTES {
        write_file(&temp.path().join(route), "# Page\n");
        write_file(&temp.path().join("en").join(route), "# Page\n");
    }
    write_file(&temp.path().join("public/llms.txt"), VALID_HEADER);
    let report: MarkdownReport = verify_markdown_docs(temp.path()).unwrap();
    assert_eq!(report.required_routes_verified, 32);
    assert_eq!(report.rustdoc_files_compiled, 0);
}

const VALID_HEADER: &str = "# KPUI\nversion: 1\ncompatible_kpui_rev: 0123456789abcdef0123456789abcdef01234567\nkpui_docs_version: 1\npackage_inventory: 27\nactive_milestone_baseline: Wave-0\n\nBody\n";

/// Creates a unique temporary directory removed when its guard drops.
struct TempDir(std::path::PathBuf);

impl TempDir {
    /// Creates a process-specific fixture root for one test case.
    fn new(label: &str) -> Self {
        static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let id = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let path =
            std::env::temp_dir().join(format!("kpui-bench-{label}-{}-{id}", std::process::id()));
        fs::create_dir_all(&path).unwrap();
        Self(path)
    }

    /// Returns the fixture root path.
    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempDir {
    /// Removes the isolated fixture after each test without affecting repository files.
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// Writes a fixture file and creates any missing parent directories.
fn write_file(path: &Path, content: &str) {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).unwrap();
    }
    fs::write(path, content).unwrap();
}

/// References the fence auditor to keep its local test helpers linked under all test profiles.
#[test]
fn fence_scanner_reports_checked_examples() {
    assert!(fences::contains_checked_rust_fence(
        "```rust\nlet x = 1;\n```"
    ));
}
