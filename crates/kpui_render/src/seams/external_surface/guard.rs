// @author kongweiguang

//! Non-blocking external acquisition guards and fence-owned producer release tickets.

#![deny(unsafe_code)]

use super::super::{SurfaceError, SurfaceLease};
use core::fmt;

/// Non-blocking result of polling a producer's acquire synchronization point.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AcquireSync {
    ready: bool,
}

impl AcquireSync {
    /// Creates a ready synchronization snapshot.
    #[must_use]
    pub const fn ready() -> Self {
        Self { ready: true }
    }

    /// Creates a pending snapshot that must not block the UI thread.
    #[must_use]
    pub const fn pending() -> Self {
        Self { ready: false }
    }

    /// Reports readiness without waiting for the producer.
    #[must_use]
    pub const fn is_ready(self) -> bool {
        self.ready
    }
}

/// Reason delivered when a producer acquisition is returned to its owner.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReleaseReason {
    /// The acquired frame was dropped before it entered a submitted frame fence.
    Aborted,
    /// The submitted frame fence completed successfully.
    FenceCompleted,
    /// The fence owner was discarded before reporting completion.
    FenceAbandoned,
}

type ReleaseAction = Box<dyn FnOnce(ReleaseReason) + Send + 'static>;

/// Linear producer release callback transferred from acquisition to frame-fence ownership.
pub struct ReleaseTicket {
    action: Option<ReleaseAction>,
}

impl fmt::Debug for ReleaseTicket {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("ReleaseTicket")
            .field("armed", &self.action.is_some())
            .finish()
    }
}

impl ReleaseTicket {
    /// Creates a one-shot producer callback for either abort or fence completion.
    #[must_use]
    pub fn new(action: impl FnOnce(ReleaseReason) + Send + 'static) -> Self {
        Self {
            action: Some(Box::new(action)),
        }
    }

    /// Creates a ticket for imports whose backing lifetime is managed elsewhere.
    #[must_use]
    pub fn no_op() -> Self {
        Self::new(|_| {})
    }

    /// Disarms the callback when a non-blocking acquire found no producer frame.
    pub fn cancel(mut self) {
        self.action.take();
    }

    /// Invokes and disarms the callback for an uncommitted acquisition.
    fn release(&mut self, reason: ReleaseReason) {
        if let Some(action) = self.action.take() {
            action(reason);
        }
    }
}

impl Drop for ReleaseTicket {
    /// Returns an uncommitted acquisition when its ticket leaves scope.
    fn drop(&mut self) {
        self.release(ReleaseReason::Aborted);
    }
}

/// Fence-owned release callback created by a committed acquisition guard.
pub struct SurfaceFenceTicket {
    fence: u64,
    action: Option<ReleaseAction>,
}

impl fmt::Debug for SurfaceFenceTicket {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("SurfaceFenceTicket")
            .field("fence", &self.fence)
            .field("armed", &self.action.is_some())
            .finish()
    }
}

impl SurfaceFenceTicket {
    /// Returns the submission fence that owns this external surface.
    #[must_use]
    pub const fn fence(&self) -> u64 {
        self.fence
    }

    /// Returns the producer acquisition after the associated fence has completed.
    pub fn complete(mut self) {
        if let Some(action) = self.action.take() {
            action(ReleaseReason::FenceCompleted);
        }
    }
}

impl Drop for SurfaceFenceTicket {
    /// Returns ownership through an explicit abandoned-fence outcome, never the abort path.
    fn drop(&mut self) {
        if let Some(action) = self.action.take() {
            action(ReleaseReason::FenceAbandoned);
        }
    }
}

/// Non-cloneable acquisition guard that returns its producer frame unless committed to a fence.
#[derive(Debug)]
pub struct AcquiredSurfaceGuard {
    import: SurfaceLease,
    producer_frame: u64,
    acquire_sync: AcquireSync,
    release: ReleaseTicket,
}

impl AcquiredSurfaceGuard {
    /// Creates a linear guard after the legacy import lease has been acquired.
    #[must_use]
    pub fn new(
        import: SurfaceLease,
        producer_frame: u64,
        acquire_sync: AcquireSync,
        release: ReleaseTicket,
    ) -> Self {
        Self {
            import,
            producer_frame,
            acquire_sync,
            release,
        }
    }

    /// Returns the source-compatible import lease pinned by this guard.
    #[must_use]
    pub const fn import(&self) -> SurfaceLease {
        self.import
    }

    /// Returns the producer's frame sequence number.
    #[must_use]
    pub const fn producer_frame(&self) -> u64 {
        self.producer_frame
    }

    /// Returns the non-blocking acquisition synchronization snapshot.
    #[must_use]
    pub const fn acquire_sync(&self) -> AcquireSync {
        self.acquire_sync
    }

    /// Transfers the release callback to a fence after non-blocking readiness validation.
    pub fn commit_to_fence(self, fence: u64) -> Result<SurfaceFenceTicket, SurfaceError> {
        if !self.acquire_sync.is_ready() {
            return Err(SurfaceError::Unavailable);
        }
        let mut release = self.release;
        let action = release
            .action
            .take()
            .ok_or(SurfaceError::ImportFailed("empty external release ticket"))?;
        Ok(SurfaceFenceTicket {
            fence,
            action: Some(action),
        })
    }
}
