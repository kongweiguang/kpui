// @author kongweiguang

//! Typed reducer dispatch, action activation, and event-loop phase orchestration.

use kpui_kernel::{PendingTransaction, Phase, TransactionOutcome, TxBatch};
use kpui_platform::{PlatformEvent, PointerButton};
use kpui_types::{Point, Px, ScopeId};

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

    /// Runs a native event loop until the host reports destruction of its top-level window.
    pub fn run_until_close(&mut self) -> Result<(), RuntimeError> {
        self.host.present(&self.frame_plan)?;
        loop {
            let event = self
                .host
                .next_event()?
                .ok_or(RuntimeError::NoPlatformHost)?;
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
                PlatformEvent::PointerButton {
                    button: PointerButton::Primary,
                    pressed: false,
                    position,
                    ..
                } => self.activate_at(position)?,
                _ => {}
            }
        }
    }

    /// Dispatches the topmost interactive node selected by the production block hit index.
    fn activate_at(&mut self, position: Point<Px>) -> Result<(), RuntimeError> {
        let Some(node) = self
            .frame_pipeline
            .hit_test(position, self.host.scale_factor())
        else {
            return Ok(());
        };
        let Some(view) = self.kernel.node(node) else {
            return Ok(());
        };
        let scope = view.scope();
        let slot_index = usize::from(view.slot_index());
        let has_action = self
            .kernel
            .committed_scope_slots(scope)
            .and_then(|slots| slots.get(slot_index))
            .is_some_and(|slot| slot.binding != kpui_kernel::Slot::NONE_INDEX);
        if has_action {
            self.activate(scope, slot_index)?;
        }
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
