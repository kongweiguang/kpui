// @author kongweiguang

//! Checked per-scope layout execution and retained frame-plan construction.

use kpui_scene::{DamageRect, FramePlan, PrimitiveRange, QuadInstance, RenderOp};
use kpui_types::{Color, DevicePx, DirtyFlags, Px, Revision, Size};

use super::{AppRuntime, FrameMetrics, RuntimeError};
use crate::{Application, host::RuntimeHost};

/// Emits all scopes and keeps the previously presented frame if derived publication or present fails.
pub(super) fn rebuild_frame<A: Application, H: RuntimeHost>(
    runtime: &mut AppRuntime<A, H>,
) -> Result<&FramePlan, RuntimeError> {
    let previous_frame = runtime.frame_plan.clone();
    let previous_metrics = runtime.metrics;
    let mut derived_started = false;
    let mut presented = false;
    let result = (|| {
        runtime.phases.begin_dispatch()?;
        runtime.phases.advance_to(kpui_kernel::Phase::Emit)?;
        runtime.emit_all_scopes()?;
        runtime.phases.advance_to(kpui_kernel::Phase::Layout)?;
        derived_started = true;
        runtime.recompute_frame_plan()?;
        runtime
            .phases
            .advance_to(kpui_kernel::Phase::PaintAndSemantics)?;
        runtime.host.present(&runtime.frame_plan)?;
        presented = true;
        runtime.phases.advance_to(kpui_kernel::Phase::Effects)?;
        runtime.phases.advance_to(kpui_kernel::Phase::Idle)?;
        runtime.frame_index = runtime.frame_index.saturating_add(1);
        runtime.metrics.frame_index = runtime.frame_index;
        Ok(())
    })();
    if result.is_err() {
        if derived_started && !presented {
            runtime.frame_plan = previous_frame;
            runtime.metrics = previous_metrics;
            runtime.bindings.set_derived_valid(false);
        }
        runtime.restore_idle_phase();
    }
    result.map(|()| &runtime.frame_plan)
}

impl<A: Application, H: RuntimeHost> AppRuntime<A, H> {
    /// Rebuilds the sparse production scene from committed kernel state and checked node targets.
    pub(super) fn recompute_frame_plan(&mut self) -> Result<(), RuntimeError> {
        let signals = self.signals.snapshot();
        let revision = self.frame_plan.revision().next();
        let input = super::CommittedFrameInput::new(
            &self.kernel,
            &self.scopes,
            &self.styles,
            &self.palette,
            self.host.viewport(),
            self.host.scale_factor(),
        )
        .with_text_backend(self.host.text_backend())
        .with_signals(&signals)
        .with_tile_columns(self.scope_grid_columns)
        .with_frame_revision(revision);
        let frame_plan = self.frame_pipeline.project_frame_plan(&input)?;
        self.bindings.rebind(
            &self.kernel,
            self.frame_pipeline.presentation_targets(),
            self.frame_pipeline.primitive_spans(),
            &self.frame_pipeline,
            &frame_plan,
            frame_plan.revision().get(),
        )?;
        self.frame_plan = frame_plan;
        self.metrics = FrameMetrics {
            scopes: self.scopes.len(),
            slots: self.kernel.live_slot_count(),
            quads: self.frame_plan.quads().len(),
            presentation_updates: 0,
            last_dirty_flags: DirtyFlags::MEASURE
                | DirtyFlags::PLACE
                | DirtyFlags::PAINT
                | DirtyFlags::DAMAGE,
            frame_index: self.frame_index,
        };
        Ok(())
    }
}

/// Assembles a full-viewport compatibility frame with a deterministic source revision.
pub(super) fn make_frame_plan(
    quads: Vec<QuadInstance>,
    viewport: Size<Px>,
    scale: kpui_types::ScaleFactor,
    clear_color: Color,
    revision: Revision,
) -> Result<FramePlan, RuntimeError> {
    let width = scale
        .snap_edge(viewport.width.0 as f64)
        .map_err(|_| RuntimeError::InvalidBinding)?
        .0;
    let height = scale
        .snap_edge(viewport.height.0 as f64)
        .map_err(|_| RuntimeError::InvalidBinding)?
        .0;
    let mut ops = Vec::with_capacity(1);
    if !quads.is_empty() {
        let count = u32::try_from(quads.len()).map_err(|_| RuntimeError::InvalidBinding)?;
        ops.push(RenderOp::Draw(PrimitiveRange { start: 0, count }));
    }
    let damage = vec![DamageRect::new(0, 0, width, height)];
    Ok(FramePlan::new(
        Size::new(DevicePx(width), DevicePx(height)),
        clear_color,
        revision,
    )
    .with_quads(quads)
    .with_ops(ops)
    .with_damage(damage))
}

/// Builds one half-open integer rectangle around two physical quad bounds.
pub(super) fn bounds_damage(old: [f32; 4], new: [f32; 4]) -> DamageRect {
    let left = old[0].min(new[0]).floor() as i32;
    let top = old[1].min(new[1]).floor() as i32;
    let right = (old[0] + old[2]).max(new[0] + new[2]).ceil() as i32;
    let bottom = (old[1] + old[3]).max(new[1] + new[3]).ceil() as i32;
    DamageRect::new(left, top, right.max(left), bottom.max(top))
}

/// Converts one normalized animation scalar into a deterministic visible theme accent.
pub(super) fn animated_color(value: f32) -> Color {
    let phase = value.rem_euclid(1.0);
    let channel = (phase * 255.0).round() as u8;
    Color::from_rgba8_unpremultiplied(72, channel, 224_u8.saturating_sub(channel / 2), 255)
}
