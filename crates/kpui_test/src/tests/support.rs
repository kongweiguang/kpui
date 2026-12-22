// @author kongweiguang

//! Small domain and component app used to exercise the public `TestHost` contract.

use crate::{RuntimeView, TestApplication, TestContext, TestError, TestEvent};
use kpui_kernel::{
    ComponentDriver, ComponentError, ComponentId, DomainHandle, Effect, MountCtx, ReadCtx,
    ReduceError, Route, SlotWriter, StoreState, Tx, UnmountCtx, ValueState,
};
use kpui_types::{NodeId, NodeKey, RowKey, StyleId, TopicId};

const ROOT_KEY: NodeKey = NodeKey::from_str("test/root");
const ROW_VALUE_KEY: NodeKey = NodeKey::from_str("test/row-value");
const COMPONENT_KEY: NodeKey = NodeKey::from_str("test/component");
const DOMAIN_TOPIC: TopicId = TopicId(11);
const COMPONENT_TOPIC: TopicId = TopicId(12);

/// Increments the domain and records both its narrow topic and deferred effect.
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

/// Decodes a route payload as the domain's increment message.
fn decode_increment(payload: u64) -> u64 {
    payload
}

/// Stateful counter driver whose local value has an explicit checkpoint contract.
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

    /// Emits a stable component-owned text record for driver conformance coverage.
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

/// Cloneable checkpoint bundle for a domain and mounted component state.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct CounterSnapshot {
    domain: u64,
    component: u64,
}

/// Application state with one real domain, route, and mounted component driver.
#[derive(Debug)]
pub(super) struct CounterApp {
    domain_value: u64,
    component_seed: u64,
    domain: Option<DomainHandle<ValueState<u64>, u64>>,
    route: Option<Route<u64>>,
    driver: Option<ComponentId<CounterDriver>>,
    component_node: Option<NodeId>,
}

impl CounterApp {
    /// Creates the app with its initial domain and component values.
    pub(super) fn new(domain_value: u64, component_seed: u64) -> Self {
        Self {
            domain_value,
            component_seed,
            domain: None,
            route: None,
            driver: None,
            component_node: None,
        }
    }

    /// Returns the canonical component slot path used by the runtime node index.
    pub(super) fn component_path() -> String {
        format!("root/key:{:016x}/key:{:016x}", ROOT_KEY.0, COMPONENT_KEY.0)
    }
}

impl TestApplication for CounterApp {
    type Snapshot = CounterSnapshot;

    /// Registers all typed owners and a replay-visible mount effect.
    fn initialize(&mut self, context: &mut TestContext<'_>) -> Result<(), TestError> {
        context.enqueue_effect(Effect::new(10, self.domain_value));
        let registry = context.registry_mut();
        let domain = registry
            .domain(ValueState(self.domain_value), reduce_counter)
            .map_err(|_| TestError::ApplicationSetup)?;
        let route = registry
            .route(domain.mailbox(), decode_increment)
            .map_err(|_| TestError::ApplicationSetup)?;
        let driver = registry
            .component::<CounterDriver>()
            .map_err(|_| TestError::ApplicationSetup)?;
        self.domain = Some(domain);
        self.route = Some(route);
        self.driver = Some(driver);
        Ok(())
    }

    /// Applies domain, component, effect, and budget probe events.
    fn dispatch(
        &mut self,
        event: &TestEvent,
        context: &mut TestContext<'_>,
    ) -> Result<(), TestError> {
        let TestEvent::User { kind, value } = event else {
            return Ok(());
        };
        match *kind {
            0 => self.dispatch_domain(*value, context),
            1 => self.dispatch_component(*value, context),
            2 => {
                context.enqueue_effect(Effect::new(30, *value));
                Ok(())
            }
            3 => {
                let metrics = context.metrics_mut();
                metrics.add_measured_nodes((*value as u32).min(100));
                metrics.add_steady_alloc_bytes(value % 4096);
                metrics.add_stale_ids((value % 2) as u32);
                Ok(())
            }
            _ => Ok(()),
        }
    }

    /// Captures real domain and component values through their `StoreState` contracts.
    fn checkpoint(&self, runtime: &RuntimeView<'_>) -> Self::Snapshot {
        let domain = self
            .domain
            .and_then(|handle| runtime.registry().read_domain(handle).ok())
            .map_or(self.domain_value, |state| state.checkpoint());
        let component = self
            .driver
            .zip(self.component_node)
            .and_then(|(driver, node)| runtime.registry().component_state(driver, node).ok())
            .map_or(self.component_seed, |state| state.checkpoint());
        CounterSnapshot { domain, component }
    }

    /// Reconstructs fresh state values from explicit `StoreState` checkpoints.
    fn reconstruct(snapshot: &Self::Snapshot) -> Result<Self, TestError> {
        let domain_value = ValueState::reconstruct(&snapshot.domain).0;
        let component_seed = ValueState::reconstruct(&snapshot.component).0;
        Ok(Self::new(domain_value, component_seed))
    }

    /// Emits nested semantic and row identities with committed text and action bindings.
    fn emit(&self, read: &ReadCtx, writer: &mut SlotWriter) {
        if let Some(domain) = self.domain {
            read.record_domain_topic(domain, DOMAIN_TOPIC);
        }
        writer.begin_container(ROOT_KEY, StyleId::DEFAULT);
        writer.row(RowKey::new(7).unwrap(), StyleId::DEFAULT, |row| {
            let text = format!(
                "domain={}; component={}",
                self.domain_value, self.component_seed
            );
            row.text(ROW_VALUE_KEY, &text);
            if let Some(route) = self.route {
                row.on_click(route.bind(self.domain_value));
            }
        });
        if let Some(driver) = self.driver {
            writer.component(COMPONENT_KEY, driver, self.component_seed);
        }
        writer.end();
    }

    /// Keeps the component's retained node handle across subsequent dispatches.
    fn on_commit(&mut self, runtime: &RuntimeView<'_>) {
        self.component_node = runtime.node_for_path(&Self::component_path());
    }
}

impl CounterApp {
    /// Runs one real Registry domain transaction and transfers its deferred effects.
    fn dispatch_domain(
        &mut self,
        amount: u64,
        context: &mut TestContext<'_>,
    ) -> Result<(), TestError> {
        let Some(domain) = self.domain else {
            return Err(TestError::ApplicationSetup);
        };
        let effects = context
            .registry_mut()
            .dispatch(domain, amount)
            .map_err(|_| TestError::ApplicationSetup)?
            .effects()
            .to_vec();
        self.domain_value = self.domain_value.saturating_add(amount);
        for effect in effects {
            context.enqueue_effect(effect);
        }
        Ok(())
    }

    /// Runs one typed `ComponentDriver` update and transfers its deferred effects.
    fn dispatch_component(
        &mut self,
        amount: u64,
        context: &mut TestContext<'_>,
    ) -> Result<(), TestError> {
        let (Some(driver), Some(node)) = (self.driver, self.component_node) else {
            return Err(TestError::ApplicationSetup);
        };
        let effects = context
            .registry_mut()
            .update_component::<CounterDriver>(driver, node, amount)
            .map_err(|_| TestError::ApplicationSetup)?;
        for effect in effects {
            context.enqueue_effect(effect);
        }
        self.component_seed = self.component_seed.saturating_add(amount);
        Ok(())
    }
}
