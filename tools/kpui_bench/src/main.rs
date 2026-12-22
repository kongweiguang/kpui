// @author kongweiguang

//! Standalone CLI for benchmarks, allocation probes, workspace policy checks, bilingual docs routing, and PE binary-size budget verification.

#![allow(
    clippy::print_stdout,
    clippy::print_stderr,
    reason = "CLI benchmark & policy gate binary"
)]

mod alloc_probe;
mod markdown_gate;
mod pe_binary;
mod policy;

use alloc_probe::{
    CountingAlloc, MAX_DESKTOP_GPU_BINARY_BYTES, ScenarioReport, SelfTestReport,
    run_named_scenario, run_self_test,
};
use markdown_gate::{MarkdownReport, verify_markdown_docs};
use pe_binary::{BinaryReport, inspect_binary_file};
use policy::{PolicyReport, check_workspace_policy};
use std::path::{Path, PathBuf};
use std::process::ExitCode;

#[global_allocator]
static GLOBAL_ALLOC: CountingAlloc = CountingAlloc::new();

#[derive(Debug, Default)]
struct CliArgs {
    self_test: bool,
    check_policy: bool,
    gate: bool,
    scenario: Option<String>,
    workspace_dir: Option<PathBuf>,
    verify_markdown: Option<PathBuf>,
    binary_path: Option<PathBuf>,
    max_bytes: u64,
    json: bool,
    help: bool,
}

fn parse_cli_args() -> Result<CliArgs, String> {
    let mut out = CliArgs {
        max_bytes: MAX_DESKTOP_GPU_BINARY_BYTES,
        ..CliArgs::default()
    };
    let mut iter = std::env::args().skip(1);
    while let Some(arg) = iter.next() {
        match arg.as_str() {
            "--self-test" => out.self_test = true,
            "--check-policy" => out.check_policy = true,
            "--gate" => out.gate = true,
            "--json" => out.json = true,
            "--help" | "-h" => out.help = true,
            "--scenario" => {
                let name = iter
                    .next()
                    .ok_or_else(|| "--scenario requires a scenario name".to_owned())?;
                out.scenario = Some(name);
            }
            "--workspace" => {
                let dir = iter
                    .next()
                    .ok_or_else(|| "--workspace requires a directory path".to_owned())?;
                out.workspace_dir = Some(PathBuf::from(dir));
            }
            "--verify-markdown" => {
                let dir = iter
                    .next()
                    .ok_or_else(|| "--verify-markdown requires a docs directory path".to_owned())?;
                out.verify_markdown = Some(PathBuf::from(dir));
            }
            "--binary" => {
                let path = iter
                    .next()
                    .ok_or_else(|| "--binary requires an executable file path".to_owned())?;
                out.binary_path = Some(PathBuf::from(path));
            }
            "--max-bytes" => {
                let raw = iter
                    .next()
                    .ok_or_else(|| "--max-bytes requires an integer byte cap".to_owned())?;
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
    if !out.help
        && !out.self_test
        && !out.check_policy
        && out.scenario.is_none()
        && out.verify_markdown.is_none()
        && out.binary_path.is_none()
    {
        return Err(
            "no gate selected; specify one or more of --gate, --self-test, --check-policy, --scenario <name>, --verify-markdown <dir>, --binary <path>"
                .to_owned(),
        );
    }
    Ok(out)
}

fn default_workspace_root() -> PathBuf {
    let manifest_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    manifest_dir
        .parent()
        .and_then(|p| p.parent())
        .map_or(manifest_dir.clone(), Path::to_path_buf)
}

fn main() -> ExitCode {
    let args = match parse_cli_args() {
        Ok(a) => a,
        Err(err) => {
            eprintln!("kpui_bench argument error: {err}");
            return ExitCode::FAILURE;
        }
    };
    if args.help {
        println!(
            "Usage: kpui_bench [--gate] [--self-test] [--check-policy] [--scenario <name>] [--workspace <dir>] [--verify-markdown <dir>] [--binary <exe>] [--max-bytes <n>] [--json]"
        );
        return ExitCode::SUCCESS;
    }

    let mut errors = Vec::new();
    let mut self_report: Option<SelfTestReport> = None;
    let mut scenario_report: Option<ScenarioReport> = None;
    let mut policy_report: Option<PolicyReport> = None;
    let mut md_report: Option<MarkdownReport> = None;
    let mut bin_report: Option<BinaryReport> = None;

    if args.self_test {
        match run_self_test(&GLOBAL_ALLOC) {
            Ok(r) => self_report = Some(r),
            Err(e) => errors.push(e),
        }
    }
    if let Some(ref scen_name) = args.scenario {
        match run_named_scenario(scen_name, &GLOBAL_ALLOC) {
            Ok(r) => scenario_report = Some(r),
            Err(e) => errors.push(e),
        }
    }
    if args.check_policy {
        let root = args
            .workspace_dir
            .clone()
            .unwrap_or_else(default_workspace_root);
        match check_workspace_policy(&root) {
            Ok(r) => policy_report = Some(r),
            Err(es) => errors.extend(es),
        }
    }
    if let Some(ref md_dir) = args.verify_markdown {
        match verify_markdown_docs(md_dir) {
            Ok(r) => md_report = Some(r),
            Err(es) => errors.extend(es),
        }
    }
    if let Some(ref bin_path) = args.binary_path {
        match inspect_binary_file(bin_path, args.max_bytes) {
            Ok(r) => bin_report = Some(r),
            Err(e) => errors.push(e),
        }
    }

    emit_report(
        &args,
        self_report.as_ref(),
        scenario_report.as_ref(),
        policy_report.as_ref(),
        md_report.as_ref(),
        bin_report.as_ref(),
        &errors,
    );

    if errors.is_empty() {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}

fn emit_report(
    args: &CliArgs,
    self_rep: Option<&SelfTestReport>,
    scenario_rep: Option<&ScenarioReport>,
    policy_rep: Option<&PolicyReport>,
    md_rep: Option<&MarkdownReport>,
    bin_rep: Option<&BinaryReport>,
    errors: &[String],
) {
    let status = if errors.is_empty() { "ok" } else { "failed" };
    if args.json || errors.is_empty() {
        let mut parts = vec![
            format!("\"status\":\"{status}\""),
            format!("\"gate\":{}", args.gate),
            format!(
                "\"env\":{{\"os\":\"{}\",\"arch\":\"{}\"}}",
                std::env::consts::OS,
                std::env::consts::ARCH
            ),
        ];
        if let Some(s) = self_rep {
            parts.push(format!(
                "\"self_test\":{{\"ten_k_core_bytes\":{},\"million_row_index_bytes\":{},\"warmed_emit_alloc_bytes\":{},\"probed_spike_bytes\":{},\"deliberate_failure_caught\":{}}}",
                s.ten_k_core_bytes,
                s.million_row_index_bytes,
                s.warmed_emit_alloc_bytes,
                s.probed_spike_bytes,
                s.deliberate_failure_caught
            ));
        }
        if let Some(sc) = scenario_rep {
            parts.push(format!(
                "\"scenario\":{{\"name\":\"{}\",\"iterations\":{},\"steady_alloc_bytes\":{}}}",
                sc.name, sc.iterations, sc.steady_alloc_bytes
            ));
        }
        if let Some(p) = policy_rep {
            parts.push(format!(
                "\"policy\":{{\"rs_files\":{},\"max_rs_lines\":{},\"manifests\":{},\"family_manifests\":{}}}",
                p.rs_files_checked,
                p.max_rs_lines_seen,
                p.manifests_checked,
                p.family_manifests_checked
            ));
        }
        if let Some(m) = md_rep {
            parts.push(format!(
                "\"markdown\":{{\"routes_verified\":{},\"built_html_routes\":{},\"files_scanned\":{},\"rustdoc_compiled\":{},\"llms_txt_bytes\":{}}}",
                m.required_routes_verified,
                m.built_html_routes_verified,
                m.markdown_files_scanned,
                m.rustdoc_files_compiled,
                m.llms_txt_bytes
            ));
        }
        if let Some(b) = bin_rep {
            parts.push(format!(
                "\"binary\":{{\"file_bytes\":{},\"max_bytes\":{},\"sections\":{},\"text_bytes\":{},\"rdata_bytes\":{},\"pdata_bytes\":{},\"data_bytes\":{}}}",
                b.file_bytes,
                b.max_bytes,
                b.section_count,
                b.text_bytes,
                b.rdata_bytes,
                b.pdata_bytes,
                b.data_bytes
            ));
        }
        parts.push(format!("\"error_count\":{}", errors.len()));
        println!("{{{}}}", parts.join(","));
    }
    if !errors.is_empty() {
        for err in errors {
            eprintln!("GATE FAILURE: {err}");
        }
    }
}
