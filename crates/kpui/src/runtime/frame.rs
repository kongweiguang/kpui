// @author kongweiguang

//! Checked per-scope layout execution and retained frame-plan construction.

use kpui_scene::{DamageRect, FramePlan, PrimitiveRange, QuadInstance, RenderOp};
use kpui_style::ThemeTokenId;
use kpui_types::{Color, DevicePx, DirtyFlags, Px, Revision, Size};

use super::{AppRuntime, FrameMetrics, RuntimeError};
use crate::{Application, host::RuntimeHost};

#[derive(Debug, Default)]
pub(super) struct LayoutEngineState {
    engine: kpui_layout::LayoutEngine,
}

/// Emits all scopes and completes the checked scheduler path for one regular frame.
pub(super) fn rebuild_frame<A: Application, H: RuntimeHost>(
    runtime: &mut AppRuntime<A, H>,
) -> Result<&FramePlan, RuntimeError> {
    let result = (|| {
        runtime.phases.begin_dispatch()?;
        runtime.phases.advance_to(kpui_kernel::Phase::Emit)?;
        runtime.emit_all_scopes()?;
        runtime.phases.advance_to(kpui_kernel::Phase::Layout)?;
        runtime.recompute_frame_plan()?;
        runtime
            .phases
            .advance_to(kpui_kernel::Phase::PaintAndSemantics)?;
        runtime.host.present(&runtime.frame_plan)?;
        runtime.phases.advance_to(kpui_kernel::Phase::Effects)?;
        runtime.phases.advance_to(kpui_kernel::Phase::Idle)?;
        runtime.frame_index = runtime.frame_index.saturating_add(1);
        runtime.metrics.frame_index = runtime.frame_index;
        Ok(())
    })();
    if result.is_err() {
        runtime.restore_idle_phase();
    }
    result.map(|()| &runtime.frame_plan)
}

impl<A: Application, H: RuntimeHost> AppRuntime<A, H> {
    /// Rebuilds shared per-scope layout and reapplies committed signal values to base quads.
    pub(super) fn recompute_frame_plan(&mut self) -> Result<(), RuntimeError> {
        let viewport = self.host.viewport();
        let scale = self.host.scale_factor();
        let text_backend = self.host.text_backend();
        let interaction = super::InteractionProjection::default();
        let projection = super::projection::ProjectionContext {
            kernel: &self.kernel,
            styles: &self.styles,
            palette: &self.palette,
            viewport,
            scale,
            text_backend,
            interaction: &interaction,
        };
        let mut quads = Vec::with_capacity(self.kernel.live_slot_count());
        let columns = if self.scopes.len() <= 1 { 1 } else { 25 };
        for scope_index in 0..self.scopes.len() {
            let scope = self.scopes[scope_index];
            let tile = super::projection::tile_geometry(viewport, scale, scope_index, columns)?;
            let first_quad = quads.len();
            super::projection::append_scope_projection(
                &mut self.layout.engine,
                scope,
                &projection,
                tile,
                &mut quads,
                None,
            )?;
            bind_scope_quads(&mut self.bindings, scope, first_quad, &quads);
        }
        let clear_color = self
            .palette
            .get(ThemeTokenId::BACKGROUND)
            .unwrap_or(Color::BLACK);
        let mut frame_plan = make_frame_plan(
            quads,
            viewport,
            scale,
            clear_color,
            self.frame_plan.revision().next(),
        )?;
        super::presentation::apply_runtime_signals_to_plan(
            &mut frame_plan,
            &self.bindings,
            &self.signals,
            super::presentation::SignalApplyMode::Rebuild,
            None,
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
        self.bindings.set_derived_valid(true);
        Ok(())
    }
}

/// Maps one scope's signal edges to newly appended quads and records immutable base geometry.
fn bind_scope_quads(
    bindings: &mut super::BindingIndex,
    scope: kpui_types::ScopeId,
    first_quad: usize,
    quads: &[QuadInstance],
) {
    for entry in bindings.entries_mut_for_scope(scope) {
        entry.quad_index = first_quad.saturating_add(entry.binding.target_slot as usize);
        if let Some(quad) = quads.get(entry.quad_index) {
            entry.base_bounds = quad.bounds;
        }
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
