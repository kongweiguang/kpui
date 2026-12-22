// @author kongweiguang

//! State checkpoint/rollback contract `StoreState`, sealed `ActionPayload` encoding, and structured kernel errors.

use core::fmt;
use core::num::NonZeroU32;
use kpui_types::{NodeId, NodeKey, RowKey, ScopeId};

pub(crate) mod sealed {
    pub trait Sealed {}
}

/// State storage contract supporting pre-transaction checkpointing and atomic failure rollback (fixes `P0-03` mutable rollback and `KUI015` component rebuild).
///
/// Rationale: `Reducer<S, M>` and `ComponentDriver::on_props_changed` mutate `&mut S` in place, so the runtime relies on
/// explicit checkpoints to recover when a multi-domain transaction or sibling mount fails midway. Standard `Clone` types
/// get a blanket impl; large documents can implement `StoreState` directly to snapshot only an `O(1)` persistent tree root.
pub trait StoreState: Sized + 'static {
    /// Checkpoint type required for transaction rollback or deterministic rebuild.
    type Checkpoint: 'static;

    /// Captures a checkpoint of the current committed state before entering a mutable transaction.
    fn checkpoint(&self) -> Self::Checkpoint;

    /// Restores state exactly to `checkpoint` when a transaction aborts.
    fn rollback(&mut self, checkpoint: Self::Checkpoint);

    /// Optional: produces a consistent committed read-only projection for cross-domain `Tx::read_committed` (enabled automatically for `Clone`).
    #[must_use]
    fn committed_projection(&self) -> Option<Self> {
        None
    }
}

impl<T: Clone + 'static> StoreState for T {
    type Checkpoint = Self;

    #[inline]
    fn checkpoint(&self) -> Self::Checkpoint {
        self.clone()
    }

    #[inline]
    fn rollback(&mut self, checkpoint: Self::Checkpoint) {
        *self = checkpoint;
    }

    #[inline]
    fn committed_projection(&self) -> Option<Self> {
        Some(self.clone())
    }
}

/// Sealed value-payload contract lossless-encoded and checked-decoded into the 16-byte `ActionBinding.payload` (Pattern 1 `sealed::Sealed`).
pub trait ActionPayload: sealed::Sealed + Copy + 'static {
    /// Losslessly encodes a strongly typed payload into a 64-bit integer.
    fn encode_u64(self) -> u64;

    /// Decodes a raw 64-bit integer with validation (rejects zero `RowKey`, zero-generation handles, or out-of-range `u32`).
    fn decode_u64(raw: u64) -> Option<Self>;

    /// Short alias for `encode_u64`.
    #[inline]
    fn encode(self) -> u64 {
        self.encode_u64()
    }

    /// Short alias for `decode_u64`.
    #[inline]
    fn decode(raw: u64) -> Option<Self> {
        Self::decode_u64(raw)
    }
}

impl sealed::Sealed for () {}
impl ActionPayload for () {
    #[inline]
    fn encode_u64(self) -> u64 {
        0
    }
    #[inline]
    fn decode_u64(raw: u64) -> Option<Self> {
        (raw == 0).then_some(())
    }
}

impl sealed::Sealed for bool {}
impl ActionPayload for bool {
    #[inline]
    fn encode_u64(self) -> u64 {
        u64::from(self)
    }
    #[inline]
    fn decode_u64(raw: u64) -> Option<Self> {
        match raw {
            0 => Some(false),
            1 => Some(true),
            _ => None,
        }
    }
}

impl sealed::Sealed for u32 {}
impl ActionPayload for u32 {
    #[inline]
    fn encode_u64(self) -> u64 {
        u64::from(self)
    }
    #[inline]
    fn decode_u64(raw: u64) -> Option<Self> {
        Self::try_from(raw).ok()
    }
}

impl sealed::Sealed for u64 {}
impl ActionPayload for u64 {
    #[inline]
    fn encode_u64(self) -> u64 {
        self
    }
    #[inline]
    fn decode_u64(raw: u64) -> Option<Self> {
        Some(raw)
    }
}

impl sealed::Sealed for i32 {}
impl ActionPayload for i32 {
    #[inline]
    fn encode_u64(self) -> u64 {
        u64::from(self.cast_unsigned())
    }
    #[inline]
    fn decode_u64(raw: u64) -> Option<Self> {
        u32::try_from(raw).ok().map(u32::cast_signed)
    }
}

impl sealed::Sealed for i64 {}
impl ActionPayload for i64 {
    #[inline]
    fn encode_u64(self) -> u64 {
        self.cast_unsigned()
    }
    #[inline]
    fn decode_u64(raw: u64) -> Option<Self> {
        Some(raw.cast_signed())
    }
}

impl sealed::Sealed for RowKey {}
impl ActionPayload for RowKey {
    #[inline]
    fn encode_u64(self) -> u64 {
        self.value()
    }
    #[inline]
    fn decode_u64(raw: u64) -> Option<Self> {
        Self::new(raw)
    }
}

impl sealed::Sealed for NodeKey {}
impl ActionPayload for NodeKey {
    #[inline]
    fn encode_u64(self) -> u64 {
        self.0
    }
    #[inline]
    fn decode_u64(raw: u64) -> Option<Self> {
        (raw != 0).then_some(Self(raw))
    }
}

impl sealed::Sealed for NodeId {}
impl ActionPayload for NodeId {
    #[inline]
    fn encode_u64(self) -> u64 {
        self.raw()
    }
    #[inline]
    fn decode_u64(raw: u64) -> Option<Self> {
        let generation = NonZeroU32::new((raw >> 32) as u32)?;
        Some(Self::new(raw as u32, generation))
    }
}

impl sealed::Sealed for ScopeId {}
impl ActionPayload for ScopeId {
    #[inline]
    fn encode_u64(self) -> u64 {
        self.raw()
    }
    #[inline]
    fn decode_u64(raw: u64) -> Option<Self> {
        let generation = NonZeroU32::new((raw >> 32) as u32)?;
        Some(Self::new(raw as u32, generation))
    }
}

/// Synchronous domain reducer failure error.
#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReduceError {
    /// Command rejected due to an unmet precondition (triggers atomic rollback of all mutated domains and discards effects).
    Rejected(&'static str),
    /// Domain model invariant check failed.
    InvariantViolation(&'static str),
    /// Supplied a `DomainHandle` belonging to a different `Registry` instance.
    ForeignRegistry,
    /// Target `DomainHandle` does not exist or its generation has expired.
    StaleDomain,
    /// Internal type-erased storage does not match the handle type.
    TypeMismatch,
    /// Custom non-`Clone` state did not provide a `committed_projection` snapshot.
    UnprojectedMutation,
}

impl fmt::Display for ReduceError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Rejected(msg) => write!(f, "reducer rejected message: {msg}"),
            Self::InvariantViolation(msg) => write!(f, "domain invariant violation: {msg}"),
            Self::ForeignRegistry => write!(f, "domain handle belongs to a foreign registry"),
            Self::StaleDomain => write!(f, "domain handle is stale or unregistered"),
            Self::TypeMismatch => write!(f, "domain state or message type mismatch"),
            Self::UnprojectedMutation => {
                write!(f, "domain state does not expose a committed projection")
            }
        }
    }
}

impl core::error::Error for ReduceError {}

/// Component lifecycle execution error.
#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ComponentError {
    /// Initial component mount failed.
    MountFailed(&'static str),
    /// Component local message update failed.
    UpdateFailed(&'static str),
    /// Custom scene primitives emitted by the component contain non-finite coordinates.
    InvalidGeometry,
    /// Internal type-erased slot does not match the driver type.
    TypeMismatch,
}

impl fmt::Display for ComponentError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::MountFailed(msg) => write!(f, "component mount failed: {msg}"),
            Self::UpdateFailed(msg) => write!(f, "component update failed: {msg}"),
            Self::InvalidGeometry => write!(f, "component custom paint geometry is non-finite"),
            Self::TypeMismatch => write!(f, "component driver type mismatch"),
        }
    }
}

impl core::error::Error for ComponentError {}

/// Registration error for domains, action routes, or component drivers.
#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RegisterError {
    /// Registry slot capacity is exhausted.
    RegistryFull,
    /// Target `Mailbox` belongs to a separate `Registry` instance (fixes `P1-04`).
    ForeignRegistry,
    /// Target `Mailbox` points to an expired or unregistered recipient.
    StaleTarget,
}

impl fmt::Display for RegisterError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::RegistryFull => write!(f, "kernel registry capacity exhausted"),
            Self::ForeignRegistry => {
                write!(f, "target mailbox belongs to a different Registry instance")
            }
            Self::StaleTarget => write!(f, "route target mailbox is stale or unregistered"),
        }
    }
}

impl core::error::Error for RegisterError {}
