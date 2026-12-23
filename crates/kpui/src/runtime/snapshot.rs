// @author kongweiguang

//! Authoritative checkpoints and derived-state invalidation seams for independent oracles.

use kpui_kernel::StoreState;

use super::{AppRuntime, RuntimeError};
use crate::{Application, host::RuntimeHost};

impl<A: Application, H: RuntimeHost> AppRuntime<A, H> {
    /// Captures the registry's currently committed application state.
    pub fn checkpoint_authoritative(
        &self,
    ) -> Result<<A::State as StoreState>::Checkpoint, RuntimeError> {
        self.state().map(StoreState::checkpoint)
    }

    /// Reconstructs an isolated state value from a checkpoint without mutating the live runtime.
    #[must_use]
    pub fn reconstruct_read_only(
        &self,
        checkpoint: &<A::State as StoreState>::Checkpoint,
    ) -> A::State {
        A::State::reconstruct(checkpoint)
    }

    /// Marks layout, scene, and signal-to-quad offsets stale while retaining the last frame snapshot.
    pub fn invalidate_derived_state(&mut self) {
        self.bindings.set_derived_valid(false);
    }

    /// Drops cached layout data and rebuilds derived frame state without presenting it.
    pub fn recompute_derived_state(&mut self) -> Result<(), RuntimeError> {
        let result = (|| {
            self.phases.begin_dispatch()?;
            self.phases.advance_to(kpui_kernel::Phase::Layout)?;
            self.frame_pipeline = super::FramePipeline::default();
            self.bindings.set_derived_valid(false);
            self.recompute_frame_plan()?;
            self.phases
                .advance_to(kpui_kernel::Phase::PaintAndSemantics)?;
            self.phases.advance_to(kpui_kernel::Phase::Effects)?;
            self.phases.advance_to(kpui_kernel::Phase::Idle)?;
            Ok(())
        })();
        if result.is_err() {
            self.restore_idle_phase();
        }
        result
    }
}
