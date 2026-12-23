// @author kongweiguang

//! Shared application engine ownership across window-specific desktop state.

#![deny(unsafe_code)]

use crate::application::{AppSetup, Application};
use crate::runtime::{RuntimeError, SignalValues};
use crate::style::StyleTable;
use kpui_kernel::{DomainHandle, Kernel, PhaseGuard, Registry, TransferRequest};
use kpui_style::Palette;
use kpui_types::{ScopeId, SignalId};

/// Application-wide state shared by every desktop window and emitted scope.
pub struct EngineCore<A: Application> {
    pub(crate) application: A,
    pub(crate) domain: DomainHandle<A::State, A::Message>,
    pub(crate) routes: A::Routes,
    pub(crate) kernel: Kernel,
    pub(crate) registry: Registry,
    pub(crate) styles: StyleTable,
    pub(crate) palette: Palette,
    pub(crate) phases: PhaseGuard,
    pub(crate) signals: SignalValues,
}

impl<A: Application> core::fmt::Debug for EngineCore<A> {
    fn fmt(&self, formatter: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        formatter
            .debug_struct("EngineCore")
            .field("kernel", &self.kernel)
            .field("registry", &self.registry)
            .field("phase", &self.phases.current())
            .finish_non_exhaustive()
    }
}

impl<A: Application> EngineCore<A> {
    /// Registers the application's one shared state domain, routes, signals, and style table.
    pub fn new(mut application: A) -> Result<Self, RuntimeError> {
        let mut registry = Registry::new();
        let domain = registry
            .domain(application.initial_state(), A::reducer())
            .map_err(RuntimeError::Register)?;
        let mut signals = SignalValues::default();
        let mut styles = StyleTable::new();
        let routes = {
            let mut setup = AppSetup::new(&mut registry, domain, &mut signals, &mut styles);
            application
                .register(&mut setup)
                .map_err(RuntimeError::Register)?
        };
        Ok(Self {
            application,
            domain,
            routes,
            kernel: Kernel::new(),
            registry,
            styles,
            palette: Palette::dark_default(),
            phases: PhaseGuard::new(),
            signals,
        })
    }

    /// Creates a scope registered against this engine's route registry.
    pub fn create_scope(&mut self) -> Result<ScopeId, RuntimeError> {
        self.kernel
            .create_scope_for_registry(Some(self.registry.registry_id()))
            .map_err(RuntimeError::Reconcile)
    }

    /// Atomically updates mount declarations and parent links for one transfer request.
    pub fn transfer_scope(&mut self, request: TransferRequest) -> Result<(), RuntimeError> {
        self.kernel
            .transfer_mounted_scope(request)
            .map_err(RuntimeError::Reconcile)
    }

    /// Returns the registered application and its shared initial configuration.
    #[must_use]
    pub const fn application(&self) -> &A {
        &self.application
    }

    /// Returns the routes shared by all windows.
    #[must_use]
    pub const fn routes(&self) -> &A::Routes {
        &self.routes
    }

    /// Reads the authoritative application state shared by every window.
    pub fn state(&self) -> Result<&A::State, RuntimeError> {
        self.registry
            .read_domain(self.domain)
            .map_err(RuntimeError::Reduce)
    }

    /// Returns the shared retained kernel.
    #[must_use]
    pub const fn kernel(&self) -> &Kernel {
        &self.kernel
    }

    /// Returns mutable access for coordinated emit and reconcile work.
    pub fn kernel_mut(&mut self) -> &mut Kernel {
        &mut self.kernel
    }

    /// Returns the shared registry for reducers, routes, and components.
    #[must_use]
    pub const fn registry(&self) -> &Registry {
        &self.registry
    }

    /// Returns the current scheduler phase guard.
    #[must_use]
    pub const fn phase_guard(&self) -> &PhaseGuard {
        &self.phases
    }

    /// Returns the shared style table.
    #[must_use]
    pub const fn style_table(&self) -> &StyleTable {
        &self.styles
    }

    /// Returns the palette shared by every desktop window.
    #[must_use]
    pub const fn palette(&self) -> &Palette {
        &self.palette
    }

    /// Copies the currently registered signal values for frame projection.
    #[must_use]
    pub fn signal_values(&self) -> Vec<(SignalId, f32)> {
        self.signals.snapshot()
    }
}
