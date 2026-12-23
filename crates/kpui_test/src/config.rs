// @author kongweiguang

//! Validated headless host configuration and shared runtime errors.

use crate::EffectLoopError;
use crate::events::DEFAULT_EVENT_SEED;
use core::fmt;
use kpui::platform::PlatformError;
use kpui::text::TextProfile;
use kpui_kernel::ReconcileError;
use kpui_renderer_cpu::ScalarRenderError;
use kpui_types::{Px, ScaleFactor, Size};

/// Clock mode supported by the deterministic host.
#[non_exhaustive]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ClockMode {
    /// Advances only when the test calls `advance_clock_ms`.
    #[default]
    Manual,
}

/// Error returned by configuration and runtime operations.
#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum TestError {
    /// Viewport width or height is `NaN` or infinite.
    NonFiniteViewport,
    /// Viewport width or height is `<= 0.0`.
    NonPositiveViewport,
    /// Scale is outside `ScaleFactor`'s finite `(0.0, 16.0]` domain.
    InvalidScaleFactor(f32),
    /// Virtual time or a timer deadline overflowed `u64` milliseconds.
    ClockOverflow,
    /// The pinned portable backend rejected its embedded font manifest.
    TextBackendUnavailable,
    /// Kernel reconciliation rejected an emitted candidate.
    Reconcile(ReconcileError),
    /// The application emitted an invalid or incomplete chunk.
    Emission(kpui_kernel::EmitError),
    /// The mock platform host rejected an operation.
    Platform(PlatformError),
    /// A committed frame projection failed before producing a snapshot.
    ProjectionFailed,
    /// Strict scalar rendering failed and preserves the exact renderer error variant.
    ScalarRender(ScalarRenderError),
    /// The app could not register or update one of its owned runtime handles.
    ApplicationSetup,
    /// An effect cascade exceeded its deterministic step limit.
    EffectLoop(EffectLoopError),
}

impl fmt::Display for TestError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NonFiniteViewport => write!(f, "test viewport dimensions must be finite"),
            Self::NonPositiveViewport => write!(f, "test viewport dimensions must be > 0.0"),
            Self::InvalidScaleFactor(scale) => {
                write!(
                    f,
                    "test scale factor {scale} must be finite within (0.0, 16.0]"
                )
            }
            Self::ClockOverflow => write!(f, "manual clock deadline overflowed u64 milliseconds"),
            Self::TextBackendUnavailable => {
                write!(f, "pinned portable text backend is unavailable")
            }
            Self::Reconcile(error) => write!(f, "kernel reconciliation failed: {error:?}"),
            Self::Emission(error) => write!(f, "application emission failed: {error}"),
            Self::Platform(error) => write!(f, "mock platform operation failed: {error}"),
            Self::ProjectionFailed => write!(f, "test frame projection failed"),
            Self::ScalarRender(error) => write!(f, "test scalar rendering failed: {error}"),
            Self::ApplicationSetup => write!(f, "test application runtime setup failed"),
            Self::EffectLoop(error) => write!(f, "effect loop exceeded its bound: {error}"),
        }
    }
}

impl core::error::Error for TestError {}

/// Private-field headless environment configuration.
#[derive(Clone, Debug, PartialEq)]
pub struct TestConfig {
    viewport: Size<Px>,
    scale_factor: f32,
    text_profile: TextProfile,
    clock_mode: ClockMode,
    seed: u64,
}

impl Default for TestConfig {
    fn default() -> Self {
        Self::new(Size::new(Px(1280.0), Px(800.0)))
    }
}

impl TestConfig {
    /// Creates a `1280x800`, `1.0x`, portable-text configuration with a manual clock.
    #[must_use]
    pub const fn new(viewport: Size<Px>) -> Self {
        Self {
            viewport,
            scale_factor: 1.0,
            text_profile: TextProfile::PinnedPortable,
            clock_mode: ClockMode::Manual,
            seed: DEFAULT_EVENT_SEED,
        }
    }

    /// Sets the logical viewport dimensions.
    #[must_use]
    pub const fn with_viewport(mut self, viewport: Size<Px>) -> Self {
        self.viewport = viewport;
        self
    }

    /// Sets the virtual display scale factor.
    #[must_use]
    pub const fn with_scale_factor(mut self, scale_factor: f32) -> Self {
        self.scale_factor = scale_factor;
        self
    }

    /// Sets the text layout profile used in headless tests.
    #[must_use]
    pub const fn with_text_profile(mut self, text_profile: TextProfile) -> Self {
        self.text_profile = text_profile;
        self
    }

    /// Sets the deterministic event generation and replay seed.
    #[must_use]
    pub const fn with_seed(mut self, seed: u64) -> Self {
        self.seed = seed;
        self
    }

    /// Validates the viewport and delegates scale bounds to the shared geometry primitive.
    pub fn validate(&self) -> Result<(), TestError> {
        if !self.viewport.width.0.is_finite() || !self.viewport.height.0.is_finite() {
            return Err(TestError::NonFiniteViewport);
        }
        if self.viewport.width.0 <= 0.0 || self.viewport.height.0 <= 0.0 {
            return Err(TestError::NonPositiveViewport);
        }
        if ScaleFactor::new(f64::from(self.scale_factor)).is_err() {
            return Err(TestError::InvalidScaleFactor(self.scale_factor));
        }
        Ok(())
    }

    /// Returns the virtual viewport logical size.
    #[must_use]
    pub const fn viewport(&self) -> Size<Px> {
        self.viewport
    }

    /// Returns the requested test scale factor.
    #[must_use]
    pub const fn scale_factor(&self) -> f32 {
        self.scale_factor
    }

    /// Returns the requested text layout profile.
    #[must_use]
    pub const fn text_profile(&self) -> TextProfile {
        self.text_profile
    }

    /// Returns the configured clock mode.
    #[must_use]
    pub const fn clock_mode(&self) -> ClockMode {
        self.clock_mode
    }

    /// Returns the deterministic event seed.
    #[must_use]
    pub const fn seed(&self) -> u64 {
        self.seed
    }
}
