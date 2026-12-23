// @author kongweiguang

#![deny(unsafe_code)]

//! Multi-window ownership, close-veto, exit-policy, and atomic transfer coverage.

use super::*;
use crate::Application;
use kpui_kernel::{
    ReduceError, Reducer, RegisterError, SlotWriter, TransferRequest, Tx, ValueState,
};
use kpui_platform::{MockPlatformHost, PlatformEvent, WindowConfig};
use kpui_types::{NodeKey, Px, ScopeId, Size, StyleId, WindowId};

struct TestApp;

/// Leaves the small test state unchanged for every dispatched message.
fn reduce_noop(_: &mut ValueState<()>, _: (), _: &mut Tx) -> Result<(), ReduceError> {
    Ok(())
}

impl Application for TestApp {
    type State = ValueState<()>;
    type Message = ();
    type Routes = ();

    /// Creates the shared unit state used by every test window.
    fn initial_state(&self) -> Self::State {
        ValueState(())
    }

    /// Registers no extra routes because these tests exercise window ownership only.
    fn register(
        &mut self,
        _setup: &mut crate::AppSetup<'_, Self::State, Self::Message>,
    ) -> Result<Self::Routes, RegisterError> {
        Ok(())
    }

    /// Emits an empty candidate for engine-only lifecycle tests.
    fn emit(
        &self,
        _state: &Self::State,
        _routes: &Self::Routes,
        _scope: ScopeId,
        _writer: &mut SlotWriter,
    ) {
    }

    /// Returns the no-op state reducer.
    fn reducer() -> Reducer<Self::State, Self::Message> {
        reduce_noop
    }
}

fn runtime(policy: ExitPolicy) -> DesktopRuntime<TestApp, MockPlatformHost> {
    DesktopRuntime::new(TestApp, MockPlatformHost::new(), policy).expect("engine should register")
}

fn create_window(
    runtime: &mut DesktopRuntime<TestApp, MockPlatformHost>,
    role: WindowRole,
) -> WindowId {
    runtime
        .create_window(
            WindowConfig::new("desktop test", Size::new(Px(800.0), Px(600.0))),
            role,
        )
        .expect("window should be created")
}

fn close_window(runtime: &mut DesktopRuntime<TestApp, MockPlatformHost>, window: WindowId) {
    runtime.request_close(window).expect("close should start");
    runtime
        .await_close_decision(window)
        .expect("client decision should start");
    runtime
        .resolve_close(window, true)
        .expect("native close should be requested");
    runtime
        .process_platform_event(PlatformEvent::WindowDestroyed { window })
        .expect("native destruction should retire resources");
}

/// Two primary windows remain independent, and an auxiliary window does not block last-primary exit.
#[test]
fn independent_primary_windows_and_auxiliary_exit_policy() {
    let mut runtime = runtime(ExitPolicy::LastPrimaryWindowClosed);
    let first = create_window(&mut runtime, WindowRole::Primary);
    let second = create_window(&mut runtime, WindowRole::Primary);
    let auxiliary = create_window(&mut runtime, WindowRole::Auxiliary);
    assert_ne!(first, second);
    assert_ne!(
        runtime.window(first).map(WindowState::surface),
        runtime.window(second).map(WindowState::surface)
    );
    assert!(!runtime.should_exit());

    close_window(&mut runtime, first);
    assert_eq!(
        runtime.window(first).map(WindowState::close_state),
        Some(WindowCloseState::Retired)
    );
    assert!(!runtime.should_exit());

    close_window(&mut runtime, second);
    assert!(runtime.window(auxiliary).is_some());
    assert!(runtime.should_exit());
}

/// Veto returns to Alive, while explicit quit ignores the state of all remaining windows.
#[test]
fn close_veto_returns_alive_and_explicit_quit_is_separate() {
    let mut runtime = runtime(ExitPolicy::ExplicitQuit);
    let primary = create_window(&mut runtime, WindowRole::Primary);
    let auxiliary = create_window(&mut runtime, WindowRole::Auxiliary);
    runtime.request_close(primary).expect("close should start");
    runtime
        .await_close_decision(primary)
        .expect("decision should start");
    runtime
        .resolve_close(primary, false)
        .expect("veto should restore the live state");
    assert_eq!(
        runtime.window(primary).map(WindowState::close_state),
        Some(WindowCloseState::Alive)
    );
    assert!(!runtime.should_exit());

    close_window(&mut runtime, primary);
    assert_eq!(
        runtime.window(auxiliary).map(WindowState::close_state),
        Some(WindowCloseState::Alive)
    );
    assert!(!runtime.should_exit());
    runtime.request_quit();
    assert!(runtime.should_exit());
}

/// Commits one source child mount and one destination slot for a cross-window transfer.
fn prepare_transfer_mounts(
    runtime: &mut DesktopRuntime<TestApp, MockPlatformHost>,
    source_window: WindowId,
    destination_window: WindowId,
) -> (ScopeId, kpui_types::NodeId, kpui_types::NodeId) {
    let source_root = runtime
        .window(source_window)
        .expect("source exists")
        .scopes()[0];
    let destination_root = runtime
        .window(destination_window)
        .expect("destination exists")
        .scopes()[0];
    let child = runtime
        .engine_mut()
        .create_scope()
        .expect("child should exist");
    runtime
        .associate_scope(source_window, child)
        .expect("source should own child");
    let registry_id = runtime.engine().registry().registry_id();
    let mut source_writer = SlotWriter::for_registry(registry_id);
    source_writer.sub_scope(NodeKey::from_str("source/child"), child);
    runtime
        .engine_mut()
        .kernel_mut()
        .reconcile(
            source_root,
            source_writer.finish().expect("source candidate is valid"),
        )
        .expect("source mount should commit");
    let mut destination_writer = SlotWriter::for_registry(registry_id);
    destination_writer.container(
        NodeKey::from_str("destination/slot"),
        StyleId::DEFAULT,
        |_| {},
    );
    runtime
        .engine_mut()
        .kernel_mut()
        .reconcile(
            destination_root,
            destination_writer
                .finish()
                .expect("target candidate is valid"),
        )
        .expect("destination slot should commit");
    let source = runtime
        .engine()
        .kernel()
        .committed_scope_node_id(source_root, 0)
        .expect("source mount node exists");
    let destination = runtime
        .engine()
        .kernel()
        .committed_scope_node_id(destination_root, 0)
        .expect("destination mount node exists");
    (child, source, destination)
}

/// One atomic `TransferRequest` moves the child scope's window owner after the kernel commit.
#[test]
fn cross_window_transfer_has_one_owner_and_one_mount() {
    let mut runtime = runtime(ExitPolicy::ExplicitQuit);
    let source_window = create_window(&mut runtime, WindowRole::Primary);
    let destination_window = create_window(&mut runtime, WindowRole::Primary);
    let (child, source, destination) =
        prepare_transfer_mounts(&mut runtime, source_window, destination_window);
    let request = TransferRequest::new(
        child,
        source,
        destination,
        runtime.engine().kernel().mount_revision(),
    );

    runtime
        .transfer_scope(source_window, destination_window, request)
        .expect("kernel transfer and window ownership should commit together");

    assert!(
        !runtime
            .window(source_window)
            .expect("source exists")
            .scopes()
            .contains(&child)
    );
    assert!(
        runtime
            .window(destination_window)
            .expect("destination exists")
            .scopes()
            .contains(&child)
    );
    assert_eq!(
        runtime.engine().kernel().parent_mount(child),
        Some(destination)
    );
    assert_eq!(
        runtime
            .engine()
            .kernel()
            .node(source)
            .and_then(|node| node.mounted_scope()),
        None
    );
    assert_eq!(
        runtime
            .engine()
            .kernel()
            .node(destination)
            .and_then(|node| node.mounted_scope()),
        Some(child)
    );
}
