// @author kongweiguang

//! Application composition contract for typed state, closure-free actions, and scope emission.

use kpui_kernel::{
    ActionPayload, DomainHandle, Reducer, RegisterError, Registry, Route, SlotWriter, StoreState,
};
use kpui_types::ScopeId;

use crate::runtime::SignalValues;
use crate::style::StyleTable;

/// Describes one statically typed application assembled by `AppRuntime`.
pub trait Application: 'static {
    /// Authoritative application state with explicit checkpoint and reconstruction behavior.
    type State: StoreState;
    /// Message accepted by the application's synchronous reducer.
    type Message: 'static;
    /// Routes and presentation signals retained by the application after registration.
    type Routes: 'static;

    /// Creates the initial authoritative state before the first emit.
    fn initial_state(&self) -> Self::State;

    /// Registers typed action routes and signals against the application's domain.
    fn register(
        &mut self,
        setup: &mut AppSetup<'_, Self::State, Self::Message>,
    ) -> Result<Self::Routes, RegisterError>;

    /// Emits one stable scope using a concrete state and route type.
    fn emit(
        &self,
        state: &Self::State,
        routes: &Self::Routes,
        scope: ScopeId,
        writer: &mut SlotWriter,
    );

    /// Returns the monomorphic reducer function stored in the registry.
    fn reducer() -> Reducer<Self::State, Self::Message>;
}

/// Registration capabilities restricted to one application domain and runtime signal table.
#[derive(Debug)]
pub struct AppSetup<'a, S: StoreState, M: 'static> {
    registry: &'a mut Registry,
    domain: DomainHandle<S, M>,
    signals: &'a mut SignalValues,
    styles: &'a mut StyleTable,
}

impl<S: StoreState, M: 'static> AppSetup<'_, S, M> {
    /// Binds a payload decoder to this application's message domain.
    pub fn route<P: ActionPayload>(
        &mut self,
        decode: fn(P) -> M,
    ) -> Result<Route<P>, RegisterError> {
        self.registry.route(self.domain.mailbox(), decode)
    }

    /// Registers a presentation signal with its initial scalar value.
    pub fn signal(&mut self, initial: f32) -> Result<kpui_types::SignalId, RegisterError> {
        self.signals.register(self.registry, initial)
    }

    /// Interns a checked shared style during application registration.
    pub fn intern_style(
        &mut self,
        style: crate::style::StyleEntry,
    ) -> Result<kpui_types::StyleId, crate::style::StyleError> {
        self.styles.intern(style)
    }
}

impl<'a, S: StoreState, M: 'static> AppSetup<'a, S, M> {
    /// Creates the registration capability after the runtime has installed the domain.
    pub(crate) const fn new(
        registry: &'a mut Registry,
        domain: DomainHandle<S, M>,
        signals: &'a mut SignalValues,
        styles: &'a mut StyleTable,
    ) -> Self {
        Self {
            registry,
            domain,
            signals,
            styles,
        }
    }
}
