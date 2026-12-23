// @author kongweiguang

//! Runtime-owned signal values and reverse presentation-property indexes.

use kpui_kernel::{Phase, PropBinding, RegisterError, Registry};
use kpui_scene::{DamageRect, FramePlan};
use kpui_types::{DirtyFlags, ScopeId, SignalId};
use std::time::Instant;

use super::{AppRuntime, FrameMetrics, RuntimeError};
use crate::{Application, host::RuntimeHost};

/// Presentation property kind that replaces a quad's premultiplied fill color.
pub const PROP_COLOR: u16 = 0;
/// Presentation property kind that offsets a quad along the physical X axis.
pub const PROP_OFFSET_X: u16 = 1;

#[derive(Clone, Copy, Debug)]
struct SignalValue {
    id: SignalId,
    value: f32,
}

/// Scalar values retained by the runtime for generational signal handles.
#[derive(Debug, Default)]
pub(crate) struct SignalValues {
    entries: Vec<SignalValue>,
}

impl SignalValues {
    /// Registers one signal in the owning registry and keeps its current finite scalar.
    pub(crate) fn register(
        &mut self,
        registry: &mut Registry,
        initial: f32,
    ) -> Result<SignalId, RegisterError> {
        let id = registry.signal()?;
        self.entries.push(SignalValue {
            id,
            value: if initial.is_finite() { initial } else { 0.0 },
        });
        Ok(id)
    }

    /// Replaces a live signal value and reports whether presentation data changed.
    fn set(&mut self, id: SignalId, value: f32) -> bool {
        let Some(signal) = self.entries.iter_mut().find(|signal| signal.id == id) else {
            return false;
        };
        if !value.is_finite() || signal.value == value {
            return false;
        }
        signal.value = value;
        true
    }

    /// Reads a current signal value without allocating.
    fn get(&self, id: SignalId) -> Option<f32> {
        self.entries
            .iter()
            .find(|signal| signal.id == id)
            .map(|signal| signal.value)
    }
}

#[derive(Clone, Copy, Debug)]
pub(super) struct BindingEntry {
    pub(super) scope: ScopeId,
    pub(super) binding: PropBinding,
    pub(super) quad_index: usize,
    pub(super) base_bounds: [f32; 4],
}

/// Reverse index from a signal id to all committed property bindings.
#[derive(Debug, Default)]
pub(super) struct BindingIndex {
    entries: Vec<BindingEntry>,
    staging: Vec<BindingEntry>,
    derived_valid: bool,
}

impl BindingIndex {
    /// Clears the temporary range used by one scope emit.
    pub(super) fn begin_scope_emit(&mut self) {
        self.staging.clear();
    }

    /// Stages a property record until its containing scope commit succeeds.
    pub(super) fn stage(&mut self, scope: ScopeId, binding: PropBinding) {
        self.staging.push(BindingEntry {
            scope,
            binding,
            quad_index: 0,
            base_bounds: [0.0; 4],
        });
    }

    /// Replaces one scope's prior reverse edges after reconciliation succeeds.
    pub(super) fn commit_scope_emit(&mut self, scope: ScopeId) {
        self.entries.retain(|entry| entry.scope != scope);
        self.entries.append(&mut self.staging);
    }

    /// Returns entries whose quad offsets are being recomputed for this scope.
    pub(super) fn entries_mut_for_scope(
        &mut self,
        scope: ScopeId,
    ) -> impl Iterator<Item = &mut BindingEntry> {
        self.entries
            .iter_mut()
            .filter(move |entry| entry.scope == scope)
    }

    /// Marks the reverse offsets valid after a complete scene rebuild.
    pub(super) fn set_derived_valid(&mut self, valid: bool) {
        self.derived_valid = valid;
    }

    /// Reports whether signal offsets match the current committed frame.
    fn is_derived_valid(&self) -> bool {
        self.derived_valid
    }
}

/// Chooses whether the shared signal projection advances an incremental frame revision.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum SignalApplyMode {
    Rebuild,
    Incremental,
}

/// Result of a presentation-only signal update.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct PresentationUpdate {
    /// Number of affected frame-plan quads.
    pub quads_changed: usize,
    /// Paint and composite invalidation raised by the bindings.
    pub dirty_flags: DirtyFlags,
    /// CPU time spent mutating and presenting this update, in microseconds.
    pub elapsed_us: u64,
}

impl<A: Application, H: RuntimeHost> AppRuntime<A, H> {
    /// Updates one signal and applies its properties without reducer, emit, or layout work.
    pub fn tick_signal(
        &mut self,
        signal: SignalId,
        value: f32,
    ) -> Result<PresentationUpdate, RuntimeError> {
        let started = Instant::now();
        let result = (|| {
            self.phases.begin_dispatch()?;
            self.phases.advance_to(Phase::PaintAndSemantics)?;
            let mut update = self.apply_signal_value(signal, value)?;
            if update.quads_changed > 0 {
                self.host.present(&self.frame_plan)?;
                update.elapsed_us =
                    u64::try_from(started.elapsed().as_micros()).unwrap_or(u64::MAX);
            }
            self.phases.advance_to(Phase::Effects)?;
            self.phases.advance_to(Phase::Idle)?;
            Ok(update)
        })();
        if result.is_err() {
            self.restore_idle_phase();
        }
        result
    }

    /// Returns the current value for an exact generational signal handle.
    #[must_use]
    pub fn signal_value(&self, signal: SignalId) -> Option<f32> {
        self.signals.get(signal)
    }

    /// Returns frame metrics with the latest presentation-only update count.
    #[must_use]
    pub const fn presentation_metrics(&self) -> FrameMetrics {
        self.metrics
    }

    /// Applies one signal mutation through the shared deterministic binding projection.
    fn apply_signal_value(
        &mut self,
        signal: SignalId,
        value: f32,
    ) -> Result<PresentationUpdate, RuntimeError> {
        if !self.signals.set(signal, value) || !self.bindings.is_derived_valid() {
            return Ok(PresentationUpdate::default());
        }
        let update = apply_runtime_signals_to_plan(
            &mut self.frame_plan,
            &self.bindings,
            &self.signals,
            SignalApplyMode::Incremental,
            Some(signal),
        )?;
        if update.quads_changed > 0 {
            self.frame_index = self.frame_index.saturating_add(1);
            self.metrics.frame_index = self.frame_index;
            self.metrics.presentation_updates = update.quads_changed;
            self.metrics.last_dirty_flags = update.dirty_flags;
        }
        Ok(update)
    }
}

/// Reapplies every retained runtime signal after base frame quads have been rebuilt.
pub(super) fn apply_runtime_signals_to_plan(
    plan: &mut FramePlan,
    bindings: &BindingIndex,
    signals: &SignalValues,
    mode: SignalApplyMode,
    only_signal: Option<SignalId>,
) -> Result<PresentationUpdate, RuntimeError> {
    apply_signal_bindings_to_plan(
        plan,
        bindings.entries.iter().copied(),
        |signal| signals.get(signal),
        mode,
        only_signal,
    )
}

/// Applies projected committed bindings using the same quad mutation logic as `tick_signal`.
pub(super) fn apply_projected_signals_to_plan(
    plan: &mut FramePlan,
    bindings: &[BindingEntry],
    signals: &[(SignalId, f32)],
) -> Result<PresentationUpdate, RuntimeError> {
    apply_signal_bindings_to_plan(
        plan,
        bindings.iter().copied(),
        |signal| {
            signals
                .iter()
                .find(|(candidate, _)| *candidate == signal)
                .map(|(_, value)| *value)
        },
        SignalApplyMode::Rebuild,
        None,
    )
}

/// Mutates colors and offsets from their immutable base bounds, then records exact damage.
fn apply_signal_bindings_to_plan(
    plan: &mut FramePlan,
    bindings: impl IntoIterator<Item = BindingEntry>,
    signal_value: impl Fn(SignalId) -> Option<f32>,
    mode: SignalApplyMode,
    only_signal: Option<SignalId>,
) -> Result<PresentationUpdate, RuntimeError> {
    let mut damage = None;
    let mut updates = 0_usize;
    let mut dirty_flags = DirtyFlags::NONE;
    for entry in bindings {
        if only_signal.is_some_and(|signal| signal != entry.binding.signal) {
            continue;
        }
        let Some(value) = signal_value(entry.binding.signal) else {
            continue;
        };
        if !value.is_finite() {
            return Err(RuntimeError::InvalidBinding);
        }
        let Some(mut quad) = plan.quads().get(entry.quad_index).copied() else {
            return Err(RuntimeError::InvalidBinding);
        };
        let before = quad;
        let binding_dirty = match entry.binding.prop_kind {
            PROP_COLOR => {
                let color = super::frame::animated_color(value);
                quad.bg_color_a = color.0;
                quad.bg_color_b = color.0;
                DirtyFlags::PAINT | DirtyFlags::DAMAGE
            }
            PROP_OFFSET_X => {
                quad.bounds[0] = entry.base_bounds[0] + value.rem_euclid(1.0) * 18.0;
                DirtyFlags::COMPOSITE | DirtyFlags::DAMAGE
            }
            _ => continue,
        };
        if quad == before {
            continue;
        }
        let next_damage = super::frame::bounds_damage(before.bounds, quad.bounds);
        damage = Some(damage.map_or(next_damage, |prior: DamageRect| prior.union(&next_damage)));
        if !plan.update_quad_in_place(entry.quad_index, quad) {
            return Err(RuntimeError::InvalidBinding);
        }
        updates = updates.saturating_add(1);
        dirty_flags |= binding_dirty;
    }
    if updates > 0 && mode == SignalApplyMode::Incremental {
        if let Some(rect) = damage {
            plan.set_damage_in_place(rect);
        }
        plan.advance_revision_in_place();
    }
    Ok(PresentationUpdate {
        quads_changed: updates,
        dirty_flags,
        elapsed_us: 0,
    })
}
