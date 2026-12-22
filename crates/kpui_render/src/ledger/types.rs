// @author kongweiguang

//! VRAM ledger identifiers, exclusive non-`Clone` `ResourceLease`, lifecycle state `LeaseState`, and `RenderError`.

use core::fmt;
use core::num::NonZeroU64;

/// Graphics device instance generation (starts at `1`, increments by `1` on each `Device Lost` reset).
#[repr(transparent)]
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct DeviceGeneration(pub u64);

impl DeviceGeneration {
    /// First valid graphics device generation (`0` is forbidden as an active generation; fixes `A21`).
    pub const INITIAL: Self = Self(1);
}

/// Unique graphics resource allocation ID within a ledger.
#[repr(transparent)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct ResourceId(pub u64);

/// Monotonic GPU command submission batch ID (used to safely unpin atlas pages and buffers after fence completion).
#[repr(transparent)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct SubmissionId(pub u64);

/// Lifecycle state machine for a single VRAM allocation in the ledger (fixes `P0-04` premature zeroing of in-flight pinned resources).
#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LeaseState {
    /// Resource is live and may be pinned by new frames.
    Live,
    /// Owner requested `retire`, but active frames/submissions still hold `pin_count > 0`; blocks new pins and reclaims bytes when the last guard drops.
    PendingRetirement,
    /// Fully released; bytes have been deducted from the ledger.
    Released,
}

/// Render resource accounting, frame preparation, and extension pipeline errors (maps to diagnostics `KUI020` and `KUI025`).
#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RenderError {
    /// Requested allocation size is `0` bytes.
    ZeroByteAllocation,
    /// Ledger byte counter or pin reference count overflowed.
    LedgerOverflow,
    /// Same resource was retired more than once.
    DoubleRetire(ResourceId),
    /// Attempted to pin a non-live resource in `PendingRetirement` or `Released`.
    ResourceNotLive(ResourceId),
    /// Attempted to pin or retire a lease belonging to another ledger instance.
    ForeignLedgerLease(ResourceId),
    /// Referenced or retired a stale lease allocated on an older device generation before `Device Lost`.
    StaleDeviceGeneration {
        lease_gen: DeviceGeneration,
        current_gen: DeviceGeneration,
    },
    /// Underlying graphics device was lost; `RenderBackend::recover` is required.
    DeviceLost,
    /// Custom render extension or viewport parameter was invalid.
    ExtensionFailed(&'static str),
}

impl fmt::Display for RenderError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::ZeroByteAllocation => write!(f, "GPU resource allocation must exceed 0 bytes"),
            Self::LedgerOverflow => write!(f, "GPU resource ledger counter overflowed"),
            Self::DoubleRetire(id) => write!(f, "GPU resource {} retired more than once", id.0),
            Self::ResourceNotLive(id) => {
                write!(f, "GPU resource {} is already retiring or released", id.0)
            }
            Self::ForeignLedgerLease(id) => {
                write!(f, "GPU resource {} belongs to a different ledger", id.0)
            }
            Self::StaleDeviceGeneration {
                lease_gen,
                current_gen,
            } => write!(
                f,
                "stale GPU lease from generation {} during generation {}",
                lease_gen.0, current_gen.0
            ),
            Self::DeviceLost => write!(f, "graphics device lost"),
            Self::ExtensionFailed(reason) => write!(f, "render execution failed: {reason}"),
        }
    }
}

impl core::error::Error for RenderError {}

/// Exclusive unique-ownership lease token issued by `GpuResourceLedger::allocate` (**must never implement `Clone` or `Copy`**; fixes `P0-04`).
#[derive(Debug, PartialEq, Eq)]
pub struct ResourceLease {
    pub(super) id: ResourceId,
    pub(super) ledger_id: NonZeroU64,
    pub(super) device: DeviceGeneration,
    pub(super) bytes: u64,
    pub(super) last_submission: SubmissionId,
}

impl ResourceLease {
    /// Returns the unique allocation ID.
    #[inline]
    #[must_use]
    pub const fn id(&self) -> ResourceId {
        self.id
    }

    /// Returns the owning ledger's unique ID.
    #[inline]
    #[must_use]
    pub const fn ledger_id(&self) -> NonZeroU64 {
        self.ledger_id
    }

    /// Returns the device generation under which this resource was created.
    #[inline]
    #[must_use]
    pub const fn device_generation(&self) -> DeviceGeneration {
        self.device
    }

    /// Returns the byte size registered for this lease.
    #[inline]
    #[must_use]
    pub const fn bytes(&self) -> u64 {
        self.bytes
    }

    /// Returns the most recent GPU submission batch ID that referenced this resource.
    #[inline]
    #[must_use]
    pub const fn last_submission(&self) -> SubmissionId {
        self.last_submission
    }

    /// Updates the most recent GPU submission batch ID referencing this resource.
    #[inline]
    #[must_use]
    pub const fn with_submission(mut self, submission: SubmissionId) -> Self {
        self.last_submission = submission;
        self
    }
}
