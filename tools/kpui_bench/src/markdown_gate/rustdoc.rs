// @author kongweiguang
#![deny(unsafe_code)]

//! Real `rustdoc --test` execution with explicit missing-artifact failures for KPUI examples.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::SystemTime;

/// Compiles each applicable baseline Rust fence and reports missing KPUI rlibs instead of skipping.
pub(crate) fn run_rustdoc_compile_test(markdown_path: &Path) -> Result<(), String> {
    let text = fs::read_to_string(markdown_path).map_err(|error| {
        format!(
            "failed reading {} for rustdoc: {error}",
            markdown_path.display()
        )
    })?;
    let requires_kpui = crate::markdown_gate::fences::checked_rust_fence_uses_kpui(&text);
    let requires_kpui_test = crate::markdown_gate::fences::checked_rust_fence_uses_kpui_test(&text);
    let environment = if requires_kpui || requires_kpui_test {
        Some(discover_kpui_rustdoc_env().ok_or_else(|| format!(
            "required KPUI .rlib artifacts are missing for rustdoc --test on {}; run `cargo build -p kpui` before this docs gate",
            markdown_path.display()
        ))?)
    } else {
        None
    };

    let mut command = Command::new("rustdoc");
    command
        .arg("--test")
        .arg(markdown_path)
        .arg("--edition")
        .arg("2024")
        .arg("--test-args=--test-threads=1");
    if let Some(environment) = environment {
        if requires_kpui_test && environment.kpui_test_rlib.is_none() {
            return Err(format!(
                "required kpui_test .rlib artifact is missing for rustdoc --test on {}; run `cargo test -p kpui_test --no-run` before this docs gate",
                markdown_path.display()
            ));
        }
        command
            .arg("-L")
            .arg(format!("dependency={}", environment.deps_dir.display()));
        if requires_kpui {
            command
                .arg("--extern")
                .arg(format!("kpui={}", environment.kpui_rlib.display()));
        }
        if let Some(test_rlib) = environment.kpui_test_rlib {
            command
                .arg("--extern")
                .arg(format!("kpui_test={}", test_rlib.display()));
        }
    }
    let output = command.output().map_err(|error| {
        format!(
            "failed spawning rustdoc --test for {}: {error}",
            markdown_path.display()
        )
    })?;
    if output.status.success() {
        Ok(())
    } else {
        let stdout = String::from_utf8_lossy(&output.stdout);
        let stderr = String::from_utf8_lossy(&output.stderr);
        Err(format!(
            "rustdoc snippet compilation failed in {}:\n{}{}",
            markdown_path.display(),
            stdout.trim(),
            stderr.trim()
        ))
    }
}

/// Finds a built KPUI facade rlib in Cargo's standard workspace target locations.
fn discover_kpui_rustdoc_env() -> Option<RustdocEnv> {
    let manifest = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let workspace = manifest.parent()?.parent()?;
    let mut candidates = Vec::new();
    if let Ok(target_dir) = std::env::var("CARGO_TARGET_DIR") {
        candidates.push(PathBuf::from(target_dir).join("debug").join("deps"));
    }
    candidates.push(workspace.join("target").join("debug").join("deps"));
    if let Ok(executable) = std::env::current_exe()
        && let Some(parent) = executable.parent()
    {
        candidates.push(parent.join("deps"));
    }
    candidates.into_iter().find_map(|deps_dir| {
        // `kpui_test` builds a smaller subset `libkpui-*.rlib` that must stay alongside the
        // full-feature portable `libkpui-*.rlib`, so pick the largest `libkpui-` artifact first.
        let kpui_rlib = find_rlib(&deps_dir, "libkpui-", true)?;
        Some(RustdocEnv {
            deps_dir: deps_dir.clone(),
            kpui_rlib,
            kpui_test_rlib: find_rlib(&deps_dir, "libkpui_test-", false),
        })
    })
}

/// Selects a matching rlib by either largest size (breaking ties by mtime) or newest mtime.
fn find_rlib(directory: &Path, prefix: &str, prefer_largest: bool) -> Option<PathBuf> {
    let entries = fs::read_dir(directory).ok()?;
    let mut best: Option<(u64, SystemTime, PathBuf)> = None;
    for entry in entries.flatten() {
        let Some(name) = entry.file_name().to_str().map(str::to_owned) else {
            continue;
        };
        if !name.starts_with(prefix) || !name.ends_with(".rlib") {
            continue;
        }
        let metadata = entry.metadata().ok()?;
        let modified = metadata.modified().unwrap_or(SystemTime::UNIX_EPOCH);
        let candidate = (metadata.len(), modified, entry.path());
        let is_better = best.as_ref().is_none_or(|current| {
            if prefer_largest {
                (candidate.0, candidate.1) > (current.0, current.1)
            } else {
                (candidate.1, candidate.0) > (current.1, current.0)
            }
        });
        if is_better {
            best = Some(candidate);
        }
    }
    best.map(|(_, _, path)| path)
}

/// Paths needed to compile a Markdown fence that imports the KPUI facade.
struct RustdocEnv {
    deps_dir: PathBuf,
    kpui_rlib: PathBuf,
    kpui_test_rlib: Option<PathBuf>,
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Confirms missing required KPUI artifacts produce an actionable failure instead of a silent skip.
    #[test]
    fn missing_kpui_artifact_error_names_the_build_command() {
        let path = std::env::temp_dir().join("kpui_bench_missing_rlib.md");
        fs::write(&path, "```rust\nuse kpui::prelude::*;\n```\n").unwrap();
        if discover_kpui_rustdoc_env().is_none() {
            let error = run_rustdoc_compile_test(&path).unwrap_err();
            assert!(error.contains("cargo build -p kpui"));
        }
        let _ = fs::remove_file(path);
    }
}
