// @author kongweiguang

//! Logical commit and exactly-once effects across a failed presentation boundary.

use crate::Application;
use crate::host::{HostCapabilities, HostError, RuntimeHost};
use crate::runtime::{AppRuntime, RuntimeError};
use kpui_kernel::{Effect, Reducer, RegisterError, SlotWriter, Tx, ValueState};
use kpui_render::RenderError;
use kpui_scene::FramePlan;
use kpui_types::{Px, ScaleFactor, Size, TopicId};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

#[derive(Debug)]
struct FailingHost {
    fail_next: Arc<AtomicBool>,
}

impl RuntimeHost for FailingHost {
    fn viewport(&self) -> Size<Px> {
        Size::new(Px(640.0), Px(400.0))
    }

    fn scale_factor(&self) -> ScaleFactor {
        ScaleFactor::STANDARD_1X
    }

    fn present(&mut self, _plan: &FramePlan) -> Result<(), HostError> {
        if self.fail_next.swap(false, Ordering::SeqCst) {
            return Err(HostError::Render(RenderError::ExtensionFailed(
                "injected presentation failure",
            )));
        }
        Ok(())
    }

    fn capabilities(&self) -> HostCapabilities {
        HostCapabilities {
            platform_events: false,
            text_shaping: false,
            frame_presentation: true,
        }
    }
}

struct EffectApp;

/// Commits state and one effect so the runtime can prove presentation-independent ownership.
fn reduce_effect(
    state: &mut ValueState<u32>,
    increment: u32,
    tx: &mut Tx,
) -> Result<(), kpui_kernel::ReduceError> {
    state.0 += increment;
    tx.changed(TopicId(5));
    tx.effect(Effect::new(17, u64::from(state.0)));
    Ok(())
}

impl Application for EffectApp {
    type State = ValueState<u32>;
    type Message = u32;
    type Routes = ();

    fn initial_state(&self) -> Self::State {
        ValueState(0)
    }

    fn register(
        &mut self,
        _setup: &mut crate::AppSetup<'_, Self::State, Self::Message>,
    ) -> Result<Self::Routes, RegisterError> {
        Ok(())
    }

    fn emit(
        &self,
        state: &Self::State,
        _routes: &Self::Routes,
        _scope: kpui_types::ScopeId,
        writer: &mut SlotWriter,
    ) {
        writer.text(
            kpui_types::NodeKey::from_str("transaction/state"),
            &state.0.to_string(),
        );
    }

    fn reducer() -> Reducer<Self::State, Self::Message> {
        reduce_effect
    }
}

/// Retains the last presented frame while keeping the logical commit and effect queue intact.
#[test]
fn presentation_failure_preserves_frame_and_delivers_committed_effect_once() {
    let fail_next = Arc::new(AtomicBool::new(false));
    let host = FailingHost {
        fail_next: Arc::clone(&fail_next),
    };
    let mut runtime = AppRuntime::new(EffectApp, host).expect("construct test runtime");
    runtime.create_scope().expect("create test scope");
    runtime.rebuild_frame().expect("present initial frame");
    let last_presented = runtime.frame_plan().clone();

    fail_next.store(true, Ordering::SeqCst);
    assert!(matches!(
        runtime.dispatch_message(3),
        Err(RuntimeError::Host(HostError::Render(
            RenderError::ExtensionFailed(_)
        )))
    ));
    assert_eq!(
        runtime.state().expect("logical state remains readable").0,
        3
    );
    assert_eq!(runtime.frame_plan(), &last_presented);

    runtime.rebuild_frame().expect("retry derived presentation");
    assert_eq!(runtime.state().expect("reducer was not replayed").0, 3);
    assert_eq!(runtime.take_pending_effects(), vec![Effect::new(17, 3)]);
    assert!(runtime.take_pending_effects().is_empty());
}
