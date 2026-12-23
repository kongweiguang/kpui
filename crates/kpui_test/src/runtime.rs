// @author kongweiguang

//! Generic deterministic application boundary and ownership of the real headless runtime.

mod app;
mod frame;
pub(crate) mod paths;

use crate::budget::FrameMetrics;
use crate::clock::{ClockAdvance, ManualClock};
use crate::config::{TestConfig, TestError};
use crate::effects::{DeterministicEffectQueue, ExecutionMode};
use crate::events::TestEvent;
use crate::runtime::frame::FrameState;
pub use app::{InteractionState, RuntimeView, TestApplication, TestContext};
use kpui::platform::MockPlatformHost;
use kpui_diagnostics::DiagnosticReport;
#[cfg(test)]
use kpui_kernel::SubscriptionKey;
use kpui_kernel::{ComponentDriver, ComponentId, Kernel, ReadCtx, Registry, SlotWriter};
use kpui_text_portable::PinnedPortableTextBackend;
use kpui_types::{NodeId, Revision, ScopeId};
use paths::canonical_slot_paths;
use std::collections::BTreeMap;

/// Fully owned headless runtime with deterministic clock, effects, platform, and text backend.
pub struct TestRuntime<A: TestApplication> {
    config: TestConfig,
    app: A,
    kernel: Kernel,
    registry: Registry,
    platform: MockPlatformHost,
    text_backend: PinnedPortableTextBackend,
    root_scope: ScopeId,
    clock: ManualClock,
    effects: DeterministicEffectQueue,
    interaction: InteractionState,
    node_ids: Vec<NodeId>,
    node_paths: BTreeMap<String, NodeId>,
    frame_state: FrameState,
    diagnostics: DiagnosticReport,
    frame_index: u64,
    last_metrics: FrameMetrics,
    mode: ExecutionMode,
    #[cfg(test)]
    skip_next_commit: bool,
    #[cfg(test)]
    drop_subscription_once: Option<SubscriptionKey>,
}

impl<A: TestApplication> core::fmt::Debug for TestRuntime<A> {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("TestRuntime")
            .field("root_scope", &self.root_scope)
            .field("frame_index", &self.frame_index)
            .field("mode", &self.mode)
            .field("node_count", &self.node_paths.len())
            .finish_non_exhaustive()
    }
}

impl<A: TestApplication> TestRuntime<A> {
    /// Creates a live world and performs its first committed emission.
    pub fn new(config: TestConfig, app: A) -> Result<Self, TestError> {
        Self::create(
            config,
            app,
            ExecutionMode::Live,
            ManualClock::new(),
            InteractionState::default(),
        )
    }

    /// Builds an independent replay world from reconstructed app state and copied logical inputs.
    pub(crate) fn replay(
        config: TestConfig,
        app: A,
        clock: ManualClock,
        interaction: InteractionState,
    ) -> Result<Self, TestError> {
        let mut runtime = Self::create(
            config,
            app,
            ExecutionMode::ReadOnlyReplay,
            clock,
            interaction,
        )?;
        {
            let Self {
                app,
                kernel,
                registry,
                root_scope,
                ..
            } = &mut runtime;
            app.restore_components(registry, kernel, *root_scope)?;
        }
        Ok(runtime)
    }

    /// Creates owned subsystems and initializes the app through the same commit path.
    fn create(
        config: TestConfig,
        app: A,
        mode: ExecutionMode,
        clock: ManualClock,
        interaction: InteractionState,
    ) -> Result<Self, TestError> {
        config.validate()?;
        let text_backend =
            PinnedPortableTextBackend::new().map_err(|_| TestError::TextBackendUnavailable)?;
        let mut kernel = Kernel::new();
        let registry = Registry::new();
        let root_scope = kernel
            .create_scope_for_registry(Some(registry.registry_id()))
            .map_err(TestError::Reconcile)?;
        let mut runtime = Self {
            config,
            app,
            kernel,
            registry,
            platform: MockPlatformHost::new(),
            text_backend,
            root_scope,
            clock,
            effects: DeterministicEffectQueue::new(mode),
            interaction,
            node_ids: Vec::new(),
            node_paths: BTreeMap::new(),
            frame_state: FrameState::default(),
            diagnostics: DiagnosticReport::new(),
            frame_index: 0,
            last_metrics: FrameMetrics::new(),
            mode,
            #[cfg(test)]
            skip_next_commit: false,
            #[cfg(test)]
            drop_subscription_once: None,
        };
        runtime.initialize_and_emit()?;
        Ok(runtime)
    }

    /// Initializes registry owners and publishes the first committed slot chunk.
    fn initialize_and_emit(&mut self) -> Result<(), TestError> {
        let mut metrics = FrameMetrics::new();
        {
            let mut context = TestContext {
                registry: &mut self.registry,
                styles: self.frame_state.styles_mut(),
                effects: &mut self.effects,
                clock: &mut self.clock,
                interaction: &mut self.interaction,
                metrics: &mut metrics,
                root_scope: self.root_scope,
                mode: self.mode,
            };
            self.app.initialize(&mut context)?;
        }
        self.emit_and_commit(&mut metrics)?;
        self.last_metrics = metrics;
        Ok(())
    }

    /// Dispatches one event, commits its emitted scope, and returns frame measurements.
    pub(crate) fn dispatch_event(&mut self, event: &TestEvent) -> Result<FrameMetrics, TestError> {
        let due_timers = match event {
            TestEvent::ClockAdvanced { millis } => self
                .clock
                .advance_ms(*millis)
                .map_err(|_| TestError::ClockOverflow)?
                .fired()
                .to_vec(),
            _ => Vec::new(),
        };
        self.update_runtime_inputs(event);
        let mut metrics = FrameMetrics::new();
        {
            let mut context = TestContext {
                registry: &mut self.registry,
                styles: self.frame_state.styles_mut(),
                effects: &mut self.effects,
                clock: &mut self.clock,
                interaction: &mut self.interaction,
                metrics: &mut metrics,
                root_scope: self.root_scope,
                mode: self.mode,
            };
            self.app.dispatch(event, &mut context)?;
            for timer in due_timers {
                self.app
                    .dispatch(&TestEvent::TimerFired(timer), &mut context)?;
            }
        }
        self.emit_and_commit(&mut metrics)?;
        self.frame_index = self.frame_index.saturating_add(1);
        self.last_metrics = metrics;
        Ok(metrics)
    }

    /// Emits the app state into the real kernel and replaces its committed subscriptions.
    fn emit_and_commit(&mut self, metrics: &mut FrameMetrics) -> Result<(), TestError> {
        let scope = self.root_scope;
        let read = ReadCtx::new(scope, Revision(self.frame_index.saturating_add(1)));
        let mut writer = SlotWriter::for_registry(self.registry.registry_id());
        self.app.emit(&read, &mut writer);
        let subscriptions = read.take_subscriptions();
        let candidate = writer.finish().map_err(TestError::Emission)?;
        #[cfg(test)]
        let subscriptions = {
            let mut subscriptions = subscriptions;
            if let Some(missing) = self.drop_subscription_once.take() {
                subscriptions.retain(|key| *key != missing);
            }
            subscriptions
        };
        #[cfg(test)]
        if self.skip_next_commit {
            self.skip_next_commit = false;
            metrics.add_emitted_scopes(1);
            return Ok(());
        }
        let (inserted, effects) = {
            let Self {
                kernel, registry, ..
            } = self;
            let committed = registry
                .reconcile_components(kernel, scope, candidate)
                .map_err(TestError::Reconcile)?;
            (
                committed.delta().inserted().to_vec(),
                committed.effects().to_vec(),
            )
        };
        self.registry
            .replace_scope_subscriptions(scope, &subscriptions);
        for effect in effects {
            self.effects.enqueue(effect);
        }
        self.refresh_node_paths(inserted);
        self.normalize_interaction();
        self.frame_state.project(
            &self.kernel,
            &self.config,
            &self.interaction,
            &self.node_paths,
            &self.text_backend,
        )?;
        metrics.add_emitted_scopes(1);
        self.notify_commit();
        Ok(())
    }

    /// Refreshes logical path ownership after persistent kernel node identities change.
    fn refresh_node_paths(&mut self, inserted: Vec<NodeId>) {
        for node in inserted {
            if !self.node_ids.contains(&node) {
                self.node_ids.push(node);
            }
        }
        self.node_ids
            .retain(|node| self.kernel.is_node_alive(*node));
        self.node_paths.clear();
        let Some(slots) = self.kernel.committed_scope_slots(self.root_scope) else {
            return;
        };
        let paths = canonical_slot_paths(slots, "root");
        for node in &self.node_ids {
            let Some(meta) = self.kernel.node(*node) else {
                continue;
            };
            if meta.scope() != self.root_scope {
                continue;
            }
            if let Some(Some(path)) = paths.get(usize::from(meta.slot_index())) {
                self.node_paths.insert(path.clone(), *node);
            }
        }
    }

    /// Calls the app commit hook after the path map reflects published identities.
    fn notify_commit(&mut self) {
        let Self {
            app,
            kernel,
            registry,
            clock,
            interaction,
            node_paths,
            root_scope,
            mode,
            ..
        } = self;
        let view = RuntimeView {
            kernel,
            registry,
            clock,
            interaction,
            node_paths,
            root_scope: *root_scope,
            mode: *mode,
        };
        app.on_commit(&view);
    }

    /// Returns the validated host configuration.
    #[must_use]
    pub const fn config(&self) -> &TestConfig {
        &self.config
    }

    /// Returns the immutable application adapter.
    #[must_use]
    pub const fn app(&self) -> &A {
        &self.app
    }

    /// Returns the mutable application adapter.
    pub fn app_mut(&mut self) -> &mut A {
        &mut self.app
    }

    /// Returns a read-only view for application checkpointing.
    #[must_use]
    pub fn view(&self) -> RuntimeView<'_> {
        RuntimeView {
            kernel: &self.kernel,
            registry: &self.registry,
            clock: &self.clock,
            interaction: &self.interaction,
            node_paths: &self.node_paths,
            root_scope: self.root_scope,
            mode: self.mode,
        }
    }

    /// Returns the live retained kernel.
    #[must_use]
    pub const fn kernel(&self) -> &Kernel {
        &self.kernel
    }

    /// Returns the typed registry.
    #[must_use]
    pub const fn registry(&self) -> &Registry {
        &self.registry
    }

    /// Returns the mock platform host.
    #[must_use]
    pub const fn platform(&self) -> &MockPlatformHost {
        &self.platform
    }

    /// Returns the pinned portable text backend.
    #[must_use]
    pub const fn text_backend(&self) -> &PinnedPortableTextBackend {
        &self.text_backend
    }

    /// Returns deterministic virtual time.
    #[must_use]
    pub const fn clock(&self) -> &ManualClock {
        &self.clock
    }

    /// Returns mutable virtual time for timer setup.
    pub fn clock_mut(&mut self) -> &mut ManualClock {
        &mut self.clock
    }

    /// Advances time without sleeping and returns the due timers.
    pub fn advance_clock_ms(&mut self, millis: u64) -> Result<ClockAdvance, TestError> {
        self.clock
            .advance_ms(millis)
            .map_err(|_| TestError::ClockOverflow)
    }

    /// Returns the deterministic immediate effect queue.
    #[must_use]
    pub const fn effects(&self) -> &DeterministicEffectQueue {
        &self.effects
    }

    /// Provides mutable access to effect handler setup and counters.
    pub fn effects_mut(&mut self) -> &mut DeterministicEffectQueue {
        &mut self.effects
    }

    /// Returns canonical focus, capture, hover, and active interaction state.
    #[must_use]
    pub const fn interaction(&self) -> &InteractionState {
        &self.interaction
    }

    /// Returns the root scope identity.
    #[must_use]
    pub const fn root_scope(&self) -> ScopeId {
        self.root_scope
    }

    /// Returns the latest frame measurements.
    #[must_use]
    pub const fn last_metrics(&self) -> FrameMetrics {
        self.last_metrics
    }

    /// Returns the monotonically increasing host frame index.
    #[must_use]
    pub const fn frame_index(&self) -> u64 {
        self.frame_index
    }

    /// Returns the diagnostic records captured by this runtime.
    #[must_use]
    pub const fn diagnostics(&self) -> &DiagnosticReport {
        &self.diagnostics
    }

    /// Appends one diagnostic produced by an app or a fault injector.
    pub fn record_diagnostic(&mut self, diagnostic: kpui_diagnostics::Diagnostic) {
        self.diagnostics.push(diagnostic);
    }

    /// Returns the replay mode used by this runtime.
    #[must_use]
    pub const fn mode(&self) -> ExecutionMode {
        self.mode
    }

    /// Exposes typed driver registration through the runtime's owned registry.
    pub fn register_component<D: ComponentDriver>(
        &mut self,
    ) -> Result<ComponentId<D>, kpui_kernel::RegisterError> {
        self.registry.component::<D>()
    }

    /// Injects a missing subscription for one commit in module regression tests.
    #[cfg(test)]
    pub(crate) fn drop_subscription_once(&mut self, key: SubscriptionKey) {
        self.drop_subscription_once = Some(key);
    }

    /// Leaves the next emitted candidate uncommitted to model a false identical-skip result.
    #[cfg(test)]
    pub(crate) fn skip_next_commit(&mut self) {
        self.skip_next_commit = true;
    }
}
