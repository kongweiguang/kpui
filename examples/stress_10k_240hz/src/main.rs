// @author kongweiguang

//! 10,000 committed slots across 250 scopes with a pure 240 Hz signal animation.

#![allow(clippy::print_stdout, reason = "CLI / example entry point")]

use kpui::prelude::*;
use std::sync::atomic::{AtomicUsize, Ordering};

const SLOT_COUNT: usize = 10_000;
const SCOPE_COUNT: usize = 250;
const SLOTS_PER_SCOPE: usize = 40;
const WARMUP_FRAMES: usize = 60;
const SAMPLE_FRAMES: usize = 1_000;
const ROOT_KEY: NodeKey = NodeKey::from_str("stress_10k/root");

#[derive(Clone, Copy, Debug)]
struct StressRoutes {
    signal: SignalId,
}

#[derive(Debug)]
struct StressApp;

impl Application for StressApp {
    type State = ValueState<u64>;
    type Message = u64;
    type Routes = StressRoutes;

    fn initial_state(&self) -> Self::State {
        ValueState(0)
    }

    fn register(
        &mut self,
        setup: &mut AppSetup<'_, Self::State, Self::Message>,
    ) -> Result<Self::Routes, kpui::kernel::RegisterError> {
        let signal = setup.signal(0.0)?;
        Ok(StressRoutes { signal })
    }

    fn emit(
        &self,
        _state: &Self::State,
        routes: &Self::Routes,
        scope: ScopeId,
        writer: &mut SlotWriter,
    ) {
        writer.begin_container(ROOT_KEY, StyleId::DEFAULT);
        for local_slot in 1..SLOTS_PER_SCOPE {
            writer.begin_container(ROOT_KEY.child(local_slot as u64), StyleId::DEFAULT);
            writer.end();
        }
        writer.end();
        if scope.index() == 0 {
            writer.bind_prop(PropBinding::new(routes.signal, 0, PROP_COLOR, 0));
            writer.bind_prop(PropBinding::new(routes.signal, 0, PROP_OFFSET_X, 0));
        }
    }

    fn reducer() -> Reducer<Self::State, Self::Message> {
        reduce_unused_message
    }
}

/// Keeps the stress app reducer explicit even though its workload is presentation-only.
fn reduce_unused_message(
    state: &mut ValueState<u64>,
    delta: u64,
    transaction: &mut Tx,
) -> Result<(), ReduceError> {
    state.0 = state.0.saturating_add(delta);
    transaction.changed(TopicId(1));
    Ok(())
}

fn main() -> Result<(), RuntimeError> {
    let inspect_requested = std::env::args().any(|argument| argument == "--inspect-serve");
    let viewport = Size::new(Px(1_152.0), Px(720.0));
    let host = HeadlessHost::new(viewport)
        .with_scale_factor(ScaleFactor::new(1.25).map_err(|_| RuntimeError::InvalidBinding)?);
    let mut runtime = AppRuntime::new(StressApp, host)?;
    for _ in 0..SCOPE_COUNT {
        runtime.create_scope()?;
    }
    runtime.rebuild_frame()?;
    verify_fixture(&runtime)?;
    let signal = runtime.routes().signal;
    if inspect_requested && kpui::inspect_bridge::inspect_enabled() {
        let frame = AtomicUsize::new(0);
        return kpui::inspect_bridge::serve_from_runtime(
            runtime,
            move |runtime, _scope, _slot, action| {
                if action != "advance_frame" {
                    return Err(format!("unsupported stress action {action}"));
                }
                let next = frame.fetch_add(1, Ordering::Relaxed);
                runtime
                    .tick_signal(signal, animation_value(next))
                    .map(|_| ())
                    .map_err(|error| error.to_string())
            },
        )
        .map_err(|_| RuntimeError::InvalidBinding);
    }
    for frame in 0..WARMUP_FRAMES {
        runtime.tick_signal(signal, animation_value(frame))?;
    }
    verify_fixture(&runtime)?;
    for frame in 0..SAMPLE_FRAMES {
        runtime.tick_signal(signal, animation_value(frame + WARMUP_FRAMES))?;
        verify_fixture(&runtime)?;
    }
    println!(
        "stress_10k_240hz passed: slots={SLOT_COUNT}, scopes={SCOPE_COUNT}, frames={SAMPLE_FRAMES}"
    );
    Ok(())
}

/// Computes a stable normalized signal value for one point in the 240-step loop.
fn animation_value(frame: usize) -> f32 {
    (frame % 240) as f32 / 239.0
}

/// Checks committed slot count, per-scope key order, and retained node count on every frame.
fn verify_fixture(runtime: &AppRuntime<StressApp, HeadlessHost>) -> Result<(), RuntimeError> {
    if runtime.kernel().live_slot_count() != SLOT_COUNT
        || runtime.kernel().live_scope_count() != SCOPE_COUNT
        || runtime.frame_metrics().slots != SLOT_COUNT
    {
        return Err(RuntimeError::InvalidBinding);
    }
    for scope in runtime.kernel().committed_scopes() {
        let Some(slots) = runtime.kernel().committed_scope_slots(scope) else {
            return Err(RuntimeError::InvalidBinding);
        };
        if slots.len() != SLOTS_PER_SCOPE || slots[0].key != ROOT_KEY {
            return Err(RuntimeError::InvalidBinding);
        }
        for (local_slot, slot) in slots.iter().enumerate().skip(1) {
            if slot.key != ROOT_KEY.child(local_slot as u64) {
                return Err(RuntimeError::InvalidBinding);
            }
        }
    }
    Ok(())
}
