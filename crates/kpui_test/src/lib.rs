// @author kongweiguang

//! Deterministic headless test host configuration (`TestConfig`) and incremental workload hard-budget assertions (`Budget`).

use core::fmt;
use kpui::text::TextProfile;
use kpui_types::{Px, Size};

/// Logical clock advancement mode for the headless test host.
#[non_exhaustive]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ClockMode {
    /// Deterministic manual clock stepped explicitly in milliseconds by tests (eliminating OS sleep jitter).
    #[default]
    Manual,
}

/// Error returned by test host configuration and validation.
#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum TestError {
    /// Viewport width or height is `NaN` or infinite.
    NonFiniteViewport,
    /// Viewport width or height is `<= 0.0`.
    NonPositiveViewport,
    /// `scale_factor` is non-finite or outside the valid physical range `0.25..=8.0`.
    InvalidScaleFactor(f32),
}

impl fmt::Display for TestError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NonFiniteViewport => write!(f, "test viewport dimensions must be finite"),
            Self::NonPositiveViewport => write!(f, "test viewport dimensions must be > 0.0"),
            Self::InvalidScaleFactor(s) => {
                write!(f, "test scale_factor {s} must be finite within 0.25..=8.0")
            }
        }
    }
}

impl core::error::Error for TestError {}

/// Headless test environment configuration (Seam Builder pattern: private fields, `with_*` builders, `validate` check).
#[derive(Clone, Debug, PartialEq)]
pub struct TestConfig {
    viewport: Size<Px>,
    scale_factor: f32,
    text_profile: TextProfile,
    clock_mode: ClockMode,
}

impl Default for TestConfig {
    fn default() -> Self {
        Self::new(Size::new(Px(1280.0), Px(800.0)))
    }
}

impl TestConfig {
    /// Constructs a default headless config with `1.0x` scale, `PinnedPortable` text layout, and manual clock.
    #[must_use]
    pub const fn new(viewport: Size<Px>) -> Self {
        Self {
            viewport,
            scale_factor: 1.0,
            text_profile: TextProfile::PinnedPortable,
            clock_mode: ClockMode::Manual,
        }
    }

    /// Sets the virtual display DPI scale factor for testing.
    #[must_use]
    pub const fn with_scale_factor(mut self, scale_factor: f32) -> Self {
        self.scale_factor = scale_factor;
        self
    }

    /// Switches the text layout profile used in headless tests.
    #[must_use]
    pub const fn with_text_profile(mut self, text_profile: TextProfile) -> Self {
        self.text_profile = text_profile;
        self
    }

    /// Validates that viewport dimensions and `scale_factor` are finite and strictly positive.
    pub fn validate(&self) -> Result<(), TestError> {
        if !self.viewport.width.0.is_finite() || !self.viewport.height.0.is_finite() {
            return Err(TestError::NonFiniteViewport);
        }
        if self.viewport.width.0 <= 0.0 || self.viewport.height.0 <= 0.0 {
            return Err(TestError::NonPositiveViewport);
        }
        if !self.scale_factor.is_finite() || !(0.25..=8.0).contains(&self.scale_factor) {
            return Err(TestError::InvalidScaleFactor(self.scale_factor));
        }
        Ok(())
    }

    /// Returns the virtual viewport logical size.
    #[must_use]
    pub const fn viewport(&self) -> Size<Px> {
        self.viewport
    }

    /// Returns the test scale factor.
    #[must_use]
    pub const fn scale_factor(&self) -> f32 {
        self.scale_factor
    }

    /// Returns the text layout profile.
    #[must_use]
    pub const fn text_profile(&self) -> TextProfile {
        self.text_profile
    }

    /// Returns the clock advancement mode.
    #[must_use]
    pub const fn clock_mode(&self) -> ClockMode {
        self.clock_mode
    }
}

/// Single-step interaction performance and incremental convergence budget (Seam Builder + `#[non_exhaustive]`: private fields, `with_*` builders, read-only getters).
#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Budget {
    max_emitted_scopes: u32,
    max_measured_nodes: u32,
    max_steady_alloc_bytes: u64,
    max_stale_ids: u32,
}

impl Default for Budget {
    fn default() -> Self {
        Self::new()
    }
}

impl Budget {
    /// Constructs a baseline budget enforcing only `max_stale_ids == 0`; tighten emit/measure/allocation caps per scenario via builder methods.
    #[must_use]
    pub const fn new() -> Self {
        Self {
            max_emitted_scopes: u32::MAX,
            max_measured_nodes: u32::MAX,
            max_steady_alloc_bytes: u64::MAX,
            max_stale_ids: 0,
        }
    }

    /// Sets the maximum number of `Scope`s allowed to re-emit in one interaction step.
    #[must_use]
    pub const fn with_max_emitted_scopes(mut self, max_emitted_scopes: u32) -> Self {
        self.max_emitted_scopes = max_emitted_scopes;
        self
    }

    /// Sets the maximum number of layout nodes allowed to re-measure in one interaction step.
    #[must_use]
    pub const fn with_max_measured_nodes(mut self, max_measured_nodes: u32) -> Self {
        self.max_measured_nodes = max_measured_nodes;
        self
    }

    /// Sets the maximum steady-state heap allocation bytes permitted during a warm interaction window (e.g., `0` bytes hard gate).
    #[must_use]
    pub const fn with_max_steady_alloc_bytes(mut self, max_steady_alloc_bytes: u64) -> Self {
        self.max_steady_alloc_bytes = max_steady_alloc_bytes;
        self
    }

    /// Sets the maximum tolerated stale generational handle hits (normally `0` in production-grade tests).
    #[must_use]
    pub const fn with_max_stale_ids(mut self, max_stale_ids: u32) -> Self {
        self.max_stale_ids = max_stale_ids;
        self
    }

    /// Returns the max permitted re-emitted `Scope` count.
    #[must_use]
    pub const fn max_emitted_scopes(&self) -> u32 {
        self.max_emitted_scopes
    }

    /// Returns the max permitted measured node count.
    #[must_use]
    pub const fn max_measured_nodes(&self) -> u32 {
        self.max_measured_nodes
    }

    /// Returns the max permitted steady-state heap allocation bytes.
    #[must_use]
    pub const fn max_steady_alloc_bytes(&self) -> u64 {
        self.max_steady_alloc_bytes
    }

    /// Returns the max permitted stale generational handle accesses.
    #[must_use]
    pub const fn max_stale_ids(&self) -> u32 {
        self.max_stale_ids
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_config_validates_finite_positive_viewport_and_scale_and_budget_encapsulates() {
        assert!(TestConfig::default().validate().is_ok());
        assert_eq!(
            TestConfig::new(Size::new(Px(0.0), Px(600.0))).validate(),
            Err(TestError::NonPositiveViewport)
        );
        assert_eq!(
            TestConfig::new(Size::new(Px(f32::NAN), Px(600.0))).validate(),
            Err(TestError::NonFiniteViewport)
        );
        assert_eq!(
            TestConfig::default().with_scale_factor(0.0).validate(),
            Err(TestError::InvalidScaleFactor(0.0))
        );
        assert_eq!(
            TestConfig::default()
                .with_scale_factor(f32::INFINITY)
                .validate(),
            Err(TestError::InvalidScaleFactor(f32::INFINITY))
        );

        let budget = Budget::new()
            .with_max_emitted_scopes(1)
            .with_max_steady_alloc_bytes(0);
        assert_eq!(budget.max_emitted_scopes(), 1);
        assert_eq!(budget.max_steady_alloc_bytes(), 0);
        assert_eq!(budget.max_stale_ids(), 0);
    }
}
