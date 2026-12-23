// @author kongweiguang

#![deny(unsafe_code)]

//! Three-tier open render extension contracts (`CanvasPainter`, `RenderPass`, `ExternalSurface`), dedicated error enums, and private-field capability contexts.

use crate::ledger::{DeviceGeneration, RenderError};
use core::fmt;
use kpui_scene::SurfaceId;
use kpui_types::{Color, DevicePx, Px, Rect, Revision, Size};

mod external_surface;
pub use external_surface::{
    AcquireSync, AcquiredSurfaceGuard, ChromaSiting, ExternalAlphaMode, ExternalColorSpace,
    ExternalSurfaceCapabilities, ExternalSurfaceDesc, ExternalSurfaceFormat, Nv12Matrix,
    Nv12Params, Nv12Range, ReleaseReason, ReleaseTicket, SurfaceFenceTicket,
};

/// Errors from `CanvasPainter::paint` 2D vector canvas recording and geometry validation (doc `03` §5.4).
#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CanvasError {
    /// Drawing primitive contains `NaN`, `Inf`, negative dimensions, or overflowing coordinates.
    NonFiniteGeometry,
    /// Stroke width is non-finite or `< 0.0`.
    InvalidStrokeWidth,
    /// Per-canvas, per-frame command count exceeded the safety limit.
    CommandLimitExceeded,
    /// Custom canvas extension explicitly reported a failure.
    PainterRejected(&'static str),
}

impl fmt::Display for CanvasError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NonFiniteGeometry => write!(f, "canvas primitive contains non-finite geometry"),
            Self::InvalidStrokeWidth => {
                write!(f, "canvas stroke width must be finite and >= 0.0")
            }
            Self::CommandLimitExceeded => write!(f, "canvas command count limit exceeded"),
            Self::PainterRejected(msg) => write!(f, "canvas painter rejected frame: {msg}"),
        }
    }
}

impl core::error::Error for CanvasError {}

/// Errors from `ExternalSurface::acquire` when importing external shared textures or sub-compositor layers (doc `03` §5.4).
#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SurfaceError {
    /// External surface physical pixel dimensions are non-positive or exceed hardware texture limits.
    InvalidDimensions,
    /// External shared handle belongs to an expired graphics device generation.
    StaleDeviceGeneration {
        expected: DeviceGeneration,
        actual: DeviceGeneration,
    },
    /// External video stream or sub-compositor producer currently has no available frame.
    Unavailable,
    /// Importing the underlying shared handle or sync fence failed.
    ImportFailed(&'static str),
}

impl fmt::Display for SurfaceError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidDimensions => write!(f, "external surface dimensions are invalid"),
            Self::StaleDeviceGeneration { expected, actual } => write!(
                f,
                "external surface generation {} does not match host {}",
                actual.0, expected.0
            ),
            Self::Unavailable => write!(f, "external surface producer frame unavailable"),
            Self::ImportFailed(msg) => write!(f, "external surface import failed: {msg}"),
        }
    }
}

impl core::error::Error for SurfaceError {}

/// 2D vector command recording context passed to `CanvasPainter::paint` (Pattern 1: private-field encapsulation).
#[derive(Debug, Default)]
pub struct CanvasCtx {
    clear_color: Option<Color>,
    command_count: usize,
}

impl CanvasCtx {
    /// Creates an empty canvas recording context.
    #[must_use]
    pub const fn new() -> Self {
        Self {
            clear_color: None,
            command_count: 0,
        }
    }

    /// Sets the canvas background clear command.
    pub fn clear(&mut self, color: Color) {
        self.clear_color = Some(color);
        self.command_count += 1;
    }

    /// Records an axis-aligned filled logical rectangle (rejects non-finite geometry).
    pub fn fill_rect(&mut self, rect: Rect<Px>, _color: Color) -> Result<(), CanvasError> {
        if !rect.is_valid_finite() {
            return Err(CanvasError::NonFiniteGeometry);
        }
        self.command_count += 1;
        Ok(())
    }

    /// Records a stroked rectangle command.
    pub fn stroke_rect(
        &mut self,
        rect: Rect<Px>,
        stroke_width: Px,
        _color: Color,
    ) -> Result<(), CanvasError> {
        if !rect.is_valid_finite() {
            return Err(CanvasError::NonFiniteGeometry);
        }
        if !stroke_width.0.is_finite() || stroke_width.0 < 0.0 {
            return Err(CanvasError::InvalidStrokeWidth);
        }
        self.command_count += 1;
        Ok(())
    }

    /// Returns the recorded clear color.
    #[must_use]
    pub const fn clear_color(&self) -> Option<Color> {
        self.clear_color
    }

    /// Returns the number of valid draw commands recorded.
    #[must_use]
    pub const fn command_count(&self) -> usize {
        self.command_count
    }
}

/// One of the eight open extension points (Level-1): backend-agnostic retained 2D vector canvas painter contract.
pub trait CanvasPainter: fmt::Debug + Send + Sync + 'static {
    /// Records content-space vector geometry commands into the encapsulated `CanvasCtx`.
    fn paint(&self, cx: &mut CanvasCtx) -> Result<(), CanvasError>;

    /// Declares the conservative logical bounding box of painted content (used for culling and damage expansion).
    fn paint_bounds(&self) -> Rect<Px>;
}

/// Resource dependency and fallback declaration for a custom GPU `RenderPass` (private fields with Seam Builder pattern).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PassRequirements {
    damage_padding_px: u16,
    cacheable: bool,
    reads_backdrop: bool,
    cpu_fallback: bool,
}

impl Default for PassRequirements {
    fn default() -> Self {
        Self::new()
    }
}

impl PassRequirements {
    /// Constructs default pass requirements: cacheable, no backdrop read, and zero extra damage padding.
    #[must_use]
    pub const fn new() -> Self {
        Self {
            damage_padding_px: 0,
            cacheable: true,
            reads_backdrop: false,
            cpu_fallback: false,
        }
    }

    /// Declares extra physical-pixel dirty-rect padding needed for filters or glow effects.
    #[must_use]
    pub const fn with_damage_padding_px(mut self, padding: u16) -> Self {
        self.damage_padding_px = padding;
        self
    }

    /// Declares whether the output may be cached across frames when inputs are unchanged.
    #[must_use]
    pub const fn with_cacheable(mut self, cacheable: bool) -> Self {
        self.cacheable = cacheable;
        self
    }

    /// Declares whether the pass samples composited pixels below it (if `true`, the planner inserts a hard barrier forbidding batch reordering across it).
    #[must_use]
    pub const fn with_reads_backdrop(mut self, reads_backdrop: bool) -> Self {
        self.reads_backdrop = reads_backdrop;
        self
    }

    /// Declares whether an equivalent software fallback exists on CPU-only backends.
    #[must_use]
    pub const fn with_cpu_fallback(mut self, cpu_fallback: bool) -> Self {
        self.cpu_fallback = cpu_fallback;
        self
    }

    /// Returns the extra physical-pixel damage padding radius.
    #[must_use]
    pub const fn damage_padding_px(&self) -> u16 {
        self.damage_padding_px
    }

    /// Returns whether cross-frame caching is allowed.
    #[must_use]
    pub const fn is_cacheable(&self) -> bool {
        self.cacheable
    }

    /// Returns whether the pass reads underlying backdrop pixels.
    #[must_use]
    pub const fn reads_backdrop(&self) -> bool {
        self.reads_backdrop
    }

    /// Returns whether a software CPU fallback is available.
    #[must_use]
    pub const fn has_cpu_fallback(&self) -> bool {
        self.cpu_fallback
    }
}

/// Resource upload preparation context passed to `RenderPass::prepare` (private-field encapsulation).
#[derive(Debug)]
pub struct PrepareCtx {
    device_generation: DeviceGeneration,
    viewport: Size<DevicePx>,
}

impl PrepareCtx {
    /// Constructs a prepare context for the given device generation and target viewport.
    #[must_use]
    pub const fn new(device_generation: DeviceGeneration, viewport: Size<DevicePx>) -> Self {
        Self {
            device_generation,
            viewport,
        }
    }

    /// Active device generation.
    #[must_use]
    pub const fn device_generation(&self) -> DeviceGeneration {
        self.device_generation
    }

    /// Target physical viewport size.
    #[must_use]
    pub const fn viewport(&self) -> Size<DevicePx> {
        self.viewport
    }
}

/// Command encoding context passed to `RenderPass::encode` (private-field encapsulation).
#[derive(Debug, Default)]
pub struct PassEncoder {
    draw_calls: u32,
}

impl PassEncoder {
    /// Creates an empty pass encoder.
    #[must_use]
    pub const fn new() -> Self {
        Self { draw_calls: 0 }
    }

    /// Records a single underlying instanced draw submission.
    pub fn record_draw(&mut self, instance_count: u32) {
        if instance_count > 0 {
            self.draw_calls = self.draw_calls.saturating_add(1);
        }
    }

    /// Number of draw calls recorded.
    #[must_use]
    pub const fn draw_calls(&self) -> u32 {
        self.draw_calls
    }
}

/// One of the eight open extension points (Level-2): custom GPU render pipeline contract bound to build-time AOT-compiled shaders.
pub trait RenderPass: fmt::Debug + Send + Sync + 'static {
    /// Declares pipeline barrier, backdrop read, and damage padding requirements.
    fn requirements(&self) -> PassRequirements;

    /// Prepares or updates constant/vertex buffers prior to command submission.
    fn prepare(&mut self, cx: &mut PrepareCtx) -> Result<(), RenderError>;

    /// Encodes draw commands into the current render target.
    fn encode(&self, cx: &mut PassEncoder) -> Result<(), RenderError>;

    /// Releases associated native shader resource handles on device loss.
    fn on_device_lost(&mut self);
}

/// External texture import context passed to `ExternalSurface::acquire` (private-field encapsulation).
#[derive(Debug)]
pub struct ImportCtx {
    device_generation: DeviceGeneration,
    registered_desc: Option<ExternalSurfaceDesc>,
}

impl ImportCtx {
    /// Constructs an external surface import context bound to the current device generation.
    #[must_use]
    pub const fn new(device_generation: DeviceGeneration) -> Self {
        Self {
            device_generation,
            registered_desc: None,
        }
    }

    /// Clears a prior descriptor binding before the next import attempt.
    pub fn begin_import(&mut self) {
        self.registered_desc = None;
    }

    /// Registers checked producer metadata before acquiring the legacy import lease.
    pub fn register_desc(&mut self, desc: ExternalSurfaceDesc) -> Result<(), SurfaceError> {
        desc.validate()?;
        if let Some(registered) = self.registered_desc {
            if registered != desc {
                return Err(SurfaceError::ImportFailed(
                    "conflicting external surface descriptors",
                ));
            }
            return Ok(());
        }
        self.registered_desc = Some(desc);
        Ok(())
    }

    /// Returns producer metadata registered for the current import operation.
    #[must_use]
    pub const fn registered_desc(&self) -> Option<ExternalSurfaceDesc> {
        self.registered_desc
    }

    /// Active device generation.
    #[must_use]
    pub const fn device_generation(&self) -> DeviceGeneration {
        self.device_generation
    }
}

/// Single-frame lease snapshot for an acquired external shared texture or sub-compositor surface (private-field encapsulation).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SurfaceLease {
    surface_id: SurfaceId,
    size_px: Size<DevicePx>,
    revision: Revision,
}

impl SurfaceLease {
    /// Constructs a per-frame lease snapshot for an external surface.
    #[must_use]
    pub const fn new(surface_id: SurfaceId, size_px: Size<DevicePx>, revision: Revision) -> Self {
        Self {
            surface_id,
            size_px,
            revision,
        }
    }

    /// Returns the logical surface ID.
    #[must_use]
    pub const fn surface_id(&self) -> SurfaceId {
        self.surface_id
    }

    /// Returns the external frame's physical pixel dimensions.
    #[must_use]
    pub const fn size_px(&self) -> Size<DevicePx> {
        self.size_px
    }

    /// Returns the frame content revision stamp.
    #[must_use]
    pub const fn revision(&self) -> Revision {
        self.revision
    }
}

/// One of the eight open extension points (Level-3): external native shared texture, hardware-decoded video frame, or `WebView` sub-layer composition contract.
pub trait ExternalSurface: fmt::Debug + Send + Sync + 'static {
    /// Acquires and pins the latest available external surface lease for the current frame's composition.
    ///
    /// Implementations should return `Unavailable` when no frame is ready and must not wait without a bound.
    fn acquire(&mut self, cx: &mut ImportCtx) -> Result<SurfaceLease, SurfaceError>;

    /// Returns checked metadata before acquisition when the producer can describe its surface.
    fn descriptor(&self) -> Option<ExternalSurfaceDesc> {
        None
    }

    /// Acquires a ready frame under a drop-safe release ticket without blocking on pending sync.
    fn acquire_guard(
        &mut self,
        cx: &mut ImportCtx,
        producer_frame: u64,
        acquire_sync: AcquireSync,
        release: ReleaseTicket,
    ) -> Result<Option<AcquiredSurfaceGuard>, SurfaceError> {
        if !acquire_sync.is_ready() {
            release.cancel();
            return Ok(None);
        }
        cx.begin_import();
        if let Some(desc) = self.descriptor() {
            cx.register_desc(desc)?;
        }
        let import = self.acquire(cx)?;
        if let Some(desc) = cx.registered_desc() {
            desc.validate_lease(&import)?;
        }
        Ok(Some(AcquiredSurfaceGuard::new(
            import,
            producer_frame,
            acquire_sync,
            release,
        )))
    }

    /// Returns the monotonically increasing content revision (unchanged revisions need not trigger host redraws).
    fn content_version(&self) -> Revision;

    /// Indicates whether this external layer is fully opaque (opaque surfaces can participate in `WARP` / CPU occlusion culling).
    fn is_opaque(&self) -> bool;
}
