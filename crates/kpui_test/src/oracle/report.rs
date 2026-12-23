// @author kongweiguang

//! Stable replay context and KUI015 report construction shared by all oracles.

use super::{DivergenceKind, DivergenceReport, OracleLabel};
use crate::host::TestHost;
use crate::runtime::TestApplication;
use kpui_renderer_cpu::ScalarRenderError;

/// Seed, step, event, and dirty-cause metadata captured once per oracle pass.
#[derive(Clone, Debug)]
pub(super) struct ReportContext {
    pub(super) seed: u64,
    pub(super) step: usize,
    pub(super) last_event: Option<String>,
    pub(super) dirty_cause: String,
}

/// Captures the exact last event that can explain a committed-state difference.
pub(super) fn context<A: TestApplication>(host: &TestHost<A>) -> ReportContext {
    let last_event = host.event_log().events().last().map(ToString::to_string);
    let dirty_cause = last_event.as_ref().map_or_else(
        || "initial committed frame".to_owned(),
        |event| event.clone(),
    );
    ReportContext {
        seed: host.event_log().seed(),
        step: host.event_log().events().len(),
        last_event,
        dirty_cause,
    }
}

/// Creates one complete KUI015 record with oracle label and canonical first path.
pub(super) fn divergence(
    oracle: OracleLabel,
    kind: DivergenceKind,
    path: impl Into<String>,
    context: &ReportContext,
    expected: impl Into<String>,
    actual: impl Into<String>,
) -> DivergenceReport {
    DivergenceReport {
        oracle,
        kind,
        path: path.into().into_boxed_str(),
        seed: context.seed,
        step: context.step,
        last_event: context.last_event.clone().map(String::into_boxed_str),
        dirty_cause: context.dirty_cause.clone().into_boxed_str(),
        expected: expected.into().into_boxed_str(),
        actual: actual.into().into_boxed_str(),
        scalar_render_error: None,
    }
}

/// Retains the exact strict scalar error in its KUI015 report.
pub(super) fn scalar_render_failure(
    context: &ReportContext,
    error: ScalarRenderError,
) -> DivergenceReport {
    let mut divergence = divergence(
        OracleLabel::Rendering,
        DivergenceKind::ScalarRender,
        "framebuffer/scalar-render",
        context,
        "successful declaration-order scalar rendering",
        format!("{error:?}"),
    );
    divergence.scalar_render_error = Some(error);
    divergence
}
