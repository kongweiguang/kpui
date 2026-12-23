// @author kongweiguang

//! Cold-input access, runtime event updates, and retained frame inspection.

use crate::config::TestError;
use crate::runtime::{TestApplication, TestRuntime};
use kpui::runtime::{CommittedFrameInput, DerivedFrameSnapshot, InteractionProjection};
use kpui::text::TextBackend;
use kpui_renderer_cpu::RgbaBuffer;
use kpui_style::{Palette, StyleTable};
use kpui_types::{NodeId, Point, Px, ScaleFactor, SignalId};

impl<A: TestApplication> TestRuntime<A> {
    /// Updates canonical focus, capture, hover, viewport, signals, and IME input state.
    pub(in crate::runtime) fn update_runtime_inputs(&mut self, event: &crate::events::TestEvent) {
        self.update_interaction(event);
        match event {
            crate::events::TestEvent::Platform(platform_event) => {
                self.platform.push_event(platform_event.clone());
            }
            crate::events::TestEvent::CaptureChanged(path) => {
                self.interaction.set_capture(path.clone());
            }
            crate::events::TestEvent::ActiveChanged { path, active } => {
                self.interaction.set_active(path.clone(), *active);
            }
            crate::events::TestEvent::ViewportChanged(viewport) => {
                self.config = self.config.clone().with_viewport(*viewport);
            }
            crate::events::TestEvent::ScaleFactorChanged(scale_factor) => {
                self.config = self.config.clone().with_scale_factor(*scale_factor);
            }
            crate::events::TestEvent::SignalTick { signal, value } => {
                self.frame_state.set_signal(*signal, *value);
            }
            crate::events::TestEvent::ImeSessionChanged {
                session_id,
                caret_offset,
            } => self.frame_state.set_ime_session(*session_id, *caret_offset),
            _ => {}
        }
    }

    /// Builds the exact committed input used by an independent cold pipeline.
    pub(crate) fn committed_frame_input<'a>(
        &'a self,
        scopes: &'a [kpui_types::ScopeId],
        text_backend: &'a dyn TextBackend,
    ) -> Result<CommittedFrameInput<'a>, TestError> {
        let scale = ScaleFactor::new(f64::from(self.config.scale_factor()))
            .map_err(|_| TestError::ProjectionFailed)?;
        let projection = self.interaction_projection();
        Ok(self.frame_state.input(
            &self.kernel,
            scopes,
            &self.config,
            scale,
            projection,
            text_backend,
        ))
    }

    /// Resolves one persistent node identity to its current canonical logical path.
    pub(crate) fn path_for_node(&self, node: NodeId) -> Option<&str> {
        self.node_paths
            .iter()
            .find_map(|(path, candidate)| (*candidate == node).then_some(path.as_str()))
    }

    /// Returns the active frame style catalog.
    #[must_use]
    pub const fn styles(&self) -> &StyleTable {
        self.frame_state.styles()
    }

    /// Returns the active semantic color palette.
    #[must_use]
    pub const fn palette(&self) -> &Palette {
        self.frame_state.palette()
    }

    /// Returns current signal values in stable signal-handle order.
    #[must_use]
    pub fn signals(&self) -> &[(SignalId, f32)] {
        self.frame_state.signals()
    }

    /// Returns the retained live derived snapshot.
    #[must_use]
    pub const fn derived_snapshot(&self) -> Option<&DerivedFrameSnapshot> {
        self.frame_state.snapshot()
    }

    /// Returns the retained damage-applied software framebuffer.
    #[must_use]
    pub const fn incremental_framebuffer(&self) -> Option<&RgbaBuffer> {
        self.frame_state.framebuffer()
    }

    /// Returns interaction owners resolved to live persistent node identities.
    pub(crate) fn interaction_projection(&self) -> InteractionProjection {
        self.frame_state
            .interaction_projection(&self.interaction, &self.node_paths)
    }

    /// Returns the retained or injected hit-test result for one logical point.
    pub(crate) fn retained_hit_test(&self, point: Point<Px>) -> Option<NodeId> {
        self.frame_state.hit_test(point)
    }

    /// Returns the test-only point whose cached hit-test result is stale.
    #[cfg(test)]
    pub(crate) fn stale_hit_test_point(&self) -> Option<Point<Px>> {
        self.frame_state.stale_hit_test_point()
    }

    /// Defers one projection to inject stale derived state in the next committed frame.
    #[cfg(test)]
    pub(crate) fn skip_next_projection(&mut self) {
        self.frame_state.skip_next_projection();
    }

    /// Injects one stale hit-index answer at an exact logical point.
    #[cfg(test)]
    pub(crate) fn inject_stale_hit_test(&mut self, point: Point<Px>, result: Option<NodeId>) {
        self.frame_state.inject_stale_hit_test(point, result);
    }

    /// Omits a node's previous ink bounds from the next incremental damage replay.
    #[cfg(test)]
    pub(crate) fn omit_old_damage_once(&mut self, node: NodeId) {
        self.frame_state.omit_old_damage_once(node);
    }

    /// Clears interaction owners removed by the most recent keyed reconciliation.
    pub(in crate::runtime) fn normalize_interaction(&mut self) {
        if self
            .interaction
            .focus()
            .is_some_and(|path| !self.node_paths.contains_key(path))
        {
            self.interaction.set_focus(None);
        }
        if self
            .interaction
            .capture()
            .is_some_and(|path| !self.node_paths.contains_key(path))
        {
            self.interaction.set_capture(None);
        }
        if self
            .interaction
            .hover()
            .is_some_and(|path| !self.node_paths.contains_key(path))
        {
            self.interaction.set_hover(None);
        }
        let stale = self
            .interaction
            .active()
            .filter(|path| !self.node_paths.contains_key(*path))
            .map(str::to_owned)
            .collect::<Vec<_>>();
        for path in stale {
            self.interaction.set_active(path, false);
        }
    }

    /// Applies synthetic pointer and keyboard interaction transitions.
    fn update_interaction(&mut self, event: &crate::events::TestEvent) {
        match event {
            crate::events::TestEvent::PointerMoved { path } => {
                self.interaction.set_hover(path.clone());
            }
            crate::events::TestEvent::PointerButton { path, pressed, .. } => {
                self.interaction.set_hover(Some(path.clone()));
                self.interaction.set_active(path.clone(), *pressed);
                self.interaction.set_capture(pressed.then(|| path.clone()));
            }
            crate::events::TestEvent::FocusChanged(path) => {
                self.interaction.set_focus(path.clone());
            }
            _ => {}
        }
    }
}
