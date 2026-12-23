// @author kongweiguang
#![deny(unsafe_code)]

//! Stable benchmark JSON serialization and the 13-field reproduction metadata contract.

use crate::alloc_probe::SelfTestReport;
use crate::markdown_gate::MarkdownReport;
use crate::pe_binary::BinaryReport;
use crate::policy::PolicyReport;
use crate::scenarios::ScenarioReport;
use std::fmt::Write as _;
use std::path::PathBuf;
use std::process::Command;

/// One failed gate with a stable machine-readable code and human-readable detail.
#[derive(Clone, Debug)]
pub(crate) struct GateError {
    pub(crate) code: String,
    pub(crate) message: String,
}

/// Emits a complete deterministic JSON object for successful and failed gate runs.
pub(crate) fn serialize_report(
    gate: bool,
    self_test: Option<&SelfTestReport>,
    scenario: Option<&ScenarioReport>,
    policy: Option<&PolicyReport>,
    markdown: Option<&MarkdownReport>,
    binary: Option<&BinaryReport>,
    errors: &[GateError],
) -> String {
    let mut out = String::with_capacity(2048);
    let status = if errors.is_empty() { "ok" } else { "failed" };
    let _ = write!(
        out,
        "{{\"status\":\"{status}\",\"gate\":{gate},\"env\":{{\"os\":"
    );
    push_json_string(&mut out, std::env::consts::OS);
    out.push_str(",\"arch\":");
    push_json_string(&mut out, std::env::consts::ARCH);
    out.push_str("},\"metadata\":");
    push_metadata(&mut out, self_test, scenario);
    push_optional_sections(&mut out, self_test, scenario, policy, markdown, binary);
    push_errors(&mut out, errors);
    out
}

/// Appends each selected gate result in stable schema order.
fn push_optional_sections(
    out: &mut String,
    self_test: Option<&SelfTestReport>,
    scenario: Option<&ScenarioReport>,
    policy: Option<&PolicyReport>,
    markdown: Option<&MarkdownReport>,
    binary: Option<&BinaryReport>,
) {
    if let Some(value) = self_test {
        push_self_test(out, value);
    }
    if let Some(value) = scenario {
        push_scenario(out, value);
    }
    if let Some(value) = policy {
        let _ = write!(
            out,
            ",\"policy\":{{\"profile\":{},\"rs_files\":{},\"max_rs_lines\":{},\"manifests\":{},\"family_manifests\":{}}}",
            json_string(value.profile.as_str()),
            value.rs_files_checked,
            value.max_rs_lines_seen,
            value.manifests_checked,
            value.family_manifests_checked
        );
    }
    if let Some(value) = markdown {
        let _ = write!(
            out,
            ",\"markdown\":{{\"routes_verified\":{},\"built_html_routes\":{},\"files_scanned\":{},\"rustdoc_compiled\":{},\"skill_files_verified\":{}}}",
            value.required_routes_verified,
            value.built_html_routes_verified,
            value.markdown_files_scanned,
            value.rustdoc_files_compiled,
            value.skill_files_verified
        );
    }
    if let Some(value) = binary {
        let _ = write!(
            out,
            ",\"binary\":{{\"file_bytes\":{},\"max_bytes\":{},\"sections\":{},\"text_bytes\":{},\"rdata_bytes\":{},\"pdata_bytes\":{},\"data_bytes\":{}}}",
            value.file_bytes,
            value.max_bytes,
            value.section_count,
            value.text_bytes,
            value.rdata_bytes,
            value.pdata_bytes,
            value.data_bytes
        );
    }
}

/// Appends the self-test's exact budget partition and allocation probes.
fn push_self_test(out: &mut String, value: &SelfTestReport) {
    let _ = write!(
        out,
        ",\"self_test\":{{\"ten_k_core_bytes\":{},\"million_row_index_bytes\":{},\"warmed_emit_alloc_bytes\":{},\"probed_spike_bytes\":{},\"deliberate_failure_caught\":{},\"structural_budget_bytes\":{},\"text_cache_budget_bytes\":{},\"scratch_budget_bytes\":{}}}",
        value.ten_k_core_bytes,
        value.million_row_index_bytes,
        value.warmed_emit_alloc_bytes,
        value.probed_spike_bytes,
        value.deliberate_failure_caught,
        value.structural_budget_bytes,
        value.text_cache_budget_bytes,
        value.scratch_budget_bytes
    );
}

/// Appends a scenario's timing distribution and window allocation measurements.
fn push_scenario(out: &mut String, value: &ScenarioReport) {
    let _ = write!(
        out,
        ",\"scenario\":{{\"name\":{},\"iterations\":{},\"warmup_frames\":{},\"sample_count\":{},\"alloc_count\":{},\"steady_alloc_bytes\":{},\"committed_heap_bytes\":{},\"peak_staging_bytes\":{},\"percentiles_us\":",
        json_string(&value.name),
        value.iterations,
        value.warmup_frames,
        value.sample_count,
        value.alloc_count,
        value.steady_alloc_bytes,
        value.committed_heap_bytes,
        value.peak_staging_bytes
    );
    if let Some(quantiles) = value.percentiles_us {
        let _ = write!(
            out,
            "{{\"p50\":{},\"p95\":{},\"p99\":{},\"p99_9\":{}}}",
            safe_float(quantiles.p50),
            safe_float(quantiles.p95),
            safe_float(quantiles.p99),
            safe_float(quantiles.p999)
        );
    } else {
        out.push_str("null");
    }
    out.push_str(",\"structural_bytes\":");
    let _ = write!(out, "{}", value.committed_heap_bytes);
    out.push_str(",\"total_heap_bytes\":");
    let text_bytes = value.text_heap_bytes.unwrap_or(0);
    let total_heap_bytes = value.committed_heap_bytes + text_bytes + value.peak_staging_bytes;
    let _ = write!(out, "{total_heap_bytes}");
    if value.text_heap_bytes.is_some() {
        let _ = write!(out, ",\"scratch_bytes\":{}", value.peak_staging_bytes);
        if let Some(peak_bytes) = value.peak_live_bytes {
            let _ = write!(out, ",\"total_live_peak_bytes\":{peak_bytes}");
        }
    }
    if let Some(text_bytes) = value.text_heap_bytes {
        let _ = write!(out, ",\"text_heap_bytes\":{text_bytes}");
    }
    if let Some(pool_bytes) = value.committed_pool_bytes {
        let _ = write!(out, ",\"committed_pool_bytes\":{pool_bytes}");
    }
    if let Some(peak_bytes) = value.peak_live_bytes {
        let _ = write!(out, ",\"peak_live_bytes\":{peak_bytes}");
    }
    if let Some(notes) = value.measurement_notes.as_deref() {
        out.push_str(",\"measurement_notes\":");
        push_json_string(out, notes);
    }
    out.push('}');
}
fn push_errors(out: &mut String, errors: &[GateError]) {
    out.push_str(",\"errors\":[");
    for (index, error) in errors.iter().enumerate() {
        if index > 0 {
            out.push(',');
        }
        out.push_str("{\"code\":");
        push_json_string(out, &error.code);
        out.push_str(",\"message\":");
        push_json_string(out, &error.message);
        out.push('}');
    }
    let _ = write!(out, "],\"error_count\":{}}}", errors.len());
}

/// Produces a compact JSON failure for errors found before CLI dispatch begins.
pub(crate) fn serialize_argument_error(message: &str) -> String {
    let error = GateError {
        code: "argument_error".to_owned(),
        message: message.to_owned(),
    };
    serialize_report(false, None, None, None, None, None, &[error])
}

/// Builds the fixed metadata schema and uses explicit unavailable labels for unqueried hardware.
fn push_metadata(
    out: &mut String,
    self_test: Option<&SelfTestReport>,
    scenario: Option<&ScenarioReport>,
) {
    let metadata = Metadata::collect(self_test, scenario);
    out.push('{');
    push_string_field(out, "git_revision", &metadata.git_revision, false);
    push_string_field(out, "rustc_version", &metadata.rustc_version, true);
    push_string_field(out, "cargo_profile", &metadata.cargo_profile, true);
    push_string_field(out, "enabled_features", &metadata.enabled_features, true);
    push_string_field(out, "os_build", &metadata.os_build, true);
    push_string_field(
        out,
        "cpu_and_gpu_adapter",
        &metadata.cpu_and_gpu_adapter,
        true,
    );
    push_string_field(out, "power_profile", &metadata.power_profile, true);
    push_string_field(
        out,
        "viewport_px_and_scale",
        &metadata.viewport_px_and_scale,
        true,
    );
    push_string_field(
        out,
        "dataset_id_and_seed",
        &metadata.dataset_id_and_seed,
        true,
    );
    let _ = write!(
        out,
        ",\"warmup_frames\":{},\"sample_count\":{}",
        metadata.warmup_frames, metadata.sample_count
    );
    push_string_field(out, "percentile_method", &metadata.percentile_method, true);
    push_string_field(
        out,
        "measurement_boundary",
        &metadata.measurement_boundary,
        true,
    );
    out.push('}');
}

/// Reproduction metadata is collected once per report so all gate sections share one snapshot.
struct Metadata {
    git_revision: String,
    rustc_version: String,
    cargo_profile: String,
    enabled_features: String,
    os_build: String,
    cpu_and_gpu_adapter: String,
    power_profile: String,
    viewport_px_and_scale: String,
    dataset_id_and_seed: String,
    warmup_frames: usize,
    sample_count: usize,
    percentile_method: String,
    measurement_boundary: String,
}

impl Metadata {
    /// Collects reproducible process details and records explicit labels where hardware probes are unavailable.
    fn collect(self_test: Option<&SelfTestReport>, scenario: Option<&ScenarioReport>) -> Self {
        let cpu =
            std::env::var("PROCESSOR_IDENTIFIER").unwrap_or_else(|_| "unavailable".to_owned());
        let measurement = scenario.map(|value| (
            value.warmup_frames,
            value.sample_count,
            value.measurement_boundary.clone(),
        )).or_else(|| self_test.map(|_| (
            crate::scenarios::WARMUP_FRAMES,
            crate::scenarios::SAMPLE_COUNT,
            "SlotWriter emit -> finish_into -> Kernel::reconcile -> previous committed chunk retire/reclaim".to_owned(),
        )));
        let (warmup_frames, sample_count, measurement_boundary) = measurement.map_or(
            (0, 0, "not measured by this gate".to_owned()),
            |(warmup, count, boundary)| (warmup, count, boundary),
        );
        Self {
            git_revision: command_output("git", &["rev-parse", "HEAD"], &workspace_root())
                .unwrap_or_else(|| "unavailable".to_owned()),
            rustc_version: command_output("rustc", &["--version"], &workspace_root())
                .unwrap_or_else(|| "unavailable".to_owned()),
            cargo_profile: option_env!("PROFILE")
                .map(str::to_owned)
                .unwrap_or_else(|| {
                    if cfg!(debug_assertions) {
                        "debug"
                    } else {
                        "release"
                    }
                    .to_owned()
                }),
            enabled_features: "[]".to_owned(),
            os_build: collect_os_build(),
            cpu_and_gpu_adapter: format!("CPU={cpu}; GPU=not queried (headless); WARP=not queried"),
            power_profile: "not queried".to_owned(),
            viewport_px_and_scale: "1440x900 px @ 1.25x".to_owned(),
            dataset_id_and_seed: if scenario.is_some_and(|value| value.name == "stress_10k_240hz") {
                "kpui-stress-10k-250x40; seed=0".to_owned()
            } else {
                "kpui-bench-wp02-baseline; seed=0".to_owned()
            },
            warmup_frames,
            sample_count,
            percentile_method: "nearest-rank: ceil(p*N)-1".to_owned(),
            measurement_boundary,
        }
    }
}

/// Collects an OS build label using a direct environment override or a platform-native version command.
fn collect_os_build() -> String {
    if let Ok(build) = std::env::var("OS_BUILD") {
        return format!("{}; build={build}", std::env::consts::OS);
    }
    #[cfg(windows)]
    let version = command_output("cmd", &["/C", "ver"], &workspace_root());
    #[cfg(not(windows))]
    let version = command_output("uname", &["-sr"], &workspace_root());
    format!(
        "{}; build={}",
        std::env::consts::OS,
        version.unwrap_or_else(|| "unavailable".to_owned())
    )
}

/// Returns the repository root used for metadata subprocesses.
fn workspace_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(|path| path.parent())
        .map_or_else(|| PathBuf::from(env!("CARGO_MANIFEST_DIR")), PathBuf::from)
}

/// Runs one metadata command without invoking a shell and trims its single-line output.
fn command_output(program: &str, args: &[&str], directory: &std::path::Path) -> Option<String> {
    let output = Command::new(program)
        .args(args)
        .current_dir(directory)
        .output()
        .ok()?;
    output
        .status
        .success()
        .then(|| String::from_utf8_lossy(&output.stdout).trim().to_owned())
}

/// Writes a string-valued metadata property with a stable comma separator.
fn push_string_field(out: &mut String, key: &str, value: &str, comma: bool) {
    if comma {
        out.push(',');
    }
    push_json_string(out, key);
    out.push(':');
    push_json_string(out, value);
}

/// Returns a JSON string literal with every control character escaped.
fn json_string(value: &str) -> String {
    let mut out = String::with_capacity(value.len() + 2);
    push_json_string(&mut out, value);
    out
}

/// Appends a JSON string while preserving UTF-8 and escaping all syntax-sensitive characters.
fn push_json_string(out: &mut String, value: &str) {
    out.push('"');
    for ch in value.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\u{08}' => out.push_str("\\b"),
            '\u{0c}' => out.push_str("\\f"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            ch if ch <= '\u{1f}' => {
                let _ = write!(out, "\\u{:04x}", ch as u32);
            }
            other => out.push(other),
        }
    }
    out.push('"');
}

/// Converts only finite values to JSON numbers so `NaN` and infinity cannot invalidate a report.
fn safe_float(value: f64) -> String {
    if value.is_finite() {
        value.to_string()
    } else {
        "null".to_owned()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Confirms reproduction reports keep the complete thirteen-key metadata schema.
    #[test]
    fn report_contains_all_required_reproduction_metadata_fields() {
        let report = serialize_report(false, None, None, None, None, None, &[]);
        for key in [
            "git_revision",
            "rustc_version",
            "cargo_profile",
            "enabled_features",
            "os_build",
            "cpu_and_gpu_adapter",
            "power_profile",
            "viewport_px_and_scale",
            "dataset_id_and_seed",
            "warmup_frames",
            "sample_count",
            "percentile_method",
            "measurement_boundary",
        ] {
            assert!(report.contains(&format!("\"{key}\":")));
        }
    }

    /// Verifies string escaping and non-finite float handling remain valid JSON token forms.
    #[test]
    fn json_primitives_escape_controls_and_reject_non_finite_numbers() {
        assert_eq!(json_string("a\n\"b\\c"), "\"a\\n\\\"b\\\\c\"");
        assert_eq!(safe_float(f64::NAN), "null");
        assert_eq!(safe_float(f64::INFINITY), "null");
        assert_eq!(safe_float(1.25), "1.25");
    }
}
