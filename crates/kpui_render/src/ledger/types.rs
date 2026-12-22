// @author kongweiguang

//! VRAM ledger identifiers, exclusive leases, lifecycle states, and structured errors.

use core::fmt;
use core::num::NonZeroU64;

/// Graphics device generation; generation zero is reserved for invalid external state.
#[repr(transparent)]
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct DeviceGeneration(pub u64);

impl DeviceGeneration {
    /// First valid graphics device generation.
    pub const INITIAL: Self = Self(1);
}

impl Default for DeviceGeneration {
    fn default() -> Self {
        Self::INITIAL
    }
}

/// Unique graphics resource allocation ID within one ledger.
#[repr(transparent)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct ResourceId(pub u64);

/// Monotonic GPU command submission ID.
#[repr(transparent)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct SubmissionId(pub u64);

/// Lifecycle state for one GPU allocation.
#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LeaseState {
    /// Live and eligible for new frame pins.
    Live,
    /// Retirement requested; existing frame or GPU submission pins still protect the bytes.
    PendingRetirement,
    /// Device loss moved this allocation out of active accounting.
    OrphanedDeviceLost,
    /// Fully released from this ledger.
    Released,
}

/// GPU accounting, frame preparation, and extension pipeline errors.
#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RenderError {
    /// Requested allocation size is zero bytes.
    ZeroByteAllocation,
    /// A checked ledger counter or pin count would overflow or underflow.
    LedgerOverflow,
    /// Same resource was retired more than once or is absent from this ledger.
    DoubleRetire(ResourceId),
    /// Attempted to pin a resource that is no longer live.
    ResourceNotLive(ResourceId),
    /// The lease belongs to another ledger instance.
    ForeignLedgerLease(ResourceId),
    /// A lease was issued for a different device generation.
    StaleDeviceGeneration {
        lease_gen: DeviceGeneration,
        current_gen: DeviceGeneration,
    },
    /// The graphics device was lost and must be recovered.
    DeviceLost,
    /// Submission zero is reserved and cannot be registered.
    InvalidSubmissionId,
    /// A submission ID is already registered.
    SubmissionAlreadyRegistered(SubmissionId),
    /// No matching registered submission exists for this token.
    UnknownSubmission(SubmissionId),
    /// Submission token came from another ledger.
    ForeignSubmission(SubmissionId),
    /// Atlas operation failed with a stable reason code.
    AtlasFailure(&'static str),
    /// Custom render extension or viewport parameter was invalid.
    ExtensionFailed(&'static str),
}

impl fmt::Display for RenderError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::ZeroByteAllocation => write!(f, "GPU resource allocation must exceed 0 bytes"),
            Self::LedgerOverflow => {
                write!(f, "GPU resource ledger counter overflowed or underflowed")
            }
            Self::DoubleRetire(id) => write!(f, "GPU resource {} retired more than once", id.0),
            Self::ResourceNotLive(id) => write!(f, "GPU resource {} is not live", id.0),
            Self::ForeignLedgerLease(id) => {
                write!(f, "GPU resource {} belongs to another ledger", id.0)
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
            Self::InvalidSubmissionId => write!(f, "submission ID zero is reserved"),
            Self::SubmissionAlreadyRegistered(id) => {
                write!(f, "submission {} is already registered", id.0)
            }
            Self::UnknownSubmission(id) => write!(
                f,
                "submission {} is not registered or already completed",
                id.0
            ),
            Self::ForeignSubmission(id) => {
                write!(f, "submission {} belongs to another ledger", id.0)
            }
            Self::AtlasFailure(reason) => write!(f, "glyph atlas operation failed: {reason}"),
            Self::ExtensionFailed(reason) => write!(f, "render execution failed: {reason}"),
        }
    }
}

impl core::error::Error for RenderError {}

/// Exclusive unique-ownership resource token; it is intentionally not `Clone` or `Copy`.
#[must_use]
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
    #[must_use]
    pub const fn id(&self) -> ResourceId {
        self.id
    }
    /// Returns the issuing ledger ID.
    #[must_use]
    pub const fn ledger_id(&self) -> NonZeroU64 {
        self.ledger_id
    }
    /// Returns the device generation under which this allocation was issued.
    #[must_use]
    pub const fn device_generation(&self) -> DeviceGeneration {
        self.device
    }
    /// Returns the registered allocation size.
    #[must_use]
    pub const fn bytes(&self) -> u64 {
        self.bytes
    }
    /// Returns the caller-provided most recent submission marker for compatibility.
    #[must_use]
    pub const fn last_submission(&self) -> SubmissionId {
        self.last_submission
    }
    /// Updates the compatibility submission marker on a moved lease.
    pub const fn with_submission(mut self, submission: SubmissionId) -> Self {
        self.last_submission = submission;
        self
    }
}

/// Non-destructive retirement failure that returns the original move-only lease.
#[derive(Debug)]
pub struct RetireError {
    /// The still-owned lease, unchanged by the rejected request.
    pub lease: ResourceLease,
    /// The reason the request was rejected.
    pub error: RenderError,
}

/// Accepted resource retirement result.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RetireDisposition {
    /// No frame/submission pins remained; the allocation left active accounting immediately.
    Retired,
    /// Existing pins keep the allocation in pending-retirement accounting.
    PendingRetirement,
}
