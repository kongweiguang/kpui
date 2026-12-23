// @author kongweiguang

//! Typed reducer dispatch, action activation, and event-loop phase orchestration.

use kpui_kernel::{Phase, TransactionOutcome};
use kpui_platform::{PlatformEvent, PointerButton};
use kpui_types::{Point, Px, ScopeId};

use super::{AppRuntime, RuntimeError};
use crate::{Application, host::RuntimeHost};

impl<A: Application, H: RuntimeHost> AppRuntime<A, H> {
    /// Dispatches one typed message and commits every affected application scope.
    pub fn dispatch_message(
        &mut self,
        message: A::Message,
    ) -> Result<TransactionOutcome, RuntimeError> {
        let result = (|| {
            self.phases.begin_dispatch()?;
            self.phases.advance_to(Phase::Reduce)?;
            let outcome = self
                .registry
                .dispatch(self.domain, message)
                .map_err(RuntimeError::Reduce)?;
            self.phases.advance_to(Phase::Commit)?;
            self.phases.advance_to(Phase::Emit)?;
            self.emit_all_scopes()?;
            self.phases.advance_to(Phase::Layout)?;
            self.recompute_frame_plan()?;
            self.phases.advance_to(Phase::PaintAndSemantics)?;
            self.host.present(&self.frame_plan)?;
            self.phases.advance_to(Phase::Effects)?;
            self.phases.advance_to(Phase::Idle)?;
            self.frame_index = self.frame_index.saturating_add(1);
            Ok(outcome)
        })();
        if result.is_err() {
            self.restore_idle_phase();
        }
        result
    }

    /// Dispatches the committed action attached to one slot after route and registry validation.
    pub fn activate(
        &mut self,
        scope: ScopeId,
        slot_index: usize,
    ) -> Result<TransactionOutcome, RuntimeError> {
        let result = (|| {
            self.phases.begin_dispatch()?;
            self.phases.advance_to(Phase::Reduce)?;
            let outcome = self
                .registry
                .dispatch_committed_slot(&self.kernel, scope, slot_index, 0)
                .map_err(RuntimeError::Action)?;
            self.phases.advance_to(Phase::Commit)?;
            self.phases.advance_to(Phase::Emit)?;
            self.emit_all_scopes()?;
            self.phases.advance_to(Phase::Layout)?;
            self.recompute_frame_plan()?;
            self.phases.advance_to(Phase::PaintAndSemantics)?;
            self.host.present(&self.frame_plan)?;
            self.phases.advance_to(Phase::Effects)?;
            self.phases.advance_to(Phase::Idle)?;
            self.frame_index = self.frame_index.saturating_add(1);
            Ok(outcome)
        })();
        if result.is_err() {
            self.restore_idle_phase();
        }
        result
    }

    /// Emits every mounted scope through one reusable writer and commits its action and signal bindings.
    pub(super) fn emit_all_scopes(&mut self) -> Result<(), RuntimeError> {
        for index in 0..self.scopes.len() {
            let scope = self.scopes[index];
            self.emit_scope(scope)?;
        }
        Ok(())
    }

    /// Emits one scope transactionally and publishes its new reverse signal index only on success.
    fn emit_scope(&mut self, scope: ScopeId) -> Result<(), RuntimeError> {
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
        self.bindings.begin_scope_emit();
        for binding in self.candidate.payloads().props() {
            self.bindings.stage(scope, *binding);
        }
        self.kernel
            .reconcile_reusing(scope, &mut self.candidate)
            .map_err(RuntimeError::Reconcile)?;
        self.bindings.commit_scope_emit(scope);
        Ok(())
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

    /// Finds a committed action whose retained quad contains the primary pointer release.
    fn activate_at(&mut self, position: Point<Px>) -> Result<(), RuntimeError> {
        let scale = self.host.scale_factor().value() as f32;
        let x = position.x.0 * scale;
        let y = position.y.0 * scale;
        let mut quad_base = 0_usize;
        for scope_index in 0..self.scopes.len() {
            let scope = self.scopes[scope_index];
            let Some(slots) = self.kernel.committed_scope_slots(scope) else {
                continue;
            };
            for (slot_index, slot) in slots.iter().enumerate() {
                let quad_index = quad_base.saturating_add(slot_index);
                if slot.binding == kpui_kernel::Slot::NONE_INDEX
                    || !self.frame_plan.quads().get(quad_index).is_some_and(|quad| {
                        x >= quad.bounds[0]
                            && y >= quad.bounds[1]
                            && x < quad.bounds[0] + quad.bounds[2]
                            && y < quad.bounds[1] + quad.bounds[3]
                    })
                {
                    continue;
                }
                self.activate(scope, slot_index)?;
                return Ok(());
            }
            quad_base = quad_base.saturating_add(slots.len());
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
