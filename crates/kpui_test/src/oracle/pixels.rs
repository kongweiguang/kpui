// @author kongweiguang

//! Oracle 3 checks damaged retained pixels against strict declaration-order scalar rendering.

use super::derived;
use super::report::{self, ReportContext};
use super::{DivergenceKind, DivergenceReport, OracleLabel};
use crate::runtime::{TestApplication, TestRuntime};
use kpui_renderer_cpu::{RgbaBuffer, ScalarReferenceResources, render_scalar_reference_detailed};
use std::fmt::Write as _;

/// Renders a cold painter plan and compares it with the retained damaged framebuffer.
pub(super) fn compare<A: TestApplication>(
    runtime: &TestRuntime<A>,
    context: &ReportContext,
) -> Result<(), DivergenceReport> {
    let cold = derived::cold_snapshot(runtime, context)?;
    let expected =
        render_scalar_reference_detailed(cold.painter_plan(), &ScalarReferenceResources::new())
            .map_err(|error| report::scalar_render_failure(context, error))?;
    let actual = runtime.incremental_framebuffer().ok_or_else(|| {
        report::divergence(
            OracleLabel::Rendering,
            DivergenceKind::Pixel,
            "framebuffer",
            context,
            "retained incremental framebuffer",
            "no committed framebuffer",
        )
    })?;
    compare_buffers(context, &expected, actual)
}

/// Checks dimensions and every premultiplied channel with a one-LSB allowance.
fn compare_buffers(
    context: &ReportContext,
    expected: &RgbaBuffer,
    actual: &RgbaBuffer,
) -> Result<(), DivergenceReport> {
    if expected.width() != actual.width() || expected.height() != actual.height() {
        return Err(report::divergence(
            OracleLabel::Rendering,
            DivergenceKind::Pixel,
            "framebuffer/dimensions",
            context,
            format!("{}x{}", expected.width(), expected.height()),
            format!("{}x{}", actual.width(), actual.height()),
        ));
    }
    let width = expected.width() as usize;
    for (pixel_index, (expected_pixel, actual_pixel)) in expected
        .bytes()
        .chunks_exact(4)
        .zip(actual.bytes().chunks_exact(4))
        .enumerate()
    {
        if expected_pixel
            .iter()
            .zip(actual_pixel)
            .any(|(left, right)| left.abs_diff(*right) > 1)
        {
            let x = pixel_index % width;
            let y = pixel_index / width;
            let mut path = String::new();
            let _ = write!(path, "pixel:{x},{y}");
            return Err(report::divergence(
                OracleLabel::Rendering,
                DivergenceKind::Pixel,
                path,
                context,
                format!("{expected_pixel:?}"),
                format!("{actual_pixel:?}"),
            ));
        }
    }
    Ok(())
}

/// Exposes the same pixel comparator to focused in-module fault-injection cases.
#[cfg(test)]
pub(crate) fn compare_test_buffers<A: TestApplication>(
    host: &crate::host::TestHost<A>,
    expected: &RgbaBuffer,
    actual: &RgbaBuffer,
) -> Result<(), DivergenceReport> {
    compare_buffers(&report::context(host), expected, actual)
}
