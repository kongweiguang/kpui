// @author kongweiguang

//! One of the eight open extension points: full-lifecycle `ComponentDriver`, scene/IME helper contexts, and typed domain/mailbox/route handles.

use crate::context::{
    ActionPayload, ComponentError, MountCtx, ReadCtx, ReduceError, StoreState, Tx, UnmountCtx,
};
use crate::reconcile::SlotWriter;
use crate::slot::{BoundAction, RegistryId};
use core::fmt;
use core::marker::PhantomData;
use core::num::{NonZeroU32, NonZeroU64};
use kpui_types::{Color, Px, Rect, Revision, RouteId, ScopeId};

mod vtable;
pub use vtable::ComponentProps;
pub(crate) use vtable::ComponentVtable;

/// Decision returned by a component driver when a parent re-emits changed `Props` (spec `01` §6.5).
#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PropsChangeOutcome {
    /// New `Props` were absorbed internally; keep the current committed chunk without re-running `emit`.
    KeepCurrentChunk,
    /// Marks this component scope to re-emit its declared subtree during the current frame's `Phase::Emit`.
    ReEmit,
}

/// Encapsulated custom primitive recording context passed to `ComponentDriver::paint_scene` (private fields).
#[derive(Debug)]
pub struct ComponentPaintCtx {
    scope: ScopeId,
    colored_rects: Vec<(Rect<Px>, Color)>,
}

/// Doc-compatibility type alias for `ComponentPaintCtx`.
pub type ComponentSceneCtx = ComponentPaintCtx;

impl ComponentPaintCtx {
    /// Creates a custom scene paint context for the given mounted scope.
    #[must_use]
    pub const fn new(scope: ScopeId) -> Self {
        Self {
            scope,
            colored_rects: Vec::new(),
        }
    }

    /// Returns the `ScopeId` owning this component.
    #[inline]
    #[must_use]
    pub const fn scope(&self) -> ScopeId {
        self.scope
    }

    /// Records a finite axis-aligned colored rectangle (e.g., blinking caret, block selection, or diagnostic underline).
    pub fn push_colored_rect(
        &mut self,
        rect: Rect<Px>,
        color: Color,
    ) -> Result<(), ComponentError> {
        if !rect.is_valid_finite() {
            return Err(ComponentError::InvalidGeometry);
        }
        self.colored_rects.push((rect, color));
        Ok(())
    }

    /// Returns the number of valid primitives recorded.
    #[inline]
    #[must_use]
    pub fn primitive_count(&self) -> usize {
        self.colored_rects.len()
    }
}

/// Read-only IME geometry anchor query context passed to `ComponentDriver::ime_cursor_area` (private fields).
#[derive(Debug)]
pub struct ImeQueryCtx {
    scope: ScopeId,
    revision: Revision,
}

impl ImeQueryCtx {
    /// Constructs an IME query context for the given scope and snapshot revision.
    #[must_use]
    pub const fn new(scope: ScopeId, revision: Revision) -> Self {
        Self { scope, revision }
    }

    /// Returns the `ScopeId` of the queried component.
    #[inline]
    #[must_use]
    pub const fn scope(&self) -> ScopeId {
        self.scope
    }

    /// Returns the snapshot revision associated with this query.
    #[inline]
    #[must_use]
    pub const fn revision(&self) -> Revision {
        self.revision
    }
}

/// Snapshot of logical caret and selection bounds reported to the platform IME candidate window (private fields).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ImeCursorArea {
    caret_rect: Rect<Px>,
    selection_bounds: Rect<Px>,
    revision: Revision,
}

impl ImeCursorArea {
    /// Constructs an IME anchor snapshot based on `caret_rect`.
    #[must_use]
    pub const fn new(caret_rect: Rect<Px>, revision: Revision) -> Self {
        Self {
            caret_rect,
            selection_bounds: caret_rect,
            revision,
        }
    }

    /// Attaches selection bounding rect so the IME can avoid occluding selected text.
    #[must_use]
    pub const fn with_selection_bounds(mut self, selection_bounds: Rect<Px>) -> Self {
        self.selection_bounds = selection_bounds;
        self
    }

    /// Returns the local logical caret bounding rect.
    #[must_use]
    pub const fn caret_rect(&self) -> Rect<Px> {
        self.caret_rect
    }

    /// Returns the local logical selection bounding rect.
    #[must_use]
    pub const fn selection_bounds(&self) -> Rect<Px> {
        self.selection_bounds
    }

    /// Returns the document/state revision that produced this snapshot.
    #[must_use]
    pub const fn revision(&self) -> Revision {
        self.revision
    }
}

/// Open extension point for stateful components with dedicated state machines and full lifecycles (e.g., `kode` editor and PTY).
pub trait ComponentDriver: 'static {
    /// Read-only props passed by the parent scope (`PartialEq` enables zero-re-emit short-circuiting on unchanged props).
    type Props: PartialEq + 'static;
    /// Private state held for the lifetime of `ScopeId` (`StoreState` enables rollback and deterministic `KUI015` rebuild).
    type State: StoreState;
    /// Local command message type for this component.
    type Msg: 'static;

    /// Builds the initial private state when the component is first mounted.
    fn mount(props: &Self::Props, cx: &mut MountCtx) -> Result<Self::State, ComponentError>;

    /// Syncs local state when parent re-emits with `new_props != old_props` (defaults to requesting a subtree re-emit).
    fn on_props_changed(
        state: &mut Self::State,
        old_props: &Self::Props,
        new_props: &Self::Props,
        tx: &mut Tx,
    ) -> Result<PropsChangeOutcome, ComponentError> {
        let _ = (state, old_props, new_props, tx);
        Ok(PropsChangeOutcome::ReEmit)
    }

    /// Handles a local message inside a `Phase::Reduce` transaction, declaring invalidated topics or effects.
    fn update(
        state: &mut Self::State,
        props: &Self::Props,
        msg: Self::Msg,
        tx: &mut Tx,
    ) -> Result<(), ComponentError>;

    /// Emits this component's declared subtree into the linear `SlotWriter` during `Phase::Emit`.
    fn emit(state: &Self::State, props: &Self::Props, cx: &ReadCtx, ui: &mut SlotWriter);

    /// Optional: appends high-frequency custom primitives (e.g., editor caret/selection layers) to the retained logical scene.
    fn paint_scene(state: &Self::State, props: &Self::Props, cx: &mut ComponentPaintCtx) {
        let _ = (state, props, cx);
    }

    /// Optional: synchronously answers platform IME queries for caret and preedit candidate anchor geometry.
    fn ime_cursor_area(
        state: &Self::State,
        props: &Self::Props,
        cx: &ImeQueryCtx,
    ) -> Option<ImeCursorArea> {
        let _ = (state, props, cx);
        None
    }

    /// Releases owned handles or queues cleanup effects when the component unmounts.
    fn unmount(state: Self::State, cx: &mut UnmountCtx);
}

/// Strongly typed zero-cost identifier for a registered `ComponentDriver`.
pub struct ComponentId<D: ComponentDriver> {
    pub(crate) raw: u32,
    pub(crate) registry_id: RegistryId,
    pub(crate) marker: PhantomData<fn() -> D>,
}

impl<D: ComponentDriver> Clone for ComponentId<D> {
    fn clone(&self) -> Self {
        *self
    }
}

impl<D: ComponentDriver> Copy for ComponentId<D> {}

impl<D: ComponentDriver> fmt::Debug for ComponentId<D> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ComponentId")
            .field("raw", &self.raw)
            .finish()
    }
}

impl<D: ComponentDriver> PartialEq for ComponentId<D> {
    fn eq(&self, other: &Self) -> bool {
        self.raw == other.raw && self.registry_id == other.registry_id
    }
}

impl<D: ComponentDriver> Eq for ComponentId<D> {}

impl<D: ComponentDriver> ComponentId<D> {
    /// Returns the underlying slot index of the driver inside `Registry`.
    #[inline]
    #[must_use]
    pub const fn raw(self) -> u32 {
        self.raw
    }

    /// Returns the owning registry identity.
    #[inline]
    #[must_use]
    pub const fn registry_id(self) -> RegistryId {
        self.registry_id
    }
}

/// Function pointer signature for a pure synchronous domain reducer.
pub type Reducer<S, M> = fn(&mut S, M, &mut Tx) -> Result<(), ReduceError>;

/// Strongly typed mailbox handle to a registered domain (carries `registry_id` to prevent cross-`Registry` mixing).
pub struct Mailbox<M: 'static> {
    pub(crate) registry_id: NonZeroU64,
    pub(crate) domain_index: u32,
    pub(crate) generation: NonZeroU32,
    pub(crate) marker: PhantomData<fn(M)>,
}

impl<M: 'static> Clone for Mailbox<M> {
    fn clone(&self) -> Self {
        *self
    }
}

impl<M: 'static> Copy for Mailbox<M> {}

impl<M: 'static> fmt::Debug for Mailbox<M> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Mailbox")
            .field("registry_id", &self.registry_id.get())
            .field("domain_index", &self.domain_index)
            .field("generation", &self.generation.get())
            .finish()
    }
}

/// Strongly typed handle to a registered domain (carries `registry_id`, slot index, and non-zero generation).
pub struct DomainHandle<S: StoreState, M: 'static> {
    pub(crate) registry_id: NonZeroU64,
    pub(crate) index: u32,
    pub(crate) generation: NonZeroU32,
    pub(crate) marker: PhantomData<fn(S, M)>,
}

impl<S: StoreState, M: 'static> Clone for DomainHandle<S, M> {
    fn clone(&self) -> Self {
        *self
    }
}

impl<S: StoreState, M: 'static> Copy for DomainHandle<S, M> {}

impl<S: StoreState, M: 'static> fmt::Debug for DomainHandle<S, M> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("DomainHandle")
            .field("registry_id", &self.registry_id.get())
            .field("index", &self.index)
            .field("generation", &self.generation.get())
            .finish()
    }
}

impl<S: StoreState, M: 'static> DomainHandle<S, M> {
    /// Returns the unique owning `Registry` instance identifier.
    #[inline]
    #[must_use]
    pub const fn registry_id(self) -> NonZeroU64 {
        self.registry_id
    }

    /// Returns the domain slot index.
    #[inline]
    #[must_use]
    pub const fn index(self) -> u32 {
        self.index
    }

    /// Returns the domain's non-zero generation.
    #[inline]
    #[must_use]
    pub const fn generation(self) -> NonZeroU32 {
        self.generation
    }

    /// Returns a strongly typed `Mailbox<M>` for dispatching commands to this domain.
    #[inline]
    #[must_use]
    pub const fn mailbox(self) -> Mailbox<M> {
        Mailbox {
            registry_id: self.registry_id,
            domain_index: self.index,
            generation: self.generation,
            marker: PhantomData,
        }
    }
}

/// Strongly typed closure-free action route with its owning registry identity.
pub struct Route<P: ActionPayload> {
    pub(crate) id: RouteId,
    pub(crate) registry_id: RegistryId,
    pub(crate) marker: PhantomData<fn(P)>,
}

impl<P: ActionPayload> Clone for Route<P> {
    fn clone(&self) -> Self {
        *self
    }
}

impl<P: ActionPayload> Copy for Route<P> {}

impl<P: ActionPayload> fmt::Debug for Route<P> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Route")
            .field("id", &self.id)
            .field("registry_id", &self.registry_id.get())
            .finish()
    }
}

impl<P: ActionPayload> Route<P> {
    /// Returns the underlying 8-byte generational `RouteId`.
    #[inline]
    #[must_use]
    pub const fn id(self) -> RouteId {
        self.id
    }

    /// Packs a checked payload into an owner-tagged token for `SlotWriter::on_click`.
    #[inline]
    #[must_use]
    pub fn bind(self, payload: P) -> BoundAction {
        BoundAction::new(self.registry_id, self.id, payload.encode_u64())
    }
}
