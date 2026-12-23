// @author kongweiguang

//! Multi-domain, multi-instance app fixture used by all three oracle suites.

use crate::{RuntimeView, TestApplication, TestContext, TestError, TestEvent};
use kpui_kernel::{
    ComponentDriver, ComponentError, ComponentId, DomainHandle, Effect, MountCtx, ReadCtx,
    ReduceError, Route, SlotWriter, StoreState, Tx, UnmountCtx, ValueState,
};
use kpui_types::{NodeId, NodeKey, RowKey, SignalId, StyleId, TopicId};

const ROOT_KEY: NodeKey = NodeKey::from_str("test/root");
const SEMANTIC_SEVEN: NodeKey = NodeKey(7);
const ROW_VALUE_KEY: NodeKey = NodeKey::from_str("test/row-value");
const COMPONENT_FIRST_KEY: NodeKey = NodeKey::from_str("test/component-first");
const COMPONENT_SECOND_KEY: NodeKey = NodeKey::from_str("test/component-second");
const DOMAIN_TOPIC: TopicId = TopicId(11);
const COMPONENT_TOPIC: TopicId = TopicId(12);
const SECOND_DOMAIN_TOPIC: TopicId = TopicId(13);

/// Increments the first domain and queues its declared topic and deterministic effect.
fn reduce_counter(
    state: &mut ValueState<u64>,
    amount: u64,
    tx: &mut Tx,
) -> Result<(), ReduceError> {
    state.0 = state.0.saturating_add(amount);
    tx.changed(DOMAIN_TOPIC);
    tx.effect(Effect::new(11, amount));
    Ok(())
}

/// Increments the second domain under its independent topic identity.
fn reduce_secondary(
    state: &mut ValueState<u64>,
    amount: u64,
    tx: &mut Tx,
) -> Result<(), ReduceError> {
    state.0 = state.0.saturating_add(amount);
    tx.changed(SECOND_DOMAIN_TOPIC);
    tx.effect(Effect::new(12, amount));
    Ok(())
}

/// Decodes an action payload as the persistent row identity used by the test domain.
fn decode_increment(row: RowKey) -> u64 {
    row.value()
}

/// Stateful driver mounted twice in one scope with independent checkpointable values.
#[derive(Debug)]
pub(super) struct CounterDriver;

impl ComponentDriver for CounterDriver {
    type Props = u64;
    type State = ValueState<u64>;
    type Msg = u64;

    /// Builds state from the snapshot-bearing props and queues a mount effect.
    fn mount(props: &Self::Props, context: &mut MountCtx) -> Result<Self::State, ComponentError> {
        context.enqueue_effect(Effect::new(21, *props));
        Ok(ValueState(*props))
    }

    /// Updates the component value and declares its topic before commit.
    fn update(
        state: &mut Self::State,
        _props: &Self::Props,
        message: Self::Msg,
        tx: &mut Tx,
    ) -> Result<(), ComponentError> {
        state.0 = state.0.saturating_add(message);
        tx.changed(COMPONENT_TOPIC);
        tx.effect(Effect::new(22, message));
        Ok(())
    }

    /// Emits a stable text record for this exact driver instance.
    fn emit(state: &Self::State, _props: &Self::Props, _read: &ReadCtx, writer: &mut SlotWriter) {
        writer.text(
            NodeKey::from_str("test/component-value"),
            &state.0.to_string(),
        );
    }

    /// Releases the state and queues a deterministic cleanup descriptor.
    fn unmount(state: Self::State, context: &mut UnmountCtx) {
        context.enqueue_effect(Effect::new(23, state.0));
    }
}

/// Complete app checkpoint, including both same-driver instances and keyed text state.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct CounterSnapshot {
    domains: [u64; 2],
    components: [u64; 2],
    rows: Vec<u64>,
    dynamic_text: String,
}

/// Application state with two domains, two driver instances, two signals, and keyed rows.
#[derive(Debug)]
pub(super) struct CounterApp {
    domain_values: [u64; 2],
    component_values: [u64; 2],
    rows: Vec<u64>,
    dynamic_text: String,
    domains: [Option<DomainHandle<ValueState<u64>, u64>>; 2],
    route: Option<Route<RowKey>>,
    driver: Option<ComponentId<CounterDriver>>,
    component_nodes: [Option<NodeId>; 2],
    signals: [Option<SignalId>; 2],
}

impl CounterApp {
    /// Creates the deterministic app with equal-valued `key:` and `row:` identities.
    pub(super) fn new(domain_value: u64, component_seed: u64) -> Self {
        Self {
            domain_values: [domain_value, domain_value / 2],
            component_values: [component_seed, component_seed.saturating_add(1)],
            rows: vec![7, 20, 21],
            dynamic_text: "dynamic text".to_owned(),
            domains: [None, None],
            route: None,
            driver: None,
            component_nodes: [None, None],
            signals: [None, None],
        }
    }

    /// Returns the canonical path for one of the two mounted instances.
    fn component_path(index: usize) -> String {
        let key = if index == 0 {
            COMPONENT_FIRST_KEY
        } else {
            COMPONENT_SECOND_KEY
        };
        format!("root/key:{:016x}/key:{:016x}", ROOT_KEY.0, key.0)
    }

    /// Applies one local mutation to a domain selected by the deterministic event.
    fn dispatch_domain(
        &mut self,
        index: usize,
        amount: u64,
        context: &mut TestContext<'_>,
    ) -> Result<(), TestError> {
        let domain = self.domains[index].ok_or(TestError::ApplicationSetup)?;
        let effects = context
            .registry_mut()
            .dispatch(domain, amount)
            .map_err(|_| TestError::ApplicationSetup)?
            .effects()
            .to_vec();
        self.domain_values[index] = self.domain_values[index].saturating_add(amount);
        for effect in effects {
            context.enqueue_effect(effect);
        }
        Ok(())
    }

    /// Applies one typed message to the selected persistent component node.
    fn dispatch_component(
        &mut self,
        index: usize,
        amount: u64,
        context: &mut TestContext<'_>,
    ) -> Result<(), TestError> {
        let driver = self.driver.ok_or(TestError::ApplicationSetup)?;
        let node = self.component_nodes[index].ok_or(TestError::ApplicationSetup)?;
        let effects = context
            .registry_mut()
            .update_component::<CounterDriver>(driver, node, amount)
            .map_err(|_| TestError::ApplicationSetup)?;
        for effect in effects {
            context.enqueue_effect(effect);
        }
        self.component_values[index] = self.component_values[index].saturating_add(amount);
        Ok(())
    }

    /// Returns the typed handle and live node for one mounted counter instance.
    pub(super) fn component_mount(
        &self,
        index: usize,
    ) -> Option<(ComponentId<CounterDriver>, NodeId)> {
        self.driver
            .zip(self.component_nodes.get(index).copied().flatten())
    }

    /// Inserts a nonzero persistent row key without creating a duplicate sibling identity.
    fn insert_row(&mut self, key: u64, index: usize) {
        if key > 0 && !self.rows.contains(&key) {
            self.rows.insert(index.min(self.rows.len()), key);
        }
    }

    /// Removes one row by persistent business identity.
    fn remove_row(&mut self, key: u64) {
        if let Some(index) = self.rows.iter().position(|candidate| *candidate == key) {
            self.rows.remove(index);
        }
    }

    /// Moves one existing row while retaining its canonical `row:` identity.
    fn reorder_row(&mut self, from: usize, to: usize) {
        if from < self.rows.len() {
            let row = self.rows.remove(from);
            self.rows.insert(to.min(self.rows.len()), row);
        }
    }
}

impl TestApplication for CounterApp {
    type Snapshot = CounterSnapshot;

    /// Registers domains, action routing, two component instances, and two signal identities.
    fn initialize(&mut self, context: &mut TestContext<'_>) -> Result<(), TestError> {
        context.enqueue_effect(Effect::new(10, self.domain_values[0]));
        let registry = context.registry_mut();
        let primary = registry
            .domain(ValueState(self.domain_values[0]), reduce_counter)
            .map_err(|_| TestError::ApplicationSetup)?;
        let secondary = registry
            .domain(ValueState(self.domain_values[1]), reduce_secondary)
            .map_err(|_| TestError::ApplicationSetup)?;
        let route = registry
            .route(primary.mailbox(), decode_increment)
            .map_err(|_| TestError::ApplicationSetup)?;
        let driver = registry
            .component::<CounterDriver>()
            .map_err(|_| TestError::ApplicationSetup)?;
        let color_signal = registry.signal().map_err(|_| TestError::ApplicationSetup)?;
        let offset_signal = registry.signal().map_err(|_| TestError::ApplicationSetup)?;
        self.domains = [Some(primary), Some(secondary)];
        self.route = Some(route);
        self.driver = Some(driver);
        self.signals = [Some(color_signal), Some(offset_signal)];
        Ok(())
    }

    /// Applies domain, component, keyed-list, text, timer, and effect test events.
    fn dispatch(
        &mut self,
        event: &TestEvent,
        context: &mut TestContext<'_>,
    ) -> Result<(), TestError> {
        match event {
            TestEvent::MultiDomainUpdate { domain, amount } => {
                self.dispatch_domain(usize::from(*domain % 2), *amount, context)
            }
            TestEvent::ComponentMutation { instance, amount } => {
                self.dispatch_component(usize::from(*instance % 2), *amount, context)
            }
            TestEvent::KeyedInsert { key, index } => {
                self.insert_row(*key, *index as usize);
                Ok(())
            }
            TestEvent::KeyedRemove { key } => {
                self.remove_row(*key);
                Ok(())
            }
            TestEvent::KeyedReorder { from, to } => {
                self.reorder_row(*from as usize, *to as usize);
                Ok(())
            }
            TestEvent::DynamicTextUpdate(text) | TestEvent::TextInput(text) => {
                self.dynamic_text = text.clone();
                Ok(())
            }
            TestEvent::QueueEffect { tag, payload } => {
                context.enqueue_effect(Effect::new(*tag, *payload));
                Ok(())
            }
            TestEvent::TimerFired(timer) => {
                context.enqueue_effect(Effect::new(40, timer.raw()));
                Ok(())
            }
            TestEvent::User { kind, value } => self.dispatch_user(*kind, *value, context),
            _ => Ok(()),
        }
    }

    /// Restores both same-driver instances independently by their exact committed node handles.
    fn restore_components(
        &mut self,
        registry: &mut kpui_kernel::Registry,
        _kernel: &kpui_kernel::Kernel,
        _root_scope: kpui_types::ScopeId,
    ) -> Result<(), TestError> {
        let driver = self.driver.ok_or(TestError::ApplicationSetup)?;
        for index in 0..self.component_nodes.len() {
            let node = self.component_nodes[index].ok_or(TestError::ApplicationSetup)?;
            let checkpoint = ValueState(self.component_values[index]).checkpoint();
            registry
                .reconstruct_component_at::<CounterDriver>(driver, node, &checkpoint)
                .map_err(|_| TestError::ApplicationSetup)?;
        }
        Ok(())
    }

    /// Captures committed domain and component state through explicit `StoreState` checkpoints.
    fn checkpoint(&self, runtime: &RuntimeView<'_>) -> Self::Snapshot {
        let domains = [0, 1].map(|index| {
            self.domains[index]
                .and_then(|domain| runtime.registry().read_domain(domain).ok())
                .map_or(self.domain_values[index], StoreState::checkpoint)
        });
        let components = [0, 1].map(|index| {
            self.driver
                .zip(self.component_nodes[index])
                .and_then(|(driver, node)| {
                    runtime
                        .registry()
                        .component_state(driver, node)
                        .ok()
                        .map(StoreState::checkpoint)
                })
                .unwrap_or(self.component_values[index])
        });
        CounterSnapshot {
            domains,
            components,
            rows: self.rows.clone(),
            dynamic_text: self.dynamic_text.clone(),
        }
    }

    /// Reconstructs an app from checkpoint values before its fresh runtime emits slots.
    fn reconstruct(snapshot: &Self::Snapshot) -> Result<Self, TestError> {
        let mut app = Self::new(snapshot.domains[0], snapshot.components[0]);
        app.domain_values = snapshot.domains;
        app.component_values = snapshot.components;
        app.rows = snapshot.rows.clone();
        app.dynamic_text = snapshot.dynamic_text.clone();
        Ok(app)
    }

    /// Emits namespace-colliding keys, keyed rows, two components, action payloads, and signals.
    fn emit(&self, read: &ReadCtx, writer: &mut SlotWriter) {
        for (index, domain) in self.domains.iter().enumerate() {
            if let Some(domain) = domain {
                read.record_domain_topic(
                    *domain,
                    if index == 0 {
                        DOMAIN_TOPIC
                    } else {
                        SECOND_DOMAIN_TOPIC
                    },
                );
            }
        }
        writer.begin_container(ROOT_KEY, StyleId::DEFAULT);
        writer.text(SEMANTIC_SEVEN, &self.dynamic_text);
        for key in &self.rows {
            let Some(row_key) = RowKey::new(*key) else {
                continue;
            };
            writer.row(row_key, StyleId::DEFAULT, |row| {
                let text = format!(
                    "domain={}; component={}; row={key}",
                    self.domain_values[0], self.component_values[0]
                );
                row.text(ROW_VALUE_KEY, &text);
                if let Some(route) = self.route {
                    row.on_click(route.bind(row_key));
                }
            });
        }
        if let Some(driver) = self.driver {
            writer.component(COMPONENT_FIRST_KEY, driver, self.component_values[0]);
            writer.component(COMPONENT_SECOND_KEY, driver, self.component_values[1]);
        }
        for (signal, prop) in self
            .signals
            .iter()
            .zip([kpui::runtime::PROP_COLOR, kpui::runtime::PROP_OFFSET_X])
        {
            if let Some(signal) = signal {
                writer.bind_prop(kpui_kernel::PropBinding::new(*signal, 0, prop, 0));
            }
        }
        writer.end();
    }

    /// Retains both exact component-node handles after each successful reconciliation.
    fn on_commit(&mut self, runtime: &RuntimeView<'_>) {
        self.component_nodes =
            [0, 1].map(|index| runtime.node_for_path(&Self::component_path(index)));
    }
}

impl CounterApp {
    /// Preserves the original four-kind event contract used by budget and replay cases.
    fn dispatch_user(
        &mut self,
        kind: u32,
        value: u64,
        context: &mut TestContext<'_>,
    ) -> Result<(), TestError> {
        match kind {
            0 => self.dispatch_domain(0, value, context),
            1 => self.dispatch_component(0, value, context),
            2 => {
                context.enqueue_effect(Effect::new(30, value));
                Ok(())
            }
            3 => {
                let metrics = context.metrics_mut();
                metrics.add_measured_nodes((value as u32).min(100));
                metrics.add_steady_alloc_bytes(value % 4096);
                metrics.add_stale_ids((value % 2) as u32);
                Ok(())
            }
            _ => Ok(()),
        }
    }
}
