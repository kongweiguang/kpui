// @author kongweiguang

use kpui_base::FocusPolicy;
use kpui_kernel::{
    Kernel, ReduceError, Reducer, RegisterError, Registry, Route, SlotWriter, Tx, ValueState,
};
use kpui_platform::{PlatformEvent, PointerButton};
use kpui_style::{DisplayMode, LayoutStyle, Palette, Sizing, StyleEntry, StyleTable};
use kpui_types::{
    LocalNodeKey, NodeId, NodeKey, Point, Px, ScaleFactor, ScopeId, Size, TopicId, WindowId,
};

use super::super::{CommittedFrameInput, FramePipeline};
use super::interaction::{InteractionRuntime, WindowInteractionState, ancestor_chain};
use crate::{AppSetup, Application, host::HeadlessHost, runtime::AppRuntime};

/// Accepts a test action payload without changing application state.
fn reduce_noop(_: &mut ValueState<()>, _: u64, _: &mut Tx) -> Result<(), ReduceError> {
    Ok(())
}

struct InteractionRoutes {
    action: Route<u32>,
    root_style: kpui_types::StyleId,
    child_style: kpui_types::StyleId,
}

/// Applies a captured click payload to the test counter state.
fn reduce_click(
    state: &mut ValueState<u32>,
    increment: u32,
    tx: &mut Tx,
) -> Result<(), ReduceError> {
    state.0 += increment;
    tx.changed(TopicId(1));
    Ok(())
}

struct InteractionApp;

impl Application for InteractionApp {
    type State = ValueState<u32>;
    type Message = u32;
    type Routes = InteractionRoutes;

    /// Creates the zero counter used by captured-click dispatch assertions.
    fn initial_state(&self) -> Self::State {
        ValueState(0)
    }

    /// Registers one typed click route and fixed-size overlapping control styles.
    fn register(
        &mut self,
        setup: &mut AppSetup<'_, Self::State, Self::Message>,
    ) -> Result<Self::Routes, RegisterError> {
        let action = setup.route(|payload: u32| payload)?;
        let root_style = setup
            .intern_style(
                StyleEntry::new().with_layout(
                    LayoutStyle::new()
                        .with_display(DisplayMode::Stack)
                        .with_width(Sizing::Fixed(Px(100.0)))
                        .with_height(Sizing::Fixed(Px(100.0))),
                ),
            )
            .unwrap_or(kpui_types::StyleId::DEFAULT);
        let child_style = setup
            .intern_style(
                StyleEntry::new().with_layout(
                    LayoutStyle::new()
                        .with_width(Sizing::Fixed(Px(80.0)))
                        .with_height(Sizing::Fixed(Px(80.0))),
                ),
            )
            .unwrap_or(kpui_types::StyleId::DEFAULT);
        Ok(InteractionRoutes {
            action,
            root_style,
            child_style,
        })
    }

    /// Emits two overlapping clickable siblings in declaration paint order.
    fn emit(
        &self,
        _state: &Self::State,
        routes: &Self::Routes,
        _scope: ScopeId,
        writer: &mut SlotWriter,
    ) {
        writer.begin_container(NodeKey::from_str("interaction/root"), routes.root_style);
        writer.begin_container(NodeKey::from_str("interaction/bottom"), routes.child_style);
        writer.on_click(routes.action.bind(1));
        writer.end();
        writer.begin_container(NodeKey::from_str("interaction/top"), routes.child_style);
        writer.on_click(routes.action.bind(10));
        writer.end();
        writer.end();
    }

    /// Returns the counter increment reducer used by successful captured clicks.
    fn reducer() -> Reducer<Self::State, Self::Message> {
        reduce_click
    }
}

/// Creates deterministic overlapping action nodes and their committed reverse hit index.
fn hit_fixture() -> (
    Kernel,
    ScopeId,
    NodeId,
    NodeId,
    StyleTable,
    Palette,
    FramePipeline,
) {
    let mut registry = Registry::new();
    let domain = registry.domain(ValueState(()), reduce_noop).unwrap();
    let route = registry
        .route(domain.mailbox(), |payload: u64| payload)
        .unwrap();
    let mut styles = StyleTable::new();
    let stack_style = styles
        .intern(
            StyleEntry::new().with_layout(
                LayoutStyle::new()
                    .with_display(DisplayMode::Stack)
                    .with_width(Sizing::Fixed(Px(100.0)))
                    .with_height(Sizing::Fixed(Px(100.0))),
            ),
        )
        .unwrap();
    let child_style = styles
        .intern(
            StyleEntry::new().with_layout(
                LayoutStyle::new()
                    .with_width(Sizing::Fixed(Px(80.0)))
                    .with_height(Sizing::Fixed(Px(80.0))),
            ),
        )
        .unwrap();
    let mut kernel = Kernel::new();
    let scope = kernel
        .create_scope_for_registry(Some(registry.registry_id()))
        .unwrap();
    let mut writer = SlotWriter::for_registry(registry.registry_id());
    writer.begin_container(NodeKey::from_str("hit/root"), stack_style);
    writer.begin_container(NodeKey::from_str("hit/bottom"), child_style);
    writer.on_click(route.bind(1));
    writer.end();
    writer.begin_container(NodeKey::from_str("hit/top"), child_style);
    writer.on_click(route.bind(2));
    writer.end();
    writer.end();
    kernel.reconcile(scope, writer.finish().unwrap()).unwrap();
    let bottom = kernel.committed_scope_node_id(scope, 1).unwrap();
    let top = kernel.committed_scope_node_id(scope, 2).unwrap();
    let palette = Palette::dark_default();
    let scopes = [scope];
    let input = CommittedFrameInput::new(
        &kernel,
        &scopes,
        &styles,
        &palette,
        Size::new(Px(100.0), Px(100.0)),
        ScaleFactor::STANDARD_1X,
    )
    .with_tile_columns(1);
    let mut pipeline = FramePipeline::default();
    let _ = pipeline.project_snapshot(&input).unwrap();
    (kernel, scope, bottom, top, styles, palette, pipeline)
}

/// Dispatches only a matching inside release and clears native capture loss without a click.
#[test]
fn captured_runtime_click_requires_matching_inside_release() {
    let mut runtime = AppRuntime::new(InteractionApp, HeadlessHost::default()).unwrap();
    let scope = runtime.create_scope().unwrap();
    runtime.rebuild_frame().unwrap();
    let top = runtime.kernel().committed_scope_node_id(scope, 2).unwrap();
    let window = WindowId::from_raw((1_u64 << 32) | 8);
    let mut interactions = InteractionRuntime::default();

    for event in [
        PlatformEvent::PointerButton {
            window,
            button: PointerButton::Primary,
            pressed: true,
            position: Point::new(Px(5.0), Px(5.0)),
        },
        PlatformEvent::PointerMoved {
            window,
            position: Point::new(Px(95.0), Px(95.0)),
        },
        PlatformEvent::PointerButton {
            window,
            button: PointerButton::Primary,
            pressed: false,
            position: Point::new(Px(95.0), Px(95.0)),
        },
    ] {
        interactions.handle_event(&mut runtime, event, 10).unwrap();
    }
    assert_eq!(runtime.state().unwrap().0, 0);

    interactions
        .handle_event(
            &mut runtime,
            PlatformEvent::PointerButton {
                window,
                button: PointerButton::Primary,
                pressed: true,
                position: Point::new(Px(5.0), Px(5.0)),
            },
            20,
        )
        .unwrap();
    interactions
        .handle_event(
            &mut runtime,
            PlatformEvent::PointerCaptureLost { window },
            21,
        )
        .unwrap();
    let state = interactions.window_state_mut(window);
    assert!(!state.is_captured(window));
    assert!(!state.button_is_active(top));
    interactions
        .handle_event(
            &mut runtime,
            PlatformEvent::PointerButton {
                window,
                button: PointerButton::Primary,
                pressed: false,
                position: Point::new(Px(5.0), Px(5.0)),
            },
            22,
        )
        .unwrap();
    assert_eq!(runtime.state().unwrap().0, 0);

    for pressed in [true, false] {
        interactions
            .handle_event(
                &mut runtime,
                PlatformEvent::PointerButton {
                    window,
                    button: PointerButton::Primary,
                    pressed,
                    position: Point::new(Px(5.0), Px(5.0)),
                },
                30,
            )
            .unwrap();
    }
    assert_eq!(runtime.state().unwrap().0, 10);
}

/// Picks the later painted interactive sibling through PD-02's block hit index.
#[test]
fn reverse_paint_order_selects_topmost_overlapping_interactive_sibling() {
    let (_kernel, _scope, bottom, top, _styles, _palette, pipeline) = hit_fixture();
    assert_ne!(bottom, top);
    assert_eq!(
        pipeline.hit_test(Point::new(Px(5.0), Px(5.0)), ScaleFactor::STANDARD_1X),
        Some(top)
    );
}

/// Rejects disabled and modal-occluded targets before a pointer capture can begin.
#[test]
fn disabled_and_modal_occlusion_reject_pointer_capture() {
    let window = WindowId::from_raw((1_u64 << 32) | 1);
    let scope = ScopeId::from_raw((1_u64 << 32) | 3);
    let node = NodeId::from_raw((1_u64 << 32) | 4);
    let path = kpui_base::FocusPath::new(
        scope,
        vec![LocalNodeKey::semantic(NodeKey::from_str("background"))].into_boxed_slice(),
    );
    let target = kpui_base::FocusTarget::new(window, node, path);
    let mut interaction = InteractionRuntime::default();
    assert!(interaction.register_focus_target(window, target, FocusPolicy::TabStop));
    let state = interaction.window_state_mut(window);
    assert!(state.set_disabled(window, node, true));
    assert!(!state.begin_press(window, node, PointerButton::Primary));
    assert!(state.set_disabled(window, node, false));

    let modal_root = kpui_base::FocusPath::new(
        scope,
        vec![LocalNodeKey::semantic(NodeKey::from_str("modal"))].into_boxed_slice(),
    );
    state.push_modal(window, kpui_base::FocusTrap::new(modal_root), None);
    assert!(!state.can_press(window, node));
    assert!(!state.begin_press(window, node, PointerButton::Primary));
}

/// Cancels a release outside and clears active state after native capture loss.
#[test]
fn captured_button_release_outside_and_lost_capture_never_click() {
    let window = WindowId::from_raw((1_u64 << 32) | 2);
    let node = NodeId::from_raw((1_u64 << 32) | 5);
    let mut state = WindowInteractionState::default();

    assert!(state.begin_press(window, node, PointerButton::Primary));
    state.update_capture(window, None);
    assert_eq!(state.release(window, PointerButton::Primary, None), None);
    assert!(!state.is_captured(window));
    assert!(!state.button_is_active(node));

    assert!(state.begin_press(window, node, PointerButton::Primary));
    assert!(state.cancel_capture(window));
    assert!(!state.is_captured(window));
    assert!(!state.button_is_active(node));
    assert_eq!(
        state.release(window, PointerButton::Primary, Some(node)),
        None
    );
}

/// Carries wheel routing from the hit node through its committed parent chain.
#[test]
fn wheel_route_chain_reaches_parent_containers() {
    let (kernel, _scope, _bottom, top, _styles, _palette, _pipeline) = hit_fixture();
    let chain = ancestor_chain(&kernel, top);
    assert_eq!(chain.first(), Some(&top));
    assert!(chain.len() >= 2);
    assert_eq!(
        kernel.node(chain[1]).map(|view| view.kind()),
        Some(kpui_kernel::SlotKind::Container)
    );
}
