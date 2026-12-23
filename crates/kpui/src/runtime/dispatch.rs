// @author kongweiguang

//! Typed reducer dispatch, action activation, and event-loop phase orchestration.

mod interaction;

#[cfg(test)]
#[path = "dispatch_tests.rs"]
mod tests;

use std::time::Instant;

use interaction::InteractionRuntime;
use kpui_kernel::{PendingTransaction, Phase, TransactionOutcome, TxBatch};
use kpui_platform::PlatformEvent;
use kpui_types::ScopeId;

use super::{AppRuntime, RuntimeError};
use crate::{Application, host::RuntimeHost};

impl<A: Application, H: RuntimeHost> AppRuntime<A, H> {
    /// Dispatches one typed message through a prepared logical transaction and scope journal.
    pub fn dispatch_message(
        &mut self,
        message: A::Message,
    ) -> Result<TransactionOutcome, RuntimeError> {
        let result = (|| {
            self.phases.begin_dispatch()?;
            self.phases.advance_to(Phase::Reduce)?;
            let mut batch = TxBatch::new();
            batch.push(self.domain, message);
            let pending = self
                .registry
                .prepare_transaction(batch)
                .map_err(RuntimeError::Reduce)?;
            self.commit_pending_transaction(pending)
        })();
        if result.is_err() {
            self.restore_idle_phase();
        }
        result
    }

    /// Dispatches a committed binding through the same cross-scope logical transaction.
    pub fn activate(
        &mut self,
        scope: ScopeId,
        slot_index: usize,
    ) -> Result<TransactionOutcome, RuntimeError> {
        let result = (|| {
            self.phases.begin_dispatch()?;
            self.phases.advance_to(Phase::Reduce)?;
            let pending = self
                .registry
                .prepare_committed_slot(&self.kernel, scope, slot_index, 0)
                .map_err(RuntimeError::Action)?;
            self.commit_pending_transaction(pending)
        })();
        if result.is_err() {
            self.restore_idle_phase();
        }
        result
    }

    /// Publishes candidates, domain state, and effects in logical-to-presentation order.
    fn commit_pending_transaction(
        &mut self,
        pending_transaction: PendingTransaction,
    ) -> Result<TransactionOutcome, RuntimeError> {
        let mut pending = Some(pending_transaction);
        let previous_frame = self.frame_plan.clone();
        let previous_metrics = self.metrics;
        let mut derived_started = false;
        let mut presented = false;
        let result = (|| {
            self.phases.advance_to(Phase::Commit)?;
            self.phases.advance_to(Phase::Emit)?;
            let Some(transaction) = pending.as_mut() else {
                return Err(RuntimeError::InvalidBinding);
            };
            self.emit_all_scopes_with_journal(transaction.journal_mut())?;
            let transaction = pending.take().ok_or(RuntimeError::InvalidBinding)?;
            let outcome = self
                .registry
                .commit_transaction(transaction)
                .map_err(RuntimeError::Reduce)?;
            self.pending_effects.extend_from_slice(outcome.effects());
            self.phases.advance_to(Phase::Layout)?;
            derived_started = true;
            self.recompute_frame_plan()?;
            self.phases.advance_to(Phase::PaintAndSemantics)?;
            self.host.present(&self.frame_plan)?;
            presented = true;
            self.phases.advance_to(Phase::Effects)?;
            self.phases.advance_to(Phase::Idle)?;
            self.frame_index = self.frame_index.saturating_add(1);
            self.metrics.frame_index = self.frame_index;
            let effects = core::mem::take(&mut self.pending_effects);
            Ok(outcome.with_effects(effects))
        })();
        if let Some(transaction) = pending.take() {
            self.registry.rollback_transaction(transaction);
        }
        if result.is_err() {
            if derived_started && !presented {
                self.frame_plan = previous_frame;
                self.metrics = previous_metrics;
                self.bindings.set_derived_valid(false);
            }
            self.restore_idle_phase();
        }
        result
    }

    /// Emits all mounted scopes through one bounded journal and one candidate batch.
    pub(super) fn emit_all_scopes(&mut self) -> Result<(), RuntimeError> {
        if let [scope] = self.scopes.as_slice() {
            return self.emit_scope_reusing(*scope);
        }
        let mut journal = kpui_kernel::TransactionJournal::new();
        self.emit_all_scopes_with_journal(&mut journal)
    }

    /// Reuses the single-scope commit path without allocating a batch container.
    fn emit_scope_reusing(&mut self, scope: ScopeId) -> Result<(), RuntimeError> {
        self.writer.clear_keep_capacity();
        let state = self
            .registry
            .read_domain(self.domain)
            .map_err(RuntimeError::Reduce)?;
        self.application
            .emit(state, &self.routes, scope, &mut self.writer);
        self.writer
            .finish_into(&mut self.candidate)
            .map_err(RuntimeError::Emit)?;
        self.bindings.begin_batch_emit();
        for binding in self.candidate.payloads().props() {
            self.bindings.stage(scope, *binding);
        }
        let result = self
            .kernel
            .reconcile_reusing(scope, &mut self.candidate)
            .map_err(RuntimeError::Reconcile);
        if result.is_ok() {
            self.bindings.commit_batch_emit(&self.scopes);
        } else {
            self.bindings.abort_batch_emit();
        }
        result.map(|_| ())
    }

    /// Stages every scope before publishing any committed chunk or reverse signal edge.
    fn emit_all_scopes_with_journal(
        &mut self,
        journal: &mut kpui_kernel::TransactionJournal,
    ) -> Result<(), RuntimeError> {
        self.bindings.begin_batch_emit();
        let mut candidates = Vec::with_capacity(self.scopes.len());
        let result = (|| {
            for scope in self.scopes.iter().copied() {
                self.writer.clear_keep_capacity();
                let state = self
                    .registry
                    .read_domain(self.domain)
                    .map_err(RuntimeError::Reduce)?;
                self.application
                    .emit(state, &self.routes, scope, &mut self.writer);
                self.writer
                    .finish_into(&mut self.candidate)
                    .map_err(RuntimeError::Emit)?;
                for binding in self.candidate.payloads().props() {
                    self.bindings.stage(scope, *binding);
                }
                candidates.push((
                    scope,
                    core::mem::replace(
                        &mut self.candidate,
                        kpui_kernel::StagedChunk::with_capacity(0, 0),
                    ),
                ));
            }
            self.kernel
                .reconcile_batch_reusing_with_journal(&mut candidates, journal)
                .map_err(RuntimeError::Reconcile)?;
            self.bindings.commit_batch_emit(&self.scopes);
            Ok(())
        })();
        if result.is_err() {
            self.bindings.abort_batch_emit();
            self.candidate = kpui_kernel::StagedChunk::with_capacity(0, 0);
        }
        if let Some((_, reusable)) = candidates.pop() {
            self.candidate = reusable;
        }
        result
    }

    pub fn run_until_close(&mut self) -> Result<(), RuntimeError> {
        self.host.present(&self.frame_plan)?;
        let started_at = Instant::now();
        let mut interactions = InteractionRuntime::default();
        loop {
            let event = self
                .host
                .next_event()?
                .ok_or(RuntimeError::NoPlatformHost)?;
            let now_ms = started_at.elapsed().as_millis().min(u128::from(u64::MAX)) as u64;
            interactions.tick_keymaps(now_ms);
            match event {
                PlatformEvent::WindowDestroyed { .. } => return Ok(()),
                PlatformEvent::CloseRequested { window } => {
                    let platform = self
                        .host
                        .platform_host()
                        .ok_or(RuntimeError::NoPlatformHost)?;
                    platform
                        .close_window(window)
                        .map_err(crate::host::HostError::Platform)?;
                }
                other => interactions.handle_event(self, other, now_ms)?,
            }
        }
    }

    /// Validates and activates one committed action slot after captured pointer release.
    fn activate_node(&mut self, node: kpui_types::NodeId) -> Result<(), RuntimeError> {
        let Some(view) = self.kernel.node(node) else {
            return Ok(());
        };
        let scope = view.scope();
        let slot_index = usize::from(view.slot_index());
        if self.has_action_binding(node) {
            self.activate(scope, slot_index)?;
        }
        Ok(())
    }

    /// Checks that a live node still owns a committed action binding.
    fn has_action_binding(&self, node: kpui_types::NodeId) -> bool {
        let Some(view) = self.kernel.node(node) else {
            return false;
        };
        self.kernel
            .committed_scope_slots(view.scope())
            .and_then(|slots| slots.get(usize::from(view.slot_index())))
            .is_some_and(|slot| slot.binding != kpui_kernel::Slot::NONE_INDEX)
    }

    /// Reprojects one window's transient interaction states without reducing application data.
    fn rebuild_interaction_frame(
        &mut self,
        interaction: super::InteractionProjection,
    ) -> Result<(), RuntimeError> {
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
        .with_interaction(interaction)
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
        self.metrics = crate::runtime::FrameMetrics {
            scopes: self.scopes.len(),
            slots: self.kernel.live_slot_count(),
            quads: self.frame_plan.quads().len(),
            presentation_updates: 0,
            last_dirty_flags: kpui_types::DirtyFlags::MEASURE
                | kpui_types::DirtyFlags::PLACE
                | kpui_types::DirtyFlags::PAINT
                | kpui_types::DirtyFlags::DAMAGE,
            frame_index: self.frame_index,
        };
        Ok(())
    }

    /// Advances only legal scheduler edges after a failed pass so later retries can start at `Idle`.
    pub(super) fn restore_idle_phase(&mut self) {
        while self.phases.current() != Phase::Idle {
            let next = match self.phases.current() {
                Phase::Idle => break,
                Phase::Dispatch => Phase::Idle,
                Phase::Reduce => Phase::Commit,
                Phase::Commit => Phase::Idle,
                Phase::Emit => Phase::Effects,
                Phase::Layout => Phase::PaintAndSemantics,
                Phase::PaintAndSemantics => Phase::Effects,
                Phase::Effects => Phase::Idle,
                _ => break,
            };
            if self.phases.advance_to(next).is_err() {
                break;
            }
        }
    }
}
