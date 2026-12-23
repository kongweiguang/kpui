// @author kongweiguang

//! Regression tests for signal mutation and full committed-frame reconstruction parity.

use kpui_kernel::{Reducer, RegisterError, SlotWriter, Tx, ValueState};
use kpui_types::{NodeKey, ScopeId, SignalId, StyleId};

use crate::Application;
use crate::host::HeadlessHost;
use crate::runtime::{AppRuntime, PROP_COLOR, PROP_OFFSET_X};

struct SignalApp;

/// Leaves the unit state unchanged while satisfying the runtime's reducer contract.
fn reduce_noop(_: &mut ValueState<()>, _: (), _: &mut Tx) -> Result<(), kpui_kernel::ReduceError> {
    Ok(())
}

impl Application for SignalApp {
    type State = ValueState<()>;
    type Message = ();
    type Routes = (SignalId, SignalId);

    fn initial_state(&self) -> Self::State {
        ValueState(())
    }

    fn register(
        &mut self,
        setup: &mut crate::AppSetup<'_, Self::State, Self::Message>,
    ) -> Result<Self::Routes, RegisterError> {
        Ok((setup.signal(0.2)?, setup.signal(0.35)?))
    }

    fn emit(
        &self,
        signals: &Self::State,
        routes: &Self::Routes,
        scope: ScopeId,
        writer: &mut SlotWriter,
    ) {
        let _ = (signals, scope);
        writer.begin_container(NodeKey::from_str("signal/color"), StyleId::DEFAULT);
        writer.bind_prop(kpui_kernel::PropBinding::new(routes.0, 0, PROP_COLOR, 0));
        writer.end();
        writer.begin_container(NodeKey::from_str("signal/offset"), StyleId::DEFAULT);
        writer.bind_prop(kpui_kernel::PropBinding::new(routes.1, 1, PROP_OFFSET_X, 0));
        writer.end();
    }

    fn reducer() -> Reducer<Self::State, Self::Message> {
        reduce_noop
    }
}

/// Serializes the 48-byte quad fields into a safe byte comparison buffer.
fn quad_bytes(quad: &kpui_scene::QuadInstance) -> [u8; 48] {
    let mut bytes = [0_u8; 48];
    let mut offset = 0_usize;
    for value in quad.bounds {
        let encoded = value.to_ne_bytes();
        bytes[offset..offset + encoded.len()].copy_from_slice(&encoded);
        offset += encoded.len();
    }
    for value in quad.corner_radii_q2 {
        let encoded = value.to_ne_bytes();
        bytes[offset..offset + encoded.len()].copy_from_slice(&encoded);
        offset += encoded.len();
    }
    for value in quad.border_widths_q2 {
        let encoded = value.to_ne_bytes();
        bytes[offset..offset + encoded.len()].copy_from_slice(&encoded);
        offset += encoded.len();
    }
    for value in [
        quad.bg_color_a,
        quad.bg_color_b,
        quad.border_color,
        quad.xform_and_clip,
    ] {
        let encoded = value.to_ne_bytes();
        bytes[offset..offset + encoded.len()].copy_from_slice(&encoded);
        offset += encoded.len();
    }
    bytes
}

/// Proves live color and offset signals reapply identically after committed scope rebuilding.
#[test]
fn tick_signal_then_rebuild_frame_preserves_every_quad_byte() {
    let mut runtime = AppRuntime::new(SignalApp, HeadlessHost::default()).unwrap();
    runtime.create_scope().unwrap();
    runtime.rebuild_frame().unwrap();
    let (color_signal, offset_signal) = *runtime.routes();
    runtime.tick_signal(color_signal, 0.73).unwrap();
    runtime.tick_signal(offset_signal, 0.82).unwrap();
    let incremental = runtime
        .frame_plan()
        .quads()
        .iter()
        .map(quad_bytes)
        .collect::<Vec<_>>();

    runtime.rebuild_frame().unwrap();
    let rebuilt = runtime
        .frame_plan()
        .quads()
        .iter()
        .map(quad_bytes)
        .collect::<Vec<_>>();
    assert_eq!(incremental, rebuilt);
}
