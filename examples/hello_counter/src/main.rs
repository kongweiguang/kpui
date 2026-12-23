// @author kongweiguang

//! Interactive counter using a typed route and the shared headless/native runtime.

#![allow(clippy::print_stdout, reason = "CLI / example entry point")]

use kpui::prelude::*;

const KEY_ROOT: NodeKey = NodeKey::from_str("counter/root");
const KEY_VALUE: NodeKey = NodeKey::from_str("counter/value");
const KEY_INCREMENT: NodeKey = NodeKey::from_str("counter/increment");
const KEY_SECRET: NodeKey = NodeKey::from_str("counter/secret_demo_token");

#[derive(Clone, Debug)]
struct CounterApp {
    theme: ThemeTokens,
}

impl CounterApp {
    /// Returns the theme used to seed the runtime palette.
    fn theme(&self) -> &ThemeTokens {
        &self.theme
    }
}

impl Application for CounterApp {
    type State = ValueState<i64>;
    type Message = i64;
    type Routes = Route<i64>;

    fn initial_state(&self) -> Self::State {
        ValueState(0)
    }

    fn register(
        &mut self,
        setup: &mut AppSetup<'_, Self::State, Self::Message>,
    ) -> Result<Self::Routes, kpui::kernel::RegisterError> {
        setup.route(identity_delta)
    }

    fn emit(
        &self,
        state: &Self::State,
        route: &Self::Routes,
        _scope: ScopeId,
        writer: &mut SlotWriter,
    ) {
        writer.begin_container(KEY_ROOT, StyleId::DEFAULT);
        writer.text_fmt(KEY_VALUE, format_args!("Count: {}", state.0));
        writer.text_static(KEY_INCREMENT, StyleId::DEFAULT, "Increment");
        writer.on_click(route.bind(1));
        writer.end();
        if kpui::inspect_bridge::inspect_enabled() {
            writer.text_static(KEY_SECRET, StyleId::DEFAULT, "secret_demo_token");
        }
    }

    fn reducer() -> Reducer<Self::State, Self::Message> {
        reduce_counter
    }
}

/// Keeps route payload decoding monomorphic and allocation-free.
fn identity_delta(delta: i64) -> i64 {
    delta
}

/// Applies a count change and declares the counter topic mutation.
fn reduce_counter(
    state: &mut ValueState<i64>,
    delta: i64,
    transaction: &mut Tx,
) -> Result<(), ReduceError> {
    state.0 = state.0.saturating_add(delta);
    transaction.changed(TopicId(1));
    Ok(())
}

/// Creates a runtime, seeds its theme, and commits the first application scope.
fn make_runtime<H: RuntimeHost>(
    app: CounterApp,
    host: H,
) -> Result<(AppRuntime<CounterApp, H>, ScopeId), RuntimeError> {
    let theme = app.theme().clone();
    let mut runtime = AppRuntime::new(app, host)?;
    runtime.set_palette(theme.to_palette());
    let scope = runtime.create_scope()?;
    runtime.rebuild_frame()?;
    Ok((runtime, scope))
}

fn main() -> Result<(), RuntimeError> {
    let desktop_requested = std::env::args().any(|argument| argument == "--desktop");
    let inspect_requested = std::env::args().any(|argument| argument == "--inspect-serve");
    let app = CounterApp {
        theme: ThemeTokens::dark(),
    };
    if inspect_requested && kpui::inspect_bridge::inspect_enabled() {
        let (runtime, _) = make_runtime(app, HeadlessHost::default())?;
        return kpui::inspect_bridge::serve_from_runtime(
            runtime,
            |runtime, scope, slot, action| {
                if action != "click" && action != "activate" {
                    return Err(format!("unsupported counter action {action}"));
                }
                runtime
                    .activate(scope, slot)
                    .map(|_| ())
                    .map_err(|error| error.to_string())
            },
        )
        .map_err(|_| RuntimeError::InvalidBinding);
    }
    #[cfg(windows)]
    if desktop_requested {
        let config = WindowConfig::new("KPUI Counter", Size::new(Px(640.0), Px(400.0)))
            .with_resizable(true)
            .with_custom_titlebar(true);
        let host = kpui::host::windows::WindowsRuntimeHost::new(config)?;
        let (mut runtime, _) = make_runtime(app, host)?;
        return runtime.run_until_close();
    }
    #[cfg(not(windows))]
    let _ = desktop_requested;

    let host = HeadlessHost::default();
    let (mut runtime, root) = make_runtime(app, host)?;
    runtime.activate(root, 2)?;
    let count = runtime.state()?.0;
    if count != 1 {
        return Err(RuntimeError::InvalidBinding);
    }
    println!("KPUI counter headless smoke passed: count={count}");
    Ok(())
}
