// @author kongweiguang
#![deny(unsafe_code)]
#![allow(
    clippy::expect_used,
    reason = "Integration fixtures must fail immediately when subprocess and temporary file setup is unavailable"
)]

//! Real subprocess coverage for CLI exit codes, structured errors, and positive JSON gates.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

/// Runs the built CLI with isolated arguments and captures its real process status.
fn run_cli(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_kpui_bench"))
        .args(args)
        .output()
        .expect("kpui_bench subprocess must start")
}

/// Rejects unknown options and inactive scenarios through the real process boundary.
#[test]
fn unknown_flag_and_inactive_scenario_exit_nonzero() {
    let unknown = run_cli(&["--not-a-flag"]);
    assert!(!unknown.status.success());
    assert!(String::from_utf8_lossy(&unknown.stderr).contains("unknown CLI flag"));
    let inactive = run_cli(&["--scenario", "virtual_1m_splice", "--json"]);
    assert!(!inactive.status.success());
    assert!(String::from_utf8_lossy(&inactive.stdout).contains("scenario_not_active"));
}

/// Runs the real 10k runtime fixture through the public scenario CLI.
#[test]
fn stress_10k_240hz_scenario_exits_successfully() {
    let output = run_cli(&["--scenario", "stress_10k_240hz", "--json"]);
    assert!(
        output.status.success(),
        "scenario failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(stdout.contains("\"name\":\"stress_10k_240hz\""));
    assert!(stdout.contains("\"alloc_count\":0"));
    assert!(stdout.contains("\"steady_alloc_bytes\":0"));
}

/// Rejects a valid PE fixture that exceeds the caller-selected byte budget.
#[test]
fn oversize_pe_fixture_exits_nonzero() {
    let temp = TempDir::new("pe");
    let executable = temp.path().join("oversize.exe");
    fs::write(&executable, synthetic_pe()).expect("fixture write succeeds");
    let output = run_cli(&[
        "--binary",
        executable.to_str().expect("path is UTF-8"),
        "--max-bytes",
        "100",
        "--json",
    ]);
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stdout).contains("binary_violation"));
}

/// Rejects both forbidden package names and direct smallvec aliases in temporary workspaces.
#[test]
fn forbidden_dependency_and_smallvec_exit_nonzero() {
    for dependency in [
        "smallvec = \"1\"",
        "bad_alias = { package = \"serde_json\", version = \"1\" }",
    ] {
        let temp = TempDir::new("dependency");
        write_workspace(temp.path(), dependency, "");
        let output = run_cli(&[
            "--check-policy",
            "--workspace",
            temp.path().to_str().expect("path is UTF-8"),
            "--json",
        ]);
        assert!(!output.status.success());
        assert!(String::from_utf8_lossy(&output.stdout).contains("policy_violation"));
    }
}

/// Rejects an unsafe block in tests/ even when its crate is one of the native FFI allowlist entries.
#[test]
fn unauthorized_unsafe_under_native_crate_tests_exits_nonzero() {
    let temp = TempDir::new("unsafe");
    write_workspace(temp.path(), "", "");
    let path = temp
        .path()
        .join("crates/kpui_platform_windows/tests/unsafe_fixture.rs");
    write_file(
        &path,
        "// @author kongweiguang\nfn forbidden() { unsafe { core::hint::unreachable_unchecked() } }\n",
    );
    let output = run_cli(&[
        "--check-policy",
        "--workspace",
        temp.path().to_str().expect("path is UTF-8"),
        "--json",
    ]);
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stdout).contains("unauthorized `unsafe`"));
}

/// Rejects missing, duplicate, and short-SHA header cases through the docs CLI.
#[test]
fn malformed_llms_headers_exit_nonzero() {
    let headers = [
        "kpui_docs_version: 1\ncompatible_kpui_rev: 0123456789abcdef0123456789abcdef01234567\npackage_inventory: 27\nactive_milestone_baseline: Wave-0\n",
        "version: 1\nversion: 2\ncompatible_kpui_rev: 0123456789abcdef0123456789abcdef01234567\nkpui_docs_version: 1\npackage_inventory: 27\nactive_milestone_baseline: Wave-0\n",
        "version: 1\ncompatible_kpui_rev: abc1234\nkpui_docs_version: 1\npackage_inventory: 27\nactive_milestone_baseline: Wave-0\n",
    ];
    for header in headers {
        let temp = TempDir::new("header");
        write_docs_fixture(temp.path(), header, None);
        let output = run_cli(&[
            "--verify-markdown",
            temp.path().to_str().expect("path is UTF-8"),
            "--json",
        ]);
        assert!(!output.status.success());
        assert!(String::from_utf8_lossy(&output.stdout).contains("markdown_violation"));
    }
}

/// Rejects an uncompilable active Rust fence after all unrelated route and header checks pass.
#[test]
fn uncompilable_rust_fence_exits_nonzero() {
    let temp = TempDir::new("fence");
    let invalid = "# Broken\n```rust\ncompile_error!(\"expected fixture failure\");\n```\n";
    write_docs_fixture(temp.path(), valid_header(), Some(invalid));
    let output = run_cli(&[
        "--verify-markdown",
        temp.path().to_str().expect("path is UTF-8"),
        "--json",
    ]);
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stdout).contains("rustdoc snippet compilation failed"));
}

/// Requires valid JSON and a successful status from the actual workspace policy gate.
#[test]
fn policy_gate_emits_valid_json_and_exits_zero() {
    let output = run_cli(&["--check-policy", "--json"]);
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stdout)
    );
    let output = String::from_utf8(output.stdout).expect("JSON output is UTF-8");
    assert_json(&output);
    assert!(output.contains("\"status\":\"ok\""));
}

/// Requires valid JSON and a successful status from the actual self-test including the warm window.
#[test]
fn self_test_emits_valid_json_and_exits_zero() {
    let output = run_cli(&["--self-test", "--json"]);
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stdout)
    );
    assert_json(&String::from_utf8(output.stdout).expect("JSON output is UTF-8"));
}

/// Checks report output has one complete JSON object and no trailing data.
fn assert_json(input: &str) {
    let bytes = input.trim().as_bytes();
    let end = parse_value(bytes, skip_ws(bytes, 0)).expect("valid JSON value");
    assert_eq!(
        skip_ws(bytes, end),
        bytes.len(),
        "JSON output has trailing bytes"
    );
}

/// Parses one JSON value and returns the first byte after it.
fn parse_value(bytes: &[u8], index: usize) -> Option<usize> {
    let index = skip_ws(bytes, index);
    match *bytes.get(index)? {
        b'{' => parse_container(bytes, index, b'{', b'}'),
        b'[' => parse_container(bytes, index, b'[', b']'),
        b'"' => parse_string(bytes, index),
        b't' if bytes.get(index..index + 4)? == b"true" => Some(index + 4),
        b'f' if bytes.get(index..index + 5)? == b"false" => Some(index + 5),
        b'n' if bytes.get(index..index + 4)? == b"null" => Some(index + 4),
        b'-' | b'0'..=b'9' => parse_number(bytes, index),
        _ => None,
    }
}

/// Parses an object or array while validating separators, keys, and nested values.
fn parse_container(bytes: &[u8], start: usize, open: u8, close: u8) -> Option<usize> {
    if *bytes.get(start)? != open {
        return None;
    }
    let mut index = skip_ws(bytes, start + 1);
    if bytes.get(index) == Some(&close) {
        return Some(index + 1);
    }
    loop {
        if open == b'{' {
            index = parse_string(bytes, index)?;
            index = skip_ws(bytes, index);
            if bytes.get(index) != Some(&b':') {
                return None;
            }
            index += 1;
        }
        index = parse_value(bytes, index)?;
        index = skip_ws(bytes, index);
        match bytes.get(index)? {
            byte if *byte == close => return Some(index + 1),
            b',' => index = skip_ws(bytes, index + 1),
            _ => return None,
        }
    }
}

/// Parses a JSON string including escaped controls and four-digit Unicode escapes.
fn parse_string(bytes: &[u8], start: usize) -> Option<usize> {
    if bytes.get(start) != Some(&b'"') {
        return None;
    }
    let mut index = start + 1;
    while index < bytes.len() {
        match bytes[index] {
            b'"' => return Some(index + 1),
            b'\\' => {
                index += 1;
                match *bytes.get(index)? {
                    b'"' | b'\\' | b'/' | b'b' | b'f' | b'n' | b'r' | b't' => index += 1,
                    b'u' => {
                        for digit in bytes.get(index + 1..index + 5)? {
                            if !digit.is_ascii_hexdigit() {
                                return None;
                            }
                        }
                        index += 5;
                    }
                    _ => return None,
                }
            }
            byte if byte < 0x20 => return None,
            _ => index += 1,
        }
    }
    None
}

/// Parses the JSON number grammar without accepting leading zeroes or incomplete exponents.
fn parse_number(bytes: &[u8], start: usize) -> Option<usize> {
    let mut index = start;
    if bytes.get(index) == Some(&b'-') {
        index += 1;
    }
    if bytes.get(index) == Some(&b'0') {
        index += 1;
        if bytes.get(index).is_some_and(u8::is_ascii_digit) {
            return None;
        }
    } else {
        let first = index;
        while bytes.get(index).is_some_and(u8::is_ascii_digit) {
            index += 1;
        }
        if first == index {
            return None;
        }
    }
    if bytes.get(index) == Some(&b'.') {
        index += 1;
        let first = index;
        while bytes.get(index).is_some_and(u8::is_ascii_digit) {
            index += 1;
        }
        if first == index {
            return None;
        }
    }
    if matches!(bytes.get(index), Some(b'e' | b'E')) {
        index += 1;
        if matches!(bytes.get(index), Some(b'+' | b'-')) {
            index += 1;
        }
        let first = index;
        while bytes.get(index).is_some_and(u8::is_ascii_digit) {
            index += 1;
        }
        if first == index {
            return None;
        }
    }
    Some(index)
}

/// Skips JSON whitespace while keeping the parser independent of locale settings.
fn skip_ws(bytes: &[u8], mut index: usize) -> usize {
    while bytes
        .get(index)
        .is_some_and(|byte| matches!(byte, b' ' | b'\n' | b'\r' | b'\t'))
    {
        index += 1;
    }
    index
}

/// Builds a valid enough PE header with four section records for the size-cap test.
fn synthetic_pe() -> Vec<u8> {
    let mut bytes = vec![0u8; 512];
    bytes[..2].copy_from_slice(b"MZ");
    bytes[0x3c..0x40].copy_from_slice(&0x80u32.to_le_bytes());
    bytes[0x80..0x84].copy_from_slice(b"PE\0\0");
    bytes[0x86..0x88].copy_from_slice(&4u16.to_le_bytes());
    let sections = 0x80 + 24;
    for (offset, name) in [
        b".text\0\0\0" as &[u8; 8],
        b".rdata\0\0",
        b".pdata\0\0",
        b".data\0\0\0",
    ]
    .into_iter()
    .enumerate()
    {
        let start = sections + offset * 40;
        bytes[start..start + 8].copy_from_slice(name);
    }
    bytes
}

/// Writes all required source routes, the header, and one optional active Rust code block.
fn write_docs_fixture(root: &Path, header: &str, replacement: Option<&str>) {
    let routes = [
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
    for route in routes {
        let content = if route == "guide/quickstart.md" {
            replacement.unwrap_or("# Route\n")
        } else {
            "# Route\n"
        };
        write_file(&root.join(route), content);
        write_file(&root.join("en").join(route), "# Route\n");
    }
    write_file(&root.join("public/llms.txt"), header);
}

/// Returns the five required exact header fields with a 40-digit hexadecimal revision.
fn valid_header() -> &'static str {
    "# KPUI\nversion: 1\ncompatible_kpui_rev: 0123456789abcdef0123456789abcdef01234567\nkpui_docs_version: 1\npackage_inventory: 27\nactive_milestone_baseline: Wave-0\n\n"
}

/// Creates a minimal kpui workspace that can be scanned without invoking Cargo metadata.
fn write_workspace(root: &Path, extra_dependency: &str, _unused: &str) {
    write_file(
        &root.join("Cargo.toml"),
        "// @author kongweiguang\n[workspace]\nmembers = [\"crates/kpui\"]\nresolver = \"3\"\n[workspace.package]\nrust-version = \"1.95\"\n[workspace.dependencies]\n",
    );
    let manifest = format!(
        "# @author kongweiguang\n[package]\nname = \"kpui\"\nversion = \"0.1.0\"\nrust-version.workspace = true\n[features]\ndefault = []\ndiagnostics = [\"kpui_diagnostics/full-linter\"]\n[dependencies]\n{extra_dependency}\n[lints]\nworkspace = true\n"
    );
    write_file(&root.join("crates/kpui/Cargo.toml"), &manifest);
    write_file(
        &root.join("Cargo.lock"),
        "version = 4\n\n[[package]]\nname = \"kpui\"\nversion = \"0.1.0\"\n",
    );
    write_file(
        &root.join("crates/kpui/src/lib.rs"),
        "// @author kongweiguang\npub fn baseline() {}\n",
    );
}

/// Creates parent directories before writing one isolated fixture file.
fn write_file(path: &Path, content: &str) {
    fs::create_dir_all(path.parent().expect("fixture has parent"))
        .expect("fixture directory creation succeeds");
    fs::write(path, content).expect("fixture write succeeds");
}

/// Creates and removes a unique temporary directory around each subprocess fixture.
struct TempDir(PathBuf);

impl TempDir {
    /// Creates a process-specific temporary fixture root.
    fn new(label: &str) -> Self {
        static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let number = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "kpui-bench-cli-{label}-{}-{number}",
            std::process::id()
        ));
        fs::create_dir_all(&path).expect("temporary root creation succeeds");
        Self(path)
    }

    /// Returns the fixture root.
    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempDir {
    /// Cleans up fixture files after every test.
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}
