// @author kongweiguang

//! KPUI monomorphized retained slot-table kernel, transactional `SlotWriter`, reentrancy-safe phase machine, and typed `ComponentDriver`.

pub mod context;
pub mod driver;
pub mod payload;
pub mod phase;
pub mod reconcile;
pub mod registry;
pub mod slot;

pub use context::{
    ActionPayload, ComponentError, Effect, MountCtx, ReadCtx, ReduceError, RegisterError,
    StoreState, SubscriptionKey, Tx, UnmountCtx,
};
pub use driver::{
    ComponentDriver, ComponentId, ComponentPaintCtx, ComponentSceneCtx, DomainHandle,
    ImeCursorArea, ImeQueryCtx, Mailbox, PropsChangeOutcome, Reducer, Route,
};
pub use payload::{
    EmitError, MAX_CONTAINER_DEPTH, MAX_SCOPE_PAYLOAD_BYTES, MAX_TREE_DEPTH, ReconcileKey,
    ScopePayloadBank,
};
pub use phase::{Phase, PhaseError, PhaseGuard, is_legal_transition};
pub use reconcile::{SlotWriter, StagedChunk};
pub use registry::{Registry, TransactionOutcome, TxBatch};
pub use slot::{
    ActionBinding, MAX_SLOTS_PER_SCOPE, PropBinding, REGULAR_PAGE_SLOTS, Slot, SlotFlags, SlotKind,
};
