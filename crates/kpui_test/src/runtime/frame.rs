// @author kongweiguang

//! Live committed-frame projection and damage-limited scalar framebuffer replay.

use crate::config::{TestConfig, TestError};
use crate::runtime::InteractionState;
use kpui::runtime::{
    CommittedFrameInput, DerivedFrameSnapshot, FramePipeline, InteractionProjection,
};
use kpui::text::TextBackend;
use kpui_kernel::Kernel;
use kpui_renderer_cpu::{RgbaBuffer, ScalarReferenceResources, render_scalar_reference_detailed};
use kpui_style::{Palette, StyleTable};
use kpui_types::{NodeId, Point, Px, ScaleFactor, SignalId};
use std::collections::BTreeMap;

mod damage;
mod replay;

use damage::apply_declared_damage;

/// Owns the incremental pipeline inputs and the last committed derived and pixel snapshots.
pub(super) struct FrameState {
    pipeline: FramePipeline,
    styles: StyleTable,
    palette: Palette,
    signals: Vec<(SignalId, f32)>,
    ime_session_id: Option<u64>,
    ime_caret_offset: Option<Point<Px>>,
    snapshot: Option<DerivedFrameSnapshot>,
    framebuffer: Option<RgbaBuffer>,
    #[cfg(test)]
    skip_next_projection: bool,
    #[cfg(test)]
    stale_hit_test: Option<(Point<Px>, Option<NodeId>)>,
    #[cfg(test)]
    omit_old_damage_once: Option<NodeId>,
}

impl core::fmt::Debug for FrameState {
    fn fmt(&self, formatter: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        formatter
            .debug_struct("FrameState")
            .field("signal_count", &self.signals.len())
            .field("has_snapshot", &self.snapshot.is_some())
            .field("has_framebuffer", &self.framebuffer.is_some())
            .finish_non_exhaustive()
    }
}

impl Default for FrameState {
    fn default() -> Self {
        Self {
            pipeline: FramePipeline::default(),
            styles: StyleTable::new(),
            palette: Palette::dark_default(),
            signals: Vec::new(),
            ime_session_id: None,
            ime_caret_offset: None,
            snapshot: None,
            framebuffer: None,
            #[cfg(test)]
            skip_next_projection: false,
            #[cfg(test)]
            stale_hit_test: None,
            #[cfg(test)]
            omit_old_damage_once: None,
        }
    }
}

impl FrameState {
    /// Projects one committed kernel state and replays its declared damage into retained pixels.
    pub(super) fn project(
        &mut self,
        kernel: &Kernel,
        config: &TestConfig,
        interaction: &InteractionState,
        node_paths: &BTreeMap<String, NodeId>,
        text_backend: &dyn TextBackend,
    ) -> Result<(), TestError> {
        #[cfg(test)]
        if self.skip_next_projection {
            self.skip_next_projection = false;
            return Ok(());
        }

        let scopes = kernel.committed_scopes().collect::<Vec<_>>();
        self.sync_signals(kernel, &scopes);
        let scale = ScaleFactor::new(f64::from(config.scale_factor()))
            .map_err(|_| TestError::ProjectionFailed)?;
        let projection = self.interaction_projection(interaction, node_paths);
        let input = CommittedFrameInput::new(
            kernel,
            &scopes,
            &self.styles,
            &self.palette,
            config.viewport(),
            scale,
        )
        .with_text_backend(Some(text_backend))
        .with_signals(&self.signals)
        .with_interaction(projection)
        .with_tile_columns(if scopes.len() <= 1 { 1 } else { 25 });
        let snapshot = self
            .pipeline
            .project_snapshot(&input)
            .map_err(|_| TestError::ProjectionFailed)?;
        let candidate = render_scalar_reference_detailed(
            snapshot.frame_plan(),
            &ScalarReferenceResources::new(),
        )
        .map_err(TestError::ScalarRender)?;
        let damage = snapshot.frame_plan().damage().to_vec();
        #[cfg(test)]
        let damage = if let Some(node) = self.omit_old_damage_once.take() {
            match snapshot
                .snapped_bounds()
                .iter()
                .find_map(|(id, rect)| (*id == node).then_some(*rect))
            {
                Some(bounds) => vec![kpui::scene::DamageRect::new(
                    bounds.origin.x.0,
                    bounds.origin.y.0,
                    bounds.origin.x.0.saturating_add(bounds.size.width.0),
                    bounds.origin.y.0.saturating_add(bounds.size.height.0),
                )],
                None => damage,
            }
        } else {
            damage
        };
        let next = apply_declared_damage(self.framebuffer.as_ref(), &candidate, &damage)?;
        self.snapshot = Some(snapshot);
        self.framebuffer = Some(next);
        Ok(())
    }

    /// Builds the exact live input from resolved interactions for cold projection.
    pub(super) fn input<'a>(
        &'a self,
        kernel: &'a Kernel,
        scopes: &'a [kpui_types::ScopeId],
        config: &'a TestConfig,
        scale: ScaleFactor,
        projection: InteractionProjection,
        text_backend: &'a dyn TextBackend,
    ) -> CommittedFrameInput<'a> {
        CommittedFrameInput::new(
            kernel,
            scopes,
            &self.styles,
            &self.palette,
            config.viewport(),
            scale,
        )
        .with_text_backend(Some(text_backend))
        .with_signals(&self.signals)
        .with_interaction(projection)
        .with_tile_columns(if scopes.len() <= 1 { 1 } else { 25 })
    }

    /// Returns the exact physical-node interaction state used by input construction.
    pub(super) fn interaction_projection(
        &self,
        interaction: &InteractionState,
        node_paths: &BTreeMap<String, NodeId>,
    ) -> InteractionProjection {
        InteractionProjection::default()
            .with_focused(resolve_path(interaction.focus(), node_paths))
            .with_hovered(resolve_path(interaction.hover(), node_paths))
            .with_active(
                interaction
                    .active()
                    .find_map(|path| resolve_path(Some(path), node_paths)),
            )
            .with_captured(resolve_path(interaction.capture(), node_paths))
            .with_ime_session_id(self.ime_session_id)
            .with_ime_caret_offset(self.ime_caret_offset)
    }

    /// Returns the shared style catalog used by the incremental pipeline.
    pub(super) const fn styles(&self) -> &StyleTable {
        &self.styles
    }

    /// Provides mutable access to the style catalog while initializing a test application.
    pub(super) fn styles_mut(&mut self) -> &mut StyleTable {
        &mut self.styles
    }

    /// Returns the live semantic palette used by both projection oracles.
    pub(super) const fn palette(&self) -> &Palette {
        &self.palette
    }

    /// Returns signal values in stable signal-handle order.
    pub(super) fn signals(&self) -> &[(SignalId, f32)] {
        &self.signals
    }

    /// Returns the last committed derived snapshot.
    pub(super) const fn snapshot(&self) -> Option<&DerivedFrameSnapshot> {
        self.snapshot.as_ref()
    }

    /// Returns the damage-applied retained software framebuffer.
    pub(super) const fn framebuffer(&self) -> Option<&RgbaBuffer> {
        self.framebuffer.as_ref()
    }

    /// Updates a signal and keeps the borrowed input slice in deterministic order.
    pub(super) fn set_signal(&mut self, signal: SignalId, value: f32) {
        if let Some((_, current)) = self.signals.iter_mut().find(|(id, _)| *id == signal) {
            *current = value;
        } else {
            self.signals.push((signal, value));
        }
        self.signals.sort_by_key(|(id, _)| id.raw());
    }

    /// Replaces the projected IME session and its optional caret-local offset.
    pub(super) fn set_ime_session(
        &mut self,
        session_id: Option<u64>,
        caret_offset: Option<Point<Px>>,
    ) {
        self.ime_session_id = session_id;
        self.ime_caret_offset = caret_offset;
    }

    /// Returns the cached hit result at an injected stale point, or the retained snapshot result.
    pub(super) fn hit_test(&self, point: Point<Px>) -> Option<NodeId> {
        #[cfg(test)]
        if let Some((stale_point, result)) = self.stale_hit_test
            && stale_point == point
        {
            return result;
        }
        self.snapshot.as_ref()?.hit_test(point)
    }

    /// Returns the point where a test-only stale hit result must be compared.
    #[cfg(test)]
    pub(super) const fn stale_hit_test_point(&self) -> Option<Point<Px>> {
        match self.stale_hit_test {
            Some((point, _)) => Some(point),
            None => None,
        }
    }

    /// Defers one projection to retain stale layout, scene, and IME results.
    #[cfg(test)]
    pub(super) fn skip_next_projection(&mut self) {
        self.skip_next_projection = true;
    }

    /// Replaces one retained hit-index answer while preserving freshly projected layout and paint.
    #[cfg(test)]
    pub(super) fn inject_stale_hit_test(&mut self, point: Point<Px>, result: Option<NodeId>) {
        self.stale_hit_test = Some((point, result));
    }

    /// Omits the old bounds for one node when applying the next frame's declared damage.
    #[cfg(test)]
    pub(super) fn omit_old_damage_once(&mut self, node: NodeId) {
        self.omit_old_damage_once = Some(node);
    }

    /// Ensures every committed prop binding has an initial deterministic signal value.
    fn sync_signals(&mut self, kernel: &Kernel, scopes: &[kpui_types::ScopeId]) {
        for scope in scopes {
            if let Some(bindings) = kernel.committed_scope_prop_bindings(*scope) {
                for binding in bindings {
                    if !self
                        .signals
                        .iter()
                        .any(|(signal, _)| *signal == binding.signal)
                    {
                        self.signals.push((binding.signal, 0.0));
                    }
                }
            }
        }
        self.signals.sort_by_key(|(id, _)| id.raw());
    }
}

/// Creates a node projection from canonical interaction ownership paths.
fn resolve_path(path: Option<&str>, paths: &BTreeMap<String, NodeId>) -> Option<NodeId> {
    path.and_then(|path| paths.get(path).copied())
}
