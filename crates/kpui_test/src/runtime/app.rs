// @author kongweiguang

//! Application capability traits and immutable host views.

use crate::budget::FrameMetrics;
use crate::clock::ManualClock;
use crate::config::TestError;
use crate::effects::{DeterministicEffectQueue, ExecutionMode};
use crate::events::TestEvent;
use kpui_kernel::{Effect, Kernel, ReadCtx, Registry, SlotWriter};
use kpui_style::StyleTable;
use kpui_types::{NodeId, ScopeId};
use std::collections::{BTreeMap, BTreeSet};

/// Canonical interaction owners are stored as logical paths, not physical node handles.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct InteractionState {
    focus: Option<String>,
    capture: Option<String>,
    hover: Option<String>,
    active: BTreeSet<String>,
}

impl InteractionState {
    /// Sets or clears the focused canonical node path.
    pub fn set_focus(&mut self, path: Option<String>) {
        self.focus = path;
    }

    /// Sets or clears the pointer capture owner path.
    pub fn set_capture(&mut self, path: Option<String>) {
        self.capture = path;
    }

    /// Sets or clears the current pointer hover path.
    pub fn set_hover(&mut self, path: Option<String>) {
        self.hover = path;
    }

    /// Marks a canonical node path active or inactive.
    pub fn set_active(&mut self, path: impl Into<String>, active: bool) {
        let path = path.into();
        if active {
            self.active.insert(path);
        } else {
            self.active.remove(&path);
        }
    }

    /// Returns the focused logical path.
    #[must_use]
    pub fn focus(&self) -> Option<&str> {
        self.focus.as_deref()
    }

    /// Returns the pointer capture owner path.
    #[must_use]
    pub fn capture(&self) -> Option<&str> {
        self.capture.as_deref()
    }

    /// Returns the current pointer hover path.
    #[must_use]
    pub fn hover(&self) -> Option<&str> {
        self.hover.as_deref()
    }

    /// Returns active pressed paths in stable lexical order.
    #[must_use = "active paths identify currently pressed controls"]
    pub fn active(&self) -> impl Iterator<Item = &str> {
        self.active.iter().map(String::as_str)
    }
}

/// Mutable capabilities supplied to initialization and event handlers.
pub struct TestContext<'a> {
    pub(super) registry: &'a mut Registry,
    pub(super) styles: &'a mut StyleTable,
    pub(super) effects: &'a mut DeterministicEffectQueue,
    pub(super) clock: &'a mut ManualClock,
    pub(super) interaction: &'a mut InteractionState,
    pub(super) metrics: &'a mut FrameMetrics,
    pub(super) root_scope: ScopeId,
    pub(super) mode: ExecutionMode,
}

impl core::fmt::Debug for TestContext<'_> {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("TestContext")
            .field("root_scope", &self.root_scope)
            .field("mode", &self.mode)
            .finish_non_exhaustive()
    }
}

impl TestContext<'_> {
    /// Returns the active execution mode so initialization can avoid replay-only work.
    #[must_use]
    pub const fn mode(&self) -> ExecutionMode {
        self.mode
    }

    /// Returns the root scope owned by this test runtime.
    #[must_use]
    pub const fn root_scope(&self) -> ScopeId {
        self.root_scope
    }

    /// Provides mutable access to the runtime's real typed registry.
    pub fn registry_mut(&mut self) -> &mut Registry {
        self.registry
    }

    /// Provides mutable access to the shared style table for deterministic test fixtures.
    pub fn style_table_mut(&mut self) -> &mut StyleTable {
        self.styles
    }

    /// Provides mutable access to deterministic virtual time.
    pub fn clock_mut(&mut self) -> &mut ManualClock {
        self.clock
    }

    /// Provides mutable access to logical interaction ownership.
    pub fn interaction_mut(&mut self) -> &mut InteractionState {
        self.interaction
    }

    /// Provides the active frame counters for app-owned measurement probes.
    pub fn metrics_mut(&mut self) -> &mut FrameMetrics {
        self.metrics
    }

    /// Queues an effect or drops it before execution during read-only replay.
    pub fn enqueue_effect(&mut self, effect: Effect) {
        self.effects.enqueue(effect);
    }
}

/// Read-only runtime view used to checkpoint application and component state.
pub struct RuntimeView<'a> {
    pub(super) kernel: &'a Kernel,
    pub(super) registry: &'a Registry,
    pub(super) clock: &'a ManualClock,
    pub(super) interaction: &'a InteractionState,
    pub(super) node_paths: &'a BTreeMap<String, NodeId>,
    pub(super) root_scope: ScopeId,
    pub(super) mode: ExecutionMode,
}

impl core::fmt::Debug for RuntimeView<'_> {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("RuntimeView")
            .field("root_scope", &self.root_scope)
            .field("mode", &self.mode)
            .field("known_nodes", &self.node_paths.len())
            .finish_non_exhaustive()
    }
}

impl RuntimeView<'_> {
    /// Returns the actual committed kernel for state-aware application checkpoints.
    #[must_use]
    pub const fn kernel(&self) -> &Kernel {
        self.kernel
    }

    /// Returns the registry containing domains, routes, subscriptions, and components.
    #[must_use]
    pub const fn registry(&self) -> &Registry {
        self.registry
    }

    /// Returns the root committed scope.
    #[must_use]
    pub const fn root_scope(&self) -> ScopeId {
        self.root_scope
    }

    /// Returns deterministic virtual time.
    #[must_use]
    pub const fn clock(&self) -> &ManualClock {
        self.clock
    }

    /// Returns interaction owners by canonical logical paths.
    #[must_use]
    pub const fn interaction(&self) -> &InteractionState {
        self.interaction
    }

    /// Resolves a committed logical path to its current physical node identity.
    #[must_use]
    pub fn node_for_path(&self, path: &str) -> Option<NodeId> {
        self.node_paths.get(path).copied()
    }

    /// Returns the active runtime mode.
    #[must_use]
    pub const fn mode(&self) -> ExecutionMode {
        self.mode
    }
}

/// Application adapter driven by real kernel commits and a fresh replay runtime.
pub trait TestApplication: Sized + 'static {
    /// Cloneable business and component checkpoint bundle for Oracle 1.
    type Snapshot: Clone + 'static;

    /// Registers the app's domains, routes, and component drivers in this runtime.
    fn initialize(&mut self, _context: &mut TestContext<'_>) -> Result<(), TestError> {
        Ok(())
    }

    /// Applies one synthetic event and stages any domain or immediate effects.
    fn dispatch(
        &mut self,
        event: &TestEvent,
        context: &mut TestContext<'_>,
    ) -> Result<(), TestError>;

    /// Restores mounted component checkpoints into exact live node identities during replay.
    fn restore_components(
        &mut self,
        _registry: &mut Registry,
        _kernel: &Kernel,
        _root_scope: ScopeId,
    ) -> Result<(), TestError> {
        Ok(())
    }

    /// Captures app state, using `StoreState::checkpoint` for owned domain and driver values.
    fn checkpoint(&self, runtime: &RuntimeView<'_>) -> Self::Snapshot;

    /// Builds a fresh app instance from the saved state bundle.
    fn reconstruct(snapshot: &Self::Snapshot) -> Result<Self, TestError>;

    /// Emits one declarative root scope and records its `(domain, topic)` subscriptions.
    fn emit(&self, read: &ReadCtx, writer: &mut SlotWriter);

    /// Observes a committed frame so the app can retain logical component-node handles.
    fn on_commit(&mut self, _runtime: &RuntimeView<'_>) {}
}
