// @author kongweiguang

#![deny(unsafe_code)]

//! Render backend execution contract `RenderBackend`, generational VRAM ledger `GpuResourceLedger`, and three-tier open/closed extension seams.

pub mod atlas;
pub mod color_pipe;
pub mod ledger;
#[cfg(test)]
mod ledger_tests;
pub mod seams;

use crate::ledger::LedgerInner;
use core::fmt;
use kpui_types::Revision;
use std::sync::Arc;

pub use atlas::{AtlasError, AtlasPageFormat, AtlasPageId, GlyphAtlas, GlyphLocation, GlyphMode};
pub use kpui_scene::FramePlan;
pub use kpui_types::SurfaceId;
pub use ledger::{
    DeviceGeneration, GpuResourceLedger, LeaseState, PinnedResourceGuard, RenderError, ResourceId,
    ResourceLease, RetireDisposition, RetireError, SubmissionId, SubmissionLease,
};
pub use seams::{
    CanvasCtx, CanvasError, CanvasPainter, ExternalSurface, ImportCtx, PassEncoder,
    PassRequirements, PrepareCtx, RenderPass, SurfaceError, SurfaceLease,
};

/// Render backend hardware/software capabilities snapshot (private fields following the Seam Builder pattern).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RenderCapabilities {
    max_texture_dim_px: u32,
    supports_partial_present: bool,
    software_adapter: bool,
}

impl Default for RenderCapabilities {
    fn default() -> Self {
        Self::new(16_384)
    }
}

impl RenderCapabilities {
    /// Constructs a hardware capability snapshot supporting incremental dirty-rect present by default.
    #[must_use]
    pub const fn new(max_texture_dim_px: u32) -> Self {
        Self {
            max_texture_dim_px,
            supports_partial_present: true,
            software_adapter: false,
        }
    }

    /// Sets whether the backend supports partial dirty-rect swapchain presentation.
    #[must_use]
    pub const fn with_supports_partial_present(mut self, supported: bool) -> Self {
        self.supports_partial_present = supported;
        self
    }

    /// Marks whether the backend is a `WARP` or `SIMD CPU` software raster device.
    #[must_use]
    pub const fn with_software_adapter(mut self, software: bool) -> Self {
        self.software_adapter = software;
        self
    }

    /// Maximum physical pixel edge length allowed for a single texture.
    #[must_use]
    pub const fn max_texture_dim_px(&self) -> u32 {
        self.max_texture_dim_px
    }

    /// Returns whether partial dirty-rect presentation is supported.
    #[must_use]
    pub const fn supports_partial_present(&self) -> bool {
        self.supports_partial_present
    }

    /// Returns whether rendering runs on a software rasterizer.
    #[must_use]
    pub const fn is_software_adapter(&self) -> bool {
        self.software_adapter
    }
}

/// RAII resource context for checked pinning of atlas pages and buffer leases during frame preparation (dropping on prepare failure automatically unpins all acquired guards).
#[derive(Debug)]
pub struct FrameResources<'a> {
    ledger: &'a GpuResourceLedger,
    pinned_guards: Vec<PinnedResourceGuard>,
}

impl<'a> FrameResources<'a> {
    /// Creates a frame resource pin context bound to `GpuResourceLedger`.
    #[must_use]
    pub const fn new(ledger: &'a GpuResourceLedger) -> Self {
        Self {
            ledger,
            pinned_guards: Vec::new(),
        }
    }

    /// Returns the associated VRAM ledger.
    #[must_use]
    pub const fn ledger(&self) -> &'a GpuResourceLedger {
        self.ledger
    }

    /// Pins a resource lease referenced by this frame (validates ledger ownership, active device generation, and `LeaseState::Live`) to prevent reclamation before the GPU completes the frame.
    pub fn pin_lease(&mut self, lease: &ResourceLease) -> Result<(), RenderError> {
        let guard = self.ledger.pin(lease)?;
        self.pinned_guards.push(guard);
        Ok(())
    }

    /// Number of resources pinned for this frame.
    #[must_use]
    pub fn pinned_count(&self) -> usize {
        self.pinned_guards.len()
    }

    /// Transfers ownership of all acquired `PinnedResourceGuard`s into a submittable `PreparedFrame`.
    #[must_use]
    pub fn into_prepared_frame(self, revision: Revision, op_count: u32) -> PreparedFrame {
        PreparedFrame {
            revision,
            op_count,
            pinned_guards: self.pinned_guards,
            ledger_inner: Some(self.ledger.inner_handle()),
        }
    }
}

/// Generation-verified submittable frame token owning actual `PinnedResourceGuard`s (private-field encapsulation).
#[derive(Debug)]
pub struct PreparedFrame {
    revision: Revision,
    op_count: u32,
    pinned_guards: Vec<PinnedResourceGuard>,
    ledger_inner: Option<Arc<LedgerInner>>,
}

impl PreparedFrame {
    /// Constructs a prepared frame token for simple backends with no external pinned resources.
    #[must_use]
    pub const fn new(revision: Revision, op_count: u32, _pinned_resources: u32) -> Self {
        Self {
            revision,
            op_count,
            pinned_guards: Vec::new(),
            ledger_inner: None,
        }
    }

    /// Returns the corresponding scene revision.
    #[must_use]
    pub const fn revision(&self) -> Revision {
        self.revision
    }

    /// Returns the total encoded operation count.
    #[must_use]
    pub const fn op_count(&self) -> u32 {
        self.op_count
    }

    /// Returns the number of resources pinned for this frame.
    #[must_use]
    pub fn pinned_resources(&self) -> u32 {
        u32::try_from(self.pinned_guards.len()).unwrap_or(u32::MAX)
    }

    /// Moves this frame's real pins into a ledger-owned submission record.
    pub fn into_submission_lease(self, submission_id: SubmissionId) -> SubmissionLease {
        let Some(inner) = self.ledger_inner else {
            return SubmissionLease::unbound(submission_id);
        };
        inner
            .register_submission(submission_id, self.pinned_guards)
            .unwrap_or_else(|_| SubmissionLease::unbound(submission_id))
    }
}

impl From<CanvasError> for RenderError {
    fn from(error: CanvasError) -> Self {
        match error {
            CanvasError::NonFiniteGeometry => {
                Self::ExtensionFailed("canvas geometry is non-finite")
            }
            CanvasError::InvalidStrokeWidth => {
                Self::ExtensionFailed("canvas stroke width is invalid")
            }
            CanvasError::CommandLimitExceeded => {
                Self::ExtensionFailed("canvas command limit exceeded")
            }
            CanvasError::PainterRejected(reason) => Self::ExtensionFailed(reason),
        }
    }
}

impl From<SurfaceError> for RenderError {
    fn from(error: SurfaceError) -> Self {
        match error {
            SurfaceError::InvalidDimensions => {
                Self::ExtensionFailed("external surface dimensions are invalid")
            }
            SurfaceError::StaleDeviceGeneration { .. } => Self::DeviceLost,
            SurfaceError::Unavailable => Self::ExtensionFailed("external surface is unavailable"),
            SurfaceError::ImportFailed(reason) => Self::ExtensionFailed(reason),
        }
    }
}

/// Unified graphics render backend contract (implemented by `kpui_hal_d3d11` and `kpui_renderer_cpu`).
pub trait RenderBackend: fmt::Debug {
    /// Queries backend texture limits, partial present, and software/hardware adapter capabilities.
    fn capabilities(&self) -> RenderCapabilities;

    /// Validates atlas residency generations, pins frame resources, and uploads instance buffers.
    fn prepare(
        &mut self,
        plan: &FramePlan,
        resources: &mut FrameResources<'_>,
    ) -> Result<PreparedFrame, RenderError>;

    /// Submits a prepared frame to the target surface and returns a `SubmissionId` for fence polling.
    fn submit(
        &mut self,
        frame: PreparedFrame,
        target: SurfaceId,
    ) -> Result<SubmissionId, RenderError>;

    /// Non-blockingly polls the most recently completed GPU submission ID for releasing unpinned resources.
    fn poll_completed(&mut self) -> Result<SubmissionId, RenderError>;

    /// Rebuilds the underlying graphics device and advances ledger `DeviceGeneration` after `RenderError::DeviceLost`.
    fn recover(&mut self) -> Result<(), RenderError>;
}
