// @author kongweiguang
#![deny(unsafe_code)]

//! Regression fixtures for Agent Skill validation, bilingual routing, fence syntax, and rustdoc execution.

use super::{MarkdownReport, verify_markdown_docs};
use super::{fences, routes, rustdoc, skill};
use std::fs;
use std::path::Path;

/// Verifies missing, duplicate, empty, wrong-name frontmatter and broken reference link failures.
#[test]
fn skill_frontmatter_rejects_missing_duplicate_empty_and_broken_reference_links() {
    let missing_desc = "---\nname: kpui\n---\n# Skill\n";
    let mut errors = Vec::new();
    skill::audit_skill_frontmatter(Path::new("SKILL.md"), missing_desc, &mut errors);
    assert!(
        errors
            .iter()
            .any(|error| error.contains("missing required frontmatter field 'description'"))
    );

    let duplicate = "---\nname: kpui\nname: other\ndescription: demo\n---\n";
    let mut duplicate_errors = Vec::new();
    skill::audit_skill_frontmatter(Path::new("SKILL.md"), duplicate, &mut duplicate_errors);
    assert!(
        duplicate_errors
            .iter()
            .any(|error| error.contains("duplicate frontmatter field 'name'"))
    );

    let empty = "---\nname: kpui\ndescription: >-\n---\n";
    let mut empty_errors = Vec::new();
    skill::audit_skill_frontmatter(Path::new("SKILL.md"), empty, &mut empty_errors);
    assert!(
        empty_errors
            .iter()
            .any(|error| error.contains("frontmatter field 'description' is empty"))
    );

    let temp = TempDir::new("skill-refs");
    let skill_md = temp.path().join("SKILL.md");
    let mut ref_errors = Vec::new();
    skill::verify_reference_links(
        temp.path(),
        &skill_md,
        "[Guide](references/missing.md)\n",
        &mut ref_errors,
    );
    assert!(
        ref_errors
            .iter()
            .any(|error| error.contains("references/missing.md"))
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

/// Keeps source-only checks optional while making explicitly required dist failures visible.
#[test]
fn required_dist_rejects_missing_and_empty_exports() {
    let temp = TempDir::new("dist-requirement");
    let docs = temp.path().join("docs");
    fs::create_dir_all(&docs).unwrap();

    let mut optional_errors = Vec::new();
    assert_eq!(
        routes::verify_built_dist_routes(&docs, false, &mut optional_errors),
        0
    );
    assert!(optional_errors.is_empty());

    let mut missing_errors = Vec::new();
    assert_eq!(
        routes::verify_built_dist_routes(&docs, true, &mut missing_errors),
        0
    );
    assert!(
        missing_errors
            .iter()
            .any(|error| error.contains("dist is missing"))
    );

    fs::create_dir_all(temp.path().join("out")).unwrap();
    let mut empty_errors = Vec::new();
    assert_eq!(
        routes::verify_built_dist_routes(&docs, false, &mut empty_errors),
        0
    );
    assert!(empty_errors.is_empty());

    let mut required_empty_errors = Vec::new();
    assert_eq!(
        routes::verify_built_dist_routes(&docs, true, &mut required_empty_errors),
        0
    );
    assert!(
        required_empty_errors
            .iter()
            .any(|error| error.contains("dist is empty"))
    );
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

/// Verifies a docs tree with a valid Agent Skill bundle and route parity passes the gate.
#[test]
fn markdown_gate_accepts_complete_route_and_skill_fixture() {
    let temp = TempDir::new("complete");
    for route in routes::REQUIRED_DOC_ROUTES {
        write_file(&temp.path().join(route), "# Page\n");
        write_file(&temp.path().join("en").join(route), "# Page\n");
    }
    write_file(&temp.path().join("skills/kpui/SKILL.md"), VALID_SKILL);
    write_file(
        &temp.path().join("skills/kpui/references/intro.md"),
        "# Intro\n",
    );
    let report: MarkdownReport = verify_markdown_docs(temp.path(), false).unwrap();
    assert_eq!(report.required_routes_verified, 32);
    assert_eq!(report.skill_files_verified, 2);
    assert_eq!(report.rustdoc_files_compiled, 0);
}

const VALID_SKILL: &str = "---\nname: kpui\ndescription: >-\n  Build and verify KPUI apps.\n---\n# KPUI\nSee [Intro](references/intro.md).\n";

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
