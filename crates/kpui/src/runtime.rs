// @author kongweiguang

//! Shared runtime ownership, checked configuration, and facade methods.

mod dispatch;
mod frame;
mod pipeline;
mod presentation;
mod projection;
mod snapshot;

pub use pipeline::{
    CommittedFrameInput, DerivedFrameSnapshot, FramePipeline, InteractionProjection,
};
pub(crate) use presentation::SignalValues;
pub use presentation::{PROP_COLOR, PROP_OFFSET_X, PresentationUpdate};

use kpui_kernel::{Effect, Kernel, PhaseGuard, Registry};
use kpui_scene::FramePlan;
use kpui_style::{Palette, StyleTable};
#[cfg(feature = "inspect")]
use kpui_types::NodeId;
use kpui_types::ScopeId;

use crate::application::{AppSetup, Application};
use crate::host::RuntimeHost;
use presentation::BindingIndex;

/// Shared desktop and headless runtime owning authoritative and derived UI state.
pub struct AppRuntime<A: Application, H: RuntimeHost> {
    application: A,
    host: H,
    domain: kpui_kernel::DomainHandle<A::State, A::Message>,
    routes: A::Routes,
    kernel: Kernel,
    registry: Registry,
    styles: StyleTable,
    palette: Palette,
    phases: PhaseGuard,
    signals: SignalValues,
    bindings: BindingIndex,
    scopes: Vec<ScopeId>,
    writer: kpui_kernel::SlotWriter,
    candidate: kpui_kernel::StagedChunk,
    pending_effects: Vec<Effect>,
    frame_pipeline: FramePipeline,
    scope_grid_columns: usize,
    frame_plan: FramePlan,
    metrics: FrameMetrics,
    frame_index: u64,
}

impl<A: Application, H: RuntimeHost> core::fmt::Debug for AppRuntime<A, H> {
    fn fmt(&self, formatter: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        formatter
            .debug_struct("AppRuntime")
            .field("kernel", &self.kernel)
            .field("registry", &self.registry)
            .field("scope_count", &self.scopes.len())
            .field("frame_index", &self.frame_index)
            .finish_non_exhaustive()
    }
}

impl<A: Application, H: RuntimeHost> AppRuntime<A, H> {
    /// Registers the application domain, routes, and signal table before creating scopes.
    pub fn new(mut application: A, host: H) -> Result<Self, RuntimeError> {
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
        let registry_id = registry.registry_id();
        let palette = Palette::dark_default();
        Ok(Self {
            application,
            host,
            domain,
            routes,
            kernel: Kernel::new(),
            registry,
            styles,
            palette,
            phases: PhaseGuard::new(),
            signals,
            bindings: BindingIndex::default(),
            scopes: Vec::new(),
            writer: kpui_kernel::SlotWriter::for_registry(registry_id),
            candidate: kpui_kernel::StagedChunk::with_capacity(64, 1024),
            pending_effects: Vec::new(),
            frame_pipeline: FramePipeline::default(),
            scope_grid_columns: 0,
            frame_plan: FramePlan::default(),
            metrics: FrameMetrics::default(),
            frame_index: 0,
        })
    }

    /// Enables an opt-in scope tile grid for controlled benchmark fixtures.
    #[must_use]
    pub const fn with_scope_grid(mut self, columns: usize) -> Self {
        self.scope_grid_columns = columns;
        self
    }

    /// Creates a registry-owned root scope for one independently emitted application region.
    pub fn create_scope(&mut self) -> Result<ScopeId, RuntimeError> {
        let scope = self
            .kernel
            .create_scope_for_registry(Some(self.registry.registry_id()))
            .map_err(RuntimeError::Reconcile)?;
        self.scopes.push(scope);
        Ok(scope)
    }

    /// Rebuilds all mounted scopes, then runs layout and scene planning.
    pub fn rebuild_frame(&mut self) -> Result<&FramePlan, RuntimeError> {
        frame::rebuild_frame(self)
    }

    /// Drains effects whose logical transaction committed but has not reached a successful Effects phase.
    pub fn take_pending_effects(&mut self) -> Vec<Effect> {
        core::mem::take(&mut self.pending_effects)
    }

    /// Returns the application-owned route bundle.
    #[must_use]
    pub const fn routes(&self) -> &A::Routes {
        &self.routes
    }

    /// Returns the current authoritative state.
    pub fn state(&self) -> Result<&A::State, RuntimeError> {
        self.registry
            .read_domain(self.domain)
            .map_err(RuntimeError::Reduce)
    }

    /// Replaces the palette snapshot and marks the current frame for a normal repaint rebuild.
    pub fn set_palette(&mut self, palette: Palette) {
        self.palette = palette;
        self.invalidate_derived_state();
    }

    /// Returns the retained style table used during layout and scene projection.
    #[must_use]
    pub const fn style_table(&self) -> &StyleTable {
        &self.styles
    }

    /// Returns the shared kernel with committed scope and node identities.
    #[must_use]
    pub const fn kernel(&self) -> &Kernel {
        &self.kernel
    }

    /// Returns the current stable frame plan.
    #[must_use]
    pub const fn frame_plan(&self) -> &FramePlan {
        &self.frame_plan
    }

    /// Returns current sparse projected geometry for one live persistent node.
    #[cfg(feature = "inspect")]
    pub(crate) fn projected_node_bounds(&self, node: NodeId) -> Option<[f32; 4]> {
        let bounds = self.frame_pipeline.node_bounds(node)?;
        Some([
            bounds.origin.x.0 as f32,
            bounds.origin.y.0 as f32,
            bounds.size.width.0 as f32,
            bounds.size.height.0 as f32,
        ])
    }

    /// Returns painter order directly from the canonical frame plan.
    #[must_use]
    pub fn painter_order_plan(&self) -> &[kpui_scene::RenderOp] {
        self.frame_plan.ops()
    }

    /// Returns the latest structural and frame counters.
    #[must_use]
    pub const fn frame_metrics(&self) -> FrameMetrics {
        self.metrics
    }

    /// Returns the platform, text, and rendering adapter supplied by the host.
    #[must_use]
    pub const fn host(&self) -> &H {
        &self.host
    }

    /// Returns the current scheduler phase for host reentrancy coordination.
    #[must_use]
    pub const fn phase_guard(&self) -> &PhaseGuard {
        &self.phases
    }
}

/// Compact stable counters for the most recently committed runtime frame.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct FrameMetrics {
    /// Number of scopes reconciled during the most recent structural frame.
    pub scopes: usize,
    /// Number of committed application slots represented by the frame.
    pub slots: usize,
    /// Number of frame-plan quads.
    pub quads: usize,
    /// Number of presentation-only property updates.
    pub presentation_updates: usize,
    /// Paint or composite invalidation from the latest frame.
    pub last_dirty_flags: kpui_types::DirtyFlags,
    /// Monotonic frame sequence.
    pub frame_index: u64,
}

/// Errors returned by runtime construction, scheduling, reducers, and derived passes.
#[derive(Debug)]
#[non_exhaustive]
pub enum RuntimeError {
    /// Application domain or route registration failed.
    Register(kpui_kernel::RegisterError),
    /// Phase transition was rejected by the scheduler.
    Phase(kpui_kernel::PhaseError),
    /// A typed reducer or action dispatch failed.
    Reduce(kpui_kernel::ReduceError),
    /// Slot emission or reconciliation failed.
    Emit(kpui_kernel::EmitError),
    /// A committed action could not be decoded or dispatched.
    Action(kpui_kernel::ActionDispatchError),
    /// Slot emission or reconciliation failed.
    Reconcile(kpui_kernel::ReconcileError),
    /// A layout tree, style, or scene input was rejected.
    Layout(kpui_layout::LayoutError),
    /// A retained scene operation or frame plan could not be assembled.
    Scene(kpui_scene::SceneError),
    /// A style identifier or semantic token could not be resolved.
    Style(kpui_style::StyleError),
    /// The host rejected platform or renderer work.
    Host(crate::host::HostError),
    /// No platform event host is installed for a requested native loop.
    NoPlatformHost,
    /// A presentation binding referenced stale or invalid data.
    InvalidBinding,
}

impl From<kpui_kernel::PhaseError> for RuntimeError {
    fn from(error: kpui_kernel::PhaseError) -> Self {
        Self::Phase(error)
    }
}

impl From<crate::host::HostError> for RuntimeError {
    fn from(error: crate::host::HostError) -> Self {
        Self::Host(error)
    }
}

impl core::fmt::Display for RuntimeError {
    fn fmt(&self, formatter: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        write!(formatter, "runtime operation failed: {self:?}")
    }
}

impl core::error::Error for RuntimeError {}

#[cfg(test)]
mod tests;
