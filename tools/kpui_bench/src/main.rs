// @author kongweiguang
#![deny(unsafe_code)]
#![allow(
    clippy::print_stdout,
    clippy::print_stderr,
    reason = "The standalone benchmark CLI owns structured stdout and diagnostic stderr output"
)]

//! Standalone CLI for benchmark scenarios, allocation probes, policy checks, Markdown gates, and PE size checks.

mod abi;
mod alloc_probe;
mod markdown_gate;
mod pe_binary;
mod policy;
mod quantiles;
mod report;
mod scenarios;

use alloc_probe::CountingAlloc;
use markdown_gate::{MarkdownReport, verify_markdown_docs};
use pe_binary::{BinaryReport, inspect_binary_file};
use policy::{PolicyReport, WorkspaceProfile, check_workspace_policy};
use report::GateError;
use scenarios::{ScenarioReport, run_named_scenario, run_self_test};
use std::path::{Path, PathBuf};
use std::process::ExitCode;

#[global_allocator]
static GLOBAL_ALLOC: CountingAlloc = CountingAlloc::new();

const MAX_DESKTOP_GPU_BINARY_BYTES: u64 = 2_500_000;

/// Parsed options are kept private to the CLI so report serialization remains schema-focused.
#[derive(Debug, Default)]
struct CliArgs {
    self_test: bool,
    check_policy: bool,
    gate: bool,
    scenario: Option<String>,
    workspace_dir: Option<PathBuf>,
    verify_markdown: Option<PathBuf>,
    profile: WorkspaceProfile,
    require_dist: bool,
    binary_path: Option<PathBuf>,
    max_bytes: u64,
    json: bool,
    help: bool,
}

/// Parses all supported flags and rejects unknown or incomplete arguments before dispatch.
fn parse_cli_args() -> Result<CliArgs, String> {
    parse_args(std::env::args().skip(1))
}

/// Parses one supplied argument sequence so command-line validation can be exercised directly.
fn parse_args(args: impl Iterator<Item = String>) -> Result<CliArgs, String> {
    let mut out = CliArgs {
        max_bytes: MAX_DESKTOP_GPU_BINARY_BYTES,
        ..CliArgs::default()
    };
    let mut iter = args;
    while let Some(arg) = iter.next() {
        match arg.as_str() {
            "--self-test" => out.self_test = true,
            "--check-policy" => out.check_policy = true,
            "--gate" => out.gate = true,
            "--json" => out.json = true,
            "--require-dist" => out.require_dist = true,
            "--help" | "-h" => out.help = true,
            "--scenario" => out.scenario = Some(next_arg(&mut iter, "--scenario")?),
            "--profile" => {
                out.profile = WorkspaceProfile::parse(&next_arg(&mut iter, "--profile")?)?;
            }
            "--workspace" => {
                out.workspace_dir = Some(PathBuf::from(next_arg(&mut iter, "--workspace")?));
            }
            "--verify-markdown" => {
                out.verify_markdown =
                    Some(PathBuf::from(next_arg(&mut iter, "--verify-markdown")?));
            }
            "--binary" => out.binary_path = Some(PathBuf::from(next_arg(&mut iter, "--binary")?)),
            "--max-bytes" => {
                let raw = next_arg(&mut iter, "--max-bytes")?;
                out.max_bytes = raw
                    .parse::<u64>()
                    .map_err(|_| format!("invalid --max-bytes integer '{raw}'"))?;
            }
            unknown => return Err(format!("unknown CLI flag '{unknown}'")),
        }
    }
    if out.gate {
        out.self_test = true;
        out.check_policy = true;
        if out.scenario.is_none() {
            out.scenario = Some("contract_baseline".to_owned());
        }
    }
    if out.require_dist && out.verify_markdown.is_none() {
        return Err("--require-dist requires --verify-markdown <docs-dir>".to_owned());
    }
    let has_selection = out.self_test
        || out.check_policy
        || out.scenario.is_some()
        || out.verify_markdown.is_some()
        || out.binary_path.is_some();
    if !out.help && !has_selection {
        return Err("no gate selected; specify --gate, --self-test, --check-policy, --scenario, --verify-markdown, or --binary".to_owned());
    }
    Ok(out)
}

/// Reads the next argument and names the flag in any missing-value error.
fn next_arg(iter: &mut impl Iterator<Item = String>, flag: &str) -> Result<String, String> {
    iter.next()
        .ok_or_else(|| format!("{flag} requires a value"))
}

/// Resolves the workspace root from this package location when `--workspace` is not supplied.
fn default_workspace_root() -> PathBuf {
    let manifest_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    manifest_dir
        .parent()
        .and_then(|path| path.parent())
        .map_or(manifest_dir.clone(), Path::to_path_buf)
}

/// Runs selected checks, emits JSON or concise diagnostics, and returns a process status matching the result.
fn main() -> ExitCode {
    let args = match parse_cli_args() {
        Ok(args) => args,
        Err(message) => {
            let json = std::env::args().any(|arg| arg == "--json");
            if json {
                println!("{}", report::serialize_argument_error(&message));
            } else {
                eprintln!("kpui_bench argument error: {message}");
            }
            return ExitCode::FAILURE;
        }
    };
    if args.help {
        println!(
            "Usage: kpui_bench [--gate] [--self-test] [--check-policy [--profile <kpui|kode>]] [--scenario <name>] [--workspace <dir>] [--verify-markdown <dir> [--require-dist]] [--binary <exe>] [--max-bytes <n>] [--json]"
        );
        return ExitCode::SUCCESS;
    }
    execute(args)
}

/// Dispatches independent gate selections and accumulates structured errors without hiding failures.
fn execute(args: CliArgs) -> ExitCode {
    let mut errors = Vec::new();
    let mut self_report = None;
    let mut scenario_report = None;
    let mut policy_report = None;
    let mut markdown_report = None;
    let mut binary_report = None;
    if args.self_test {
        match run_self_test(&GLOBAL_ALLOC) {
            Ok(value) => self_report = Some(value),
            Err(error) => errors.push(GateError {
                code: error.code.to_owned(),
                message: error.message,
            }),
        }
    }
    if let Some(name) = args.scenario.as_deref() {
        match run_named_scenario(name, &GLOBAL_ALLOC) {
            Ok(value) => scenario_report = Some(value),
            Err(error) => errors.push(GateError {
                code: error.code.to_owned(),
                message: error.message,
            }),
        }
    }
    if args.check_policy {
        let root = args
            .workspace_dir
            .as_deref()
            .map_or_else(default_workspace_root, Path::to_path_buf);
        match check_workspace_policy(&root, args.profile) {
            Ok(value) => policy_report = Some(value),
            Err(violations) => errors.extend(violations.into_iter().map(|message| GateError {
                code: "policy_violation".to_owned(),
                message,
            })),
        }
    }
    if let Some(path) = args.verify_markdown.as_deref() {
        match verify_markdown_docs(path, args.require_dist) {
            Ok(value) => markdown_report = Some(value),
            Err(violations) => errors.extend(violations.into_iter().map(|message| GateError {
                code: "markdown_violation".to_owned(),
                message,
            })),
        }
    }
    if let Some(path) = args.binary_path.as_deref() {
        match inspect_binary_file(path, args.max_bytes) {
            Ok(value) => binary_report = Some(value),
            Err(message) => errors.push(GateError {
                code: "binary_violation".to_owned(),
                message,
            }),
        }
    }
    emit_report(
        &args,
        self_report.as_ref(),
        scenario_report.as_ref(),
        policy_report.as_ref(),
        markdown_report.as_ref(),
        binary_report.as_ref(),
        &errors,
    );
    if errors.is_empty() {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}

/// Emits one JSON report and mirrors failures to stderr for interactive CLI users.
fn emit_report(
    args: &CliArgs,
    self_test: Option<&alloc_probe::SelfTestReport>,
    scenario: Option<&ScenarioReport>,
    policy: Option<&PolicyReport>,
    markdown: Option<&MarkdownReport>,
    binary: Option<&BinaryReport>,
    errors: &[GateError],
) {
    if args.json || errors.is_empty() {
        println!(
            "{}",
            report::serialize_report(
                args.gate, self_test, scenario, policy, markdown, binary, errors
            )
        );
    }
    for error in errors {
        eprintln!("GATE FAILURE [{}]: {}", error.code, error.message);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Rejects unknown profile values before any selected check is dispatched.
    #[test]
    fn unknown_profile_value_fails_closed() {
        let args = ["--check-policy", "--profile", "foo"]
            .into_iter()
            .map(str::to_owned);
        assert!(parse_args(args).is_err());
    }

    /// Requires the built distribution flag to name a Markdown docs check.
    #[test]
    fn require_dist_needs_markdown_selection() {
        let args = ["--require-dist"].into_iter().map(str::to_owned);
        assert!(parse_args(args).is_err());
    }

    /// Verifies argument value errors include the flag that needs a value.
    #[test]
    fn missing_flag_value_is_explicit() {
        assert!(
            next_arg(&mut core::iter::empty(), "--binary")
                .unwrap_err()
                .contains("--binary")
        );
    }
}
