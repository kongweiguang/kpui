// @author kongweiguang

//! KPUI monomorphized retained slot kernel, transactional reconciliation, and typed component registry.

pub mod context;
pub mod diff;
pub mod driver;
pub mod node_arena;
pub mod node_locator;
pub mod page_pool;
pub mod payload;
pub mod phase;
pub mod reconcile;
pub mod registry;
pub mod route;
pub mod slot;
pub mod store;
pub mod subscription;
pub mod transaction_journal;
pub mod tx;
pub mod writer;

pub use context::{
    ActionPayload, ComponentError, Effect, MountCtx, ReadCtx, ReduceError, RegisterError,
    StoreState, SubscriptionKey, Tx, UnmountCtx,
};
pub use diff::{ChunkDiff, CommitDelta};
pub use driver::{
    ComponentDriver, ComponentId, ComponentPaintCtx, ComponentProps, ComponentSceneCtx,
    DomainHandle, ImeCursorArea, ImeQueryCtx, Mailbox, PropsChangeOutcome, Reducer, Route,
};
pub use node_arena::{
    ArenaExhausted, NodeArena, NodeLocator, NodeMeta, NodeView, ScopeArena, ScopeRecord,
};
pub use payload::{
    CommittedChunk, EmitError, MAX_CONTAINER_DEPTH, MAX_SCOPE_PAYLOAD_BYTES, MAX_TREE_DEPTH,
    MountDescriptor, ReconcileKey, ScopePayloadBank,
};
pub use phase::{
    CallbackDepthGuard, Phase, PhaseError, PhaseGuard, PostCommitInput, is_legal_transition,
    select_post_commit_phase,
};
pub use reconcile::{
    Kernel, ReconcileError, ReconcileHooks, SlotWriter, StagedChunk, TransferRequest,
};
pub use registry::{
    ActionDispatchError, ComponentCommit, PendingTransaction, Registry, TransactionOutcome, TxBatch,
};
pub use route::{RouteArena, SignalArena};
pub use slot::{
    ACTION_BINDING_BYTES, BoundAction, MAX_SLOTS_PER_SCOPE, PropBinding, REGULAR_PAGE_SLOTS,
    RegistryId, Slot, SlotFlags, SlotKind,
};
pub use store::ValueState;
pub use subscription::{DomainId, SubscriptionGraph};
pub use transaction_journal::{
    JournalBudgetExhausted, JournalOwner, MAX_TRANSACTION_JOURNAL_BYTES, ScopeJournalEntry,
    TransactionJournal,
};
