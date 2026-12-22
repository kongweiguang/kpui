// @author kongweiguang
#![deny(unsafe_code)]

//! Baseline ABI, core algorithm, and warmed emit/commit scenario checks.

use super::{ScenarioReport, internal_error};
use crate::abi::check_abi_invariants;
use crate::alloc_probe::CountingAlloc;
use crate::scenarios::warm_emit_commit;
use kpui_layout::{FlexItemSpec, solve_flex_water_filling};
use kpui_renderer_cpu::render_scalar_reference;
use kpui_scene::{FramePlan, PrimitiveRange, QuadInstance, RenderOp};
use kpui_types::{Color, DevicePx, Px, Revision, ScaleFactor, Size};

/// Runs the ABI and reference algorithm checks around the standard 60/1,000 warm workload.
pub(crate) fn run(allocator: &CountingAlloc) -> Result<ScenarioReport, super::ScenarioError> {
    check_abi_invariants().map_err(internal_error)?;
    verify_reference_algorithms().map_err(internal_error)?;
    warm_emit_commit::run_with_name(allocator, "contract_baseline")
}

/// Verifies shared-edge snapping, flex water filling, and scalar reference rendering.
fn verify_reference_algorithms() -> Result<(), String> {
    let scale = ScaleFactor::new(1.25).map_err(|error| error.to_string())?;
    let mut edges = Vec::new();
    scale
        .snap_partition_edges(Px(0.7), &[Px(0.5), Px(0.8)], &mut edges)
        .map_err(|error| error.to_string())?;
    if edges.as_slice() != [DevicePx(1), DevicePx(1), DevicePx(3)]
        || scale.snap_edge(-0.4) != Ok(DevicePx(0))
    {
        return Err("snap_partition_edges invariant failure".to_owned());
    }
    let items = [
        FlexItemSpec::new(0.0, 1.0, 40.0, f32::INFINITY),
        FlexItemSpec::new(0.0, 1.0, 0.0, 10.0),
        FlexItemSpec::new(0.0, 1.0, 0.0, f32::INFINITY),
    ];
    let mut sizes = Vec::new();
    solve_flex_water_filling(100.0, &items, &mut sizes).map_err(|error| error.to_string())?;
    if sizes != [45.0, 10.0, 45.0] {
        return Err(format!("water-filling mismatch: {sizes:?}"));
    }
    let plan = FramePlan::new(
        Size::new(DevicePx(8), DevicePx(8)),
        Color::BLACK,
        Revision(1),
    )
    .with_quads(vec![QuadInstance::solid_rect(
        [0.0, 0.0, 4.0, 4.0],
        Color::WHITE,
    )])
    .with_ops(vec![RenderOp::Draw(PrimitiveRange { start: 0, count: 1 })]);
    let image = render_scalar_reference(&plan).map_err(|error| error.to_string())?;
    if image.pixel(1, 1) != Some(Color::WHITE) || image.pixel(6, 6) != Some(Color::BLACK) {
        return Err("render_scalar_reference baseline verification failed".to_owned());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Confirms baseline reference checks execute without requiring a platform or GPU adapter.
    #[test]
    fn reference_algorithms_pass_on_headless_fixture() {
        assert_eq!(verify_reference_algorithms(), Ok(()));
    }
}
