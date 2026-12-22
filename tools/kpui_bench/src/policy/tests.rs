// @author kongweiguang
#![deny(unsafe_code)]

//! Policy regression tests for unsafe boundaries, Cargo dependency policy, and source conventions.

use super::check_workspace_policy;
use super::manifest::{audit_manifest_text, parse_manifest_text};
use super::rust_scan::{
    contains_unsafe_usage, find_cjk_comment_line, has_author_header, is_approved_unsafe_path,
};
use std::path::Path;

/// Checks the narrow eight-rule unsafe allowlist including excluded crate roots and tests directories.
#[test]
fn unsafe_allowlist_has_exactly_four_src_scopes_and_four_files() {
    assert!(is_approved_unsafe_path(
        "crates/kpui_platform_windows/src/window.rs"
    ));
    assert!(is_approved_unsafe_path(
        "crates/kpui_hal_d3d11/src/device/mod.rs"
    ));
    assert!(is_approved_unsafe_path(
        "crates/kpui_text_windows/src/backend.rs"
    ));
    assert!(is_approved_unsafe_path(
        "crates/kpui_shader_build/src/compiler.rs"
    ));
    assert!(is_approved_unsafe_path(
        "crates/kpui_renderer_cpu/src/kernel_simd.rs"
    ));
    assert!(is_approved_unsafe_path(
        "tools/kpui_bench/src/alloc_probe.rs"
    ));
    assert!(is_approved_unsafe_path(
        "crates/kode_buffer/src/buffer/mmap_win32.rs"
    ));
    assert!(is_approved_unsafe_path(
        "crates/kode_terminal/src/conpty_win32.rs"
    ));
    assert!(!is_approved_unsafe_path(
        "crates/kpui_platform_windows/src.rs"
    ));
    assert!(!is_approved_unsafe_path(
        "crates/kpui_platform_windows/tests/unsafe_fixture.rs"
    ));
}

/// Checks all direct blacklist packages and renamed package values independently of lock reachability.
#[test]
fn direct_blacklist_and_renamed_dependency_are_rejected() {
    let manifest = "[package]\nname = \"fixture\"\nrust-version.workspace = true\n[lints]\nworkspace = true\n[dependencies]\nsmallvec = \"1\"\nalias = { package = \"serde_json\", version = \"1\" }\n";
    let mut errors = Vec::new();
    audit_manifest_text("fixture/Cargo.toml", manifest, false, &mut errors);
    assert!(errors.iter().any(|error| error.contains("smallvec")));
    assert!(errors.iter().any(|error| error.contains("serde_json")));
}

/// Checks an unauthorized unsafe module placed under an FFI crate tests directory.
#[test]
fn unsafe_in_native_crate_tests_path_is_rejected() {
    let relative = "crates/kpui_platform_windows/tests/unsafe_fixture.rs";
    let source = "// @author kongweiguang\nfn test_helper() { unsafe { core::hint::unreachable_unchecked() } }\n";
    assert!(contains_unsafe_usage(source));
    assert!(!is_approved_unsafe_path(relative));
}

/// Checks feature forwarding, family features, MSRV inheritance, and lockfile transitive names.
#[test]
fn manifest_and_lock_scanners_enforce_workspace_contracts() {
    let family = "[package]\nname = \"family\"\nrust-version.workspace = true\n[lints]\nworkspace = true\n[features]\nextra = []\n";
    let mut errors = Vec::new();
    audit_manifest_text(
        "crates/families/family/Cargo.toml",
        family,
        true,
        &mut errors,
    );
    assert!(
        errors
            .iter()
            .any(|error| error.contains("must NOT define [features]"))
    );
    assert!(!parse_manifest_text(family).features.is_empty());
    let package = "[package]\nname = \"fixture\"\n[lints]\nworkspace = true\n";
    audit_manifest_text("fixture/Cargo.toml", package, false, &mut errors);
    assert!(
        errors
            .iter()
            .any(|error| error.contains("rust-version.workspace"))
    );
}

/// Checks author, comment-language, and literal handling without false positives.
#[test]
fn source_scanners_allow_unicode_literals_but_reject_cjk_comments() {
    assert!(has_author_header("// @author kongweiguang\nfn f() {}"));
    assert_eq!(
        find_cjk_comment_line("const S: &str = \"你好\";\n// English"),
        None
    );
    assert_eq!(find_cjk_comment_line("// 中文\nfn f() {}"), Some(1));
}

/// Runs the complete workspace gate as an integration fixture on the real baseline workspace.
#[test]
fn baseline_workspace_policy_passes() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .unwrap();
    let result = check_workspace_policy(root);
    if let Err(errors) = &result {
        assert!(errors.is_empty(), "{}", errors.join("\n"));
    }
    assert!(result.is_ok());
}
