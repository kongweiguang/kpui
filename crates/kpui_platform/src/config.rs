// @author kongweiguang

//! Validated window launch configuration and stepped physical surface allocation.

use crate::PlatformError;
use kpui_types::{Px, Size};

/// Cross-boundary window configuration with private fields and source-compatible builders.
#[derive(Clone, Debug, PartialEq)]
pub struct WindowConfig {
    title: String,
    initial_size: Size<Px>,
    resizable: bool,
    custom_titlebar: bool,
}

impl WindowConfig {
    /// Creates a resizable window configuration with a custom titlebar enabled.
    #[must_use]
    pub fn new(title: impl Into<String>, initial_size: Size<Px>) -> Self {
        Self {
            title: title.into(),
            initial_size,
            resizable: true,
            custom_titlebar: true,
        }
    }

    /// Constructs and validates a window configuration before it crosses a host boundary.
    pub fn try_new(
        title: impl Into<String>,
        initial_size: Size<Px>,
    ) -> Result<Self, PlatformError> {
        let config = Self::new(title, initial_size);
        config.validate()?;
        Ok(config)
    }

    /// Rejects non-finite, partial-zero, negative, and oversized dimensions; `0x0` denotes minimized.
    pub fn validate(&self) -> Result<(), PlatformError> {
        let width = self.initial_size.width.0;
        let height = self.initial_size.height.0;
        if !width.is_finite() || !height.is_finite() {
            return Err(PlatformError::InvalidWindowConfig);
        }
        if width == 0.0 && height == 0.0 {
            return Ok(());
        }
        if width <= 0.0 || height <= 0.0 {
            return Err(PlatformError::InvalidWindowConfig);
        }
        if width > SurfaceExtent::MAX_TEXTURE_DIM_PX as f32
            || height > SurfaceExtent::MAX_TEXTURE_DIM_PX as f32
        {
            return Err(PlatformError::SurfaceDimensionOutOfRange {
                width: checked_dimension(width),
                height: checked_dimension(height),
            });
        }
        Ok(())
    }

    /// Sets whether users can drag window edges to resize.
    #[must_use]
    pub const fn with_resizable(mut self, resizable: bool) -> Self {
        self.resizable = resizable;
        self
    }

    /// Sets whether to enable a custom integrated titlebar with system Snap Layouts.
    #[must_use]
    pub const fn with_custom_titlebar(mut self, custom_titlebar: bool) -> Self {
        self.custom_titlebar = custom_titlebar;
        self
    }

    /// Returns the window title string.
    #[must_use]
    pub fn title(&self) -> &str {
        &self.title
    }

    /// Returns the initial logical-pixel size.
    #[must_use]
    pub const fn initial_size(&self) -> Size<Px> {
        self.initial_size
    }

    /// Returns whether the configuration starts minimized at `0x0`.
    #[must_use]
    pub const fn is_minimized(&self) -> bool {
        self.initial_size.width.0 == 0.0 && self.initial_size.height.0 == 0.0
    }

    /// Returns whether users can resize the window.
    #[must_use]
    pub const fn is_resizable(&self) -> bool {
        self.resizable
    }

    /// Returns whether the custom titlebar is enabled.
    #[must_use]
    pub const fn has_custom_titlebar(&self) -> bool {
        self.custom_titlebar
    }
}

/// Physical viewport dimensions and 256-pixel stepped backing allocation.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SurfaceExtent {
    viewport_width_px: u32,
    viewport_height_px: u32,
    allocated_width_px: u32,
    allocated_height_px: u32,
    minimized: bool,
}

impl SurfaceExtent {
    /// Backing allocation step in physical pixels.
    pub const STEP_PX: u32 = 256;
    /// Independent-axis shrink threshold in physical pixels.
    pub const SHRINK_HYSTERESIS_PX: u32 = 512;
    /// Maximum supported 2D texture dimension.
    pub const MAX_TEXTURE_DIM_PX: u32 = 16_384;

    /// Creates an extent after rejecting dimensions beyond the hardware texture limit.
    pub const fn new(width: u32, height: u32) -> Result<Self, PlatformError> {
        if width > Self::MAX_TEXTURE_DIM_PX || height > Self::MAX_TEXTURE_DIM_PX {
            return Err(PlatformError::SurfaceDimensionOutOfRange { width, height });
        }
        let minimized = width == 0 || height == 0;
        Ok(Self {
            viewport_width_px: width,
            viewport_height_px: height,
            allocated_width_px: if minimized {
                Self::STEP_PX
            } else {
                Self::align_step(width)
            },
            allocated_height_px: if minimized {
                Self::STEP_PX
            } else {
                Self::align_step(height)
            },
            minimized,
        })
    }

    /// Alias for `new` retained for callers that prefer an explicit checked constructor name.
    pub const fn try_new(width: u32, height: u32) -> Result<Self, PlatformError> {
        Self::new(width, height)
    }

    /// Rounds a validated nonzero dimension up to the next 256-pixel boundary.
    const fn align_step(dim: u32) -> u32 {
        dim.div_ceil(Self::STEP_PX) * Self::STEP_PX
    }

    /// Changes the viewport, preserving independent-axis shrink hysteresis during interactive resize.
    pub fn resize(
        &mut self,
        width: u32,
        height: u32,
        interactive_resize: bool,
    ) -> Result<bool, PlatformError> {
        if width > Self::MAX_TEXTURE_DIM_PX || height > Self::MAX_TEXTURE_DIM_PX {
            return Err(PlatformError::SurfaceDimensionOutOfRange { width, height });
        }
        self.viewport_width_px = width;
        self.viewport_height_px = height;
        if width == 0 || height == 0 {
            self.minimized = true;
            return Ok(false);
        }
        self.minimized = false;
        let changed_width = resize_axis(width, &mut self.allocated_width_px, interactive_resize);
        let changed_height = resize_axis(height, &mut self.allocated_height_px, interactive_resize);
        Ok(changed_width || changed_height)
    }

    /// Returns the active viewport width in physical pixels.
    #[must_use]
    pub const fn viewport_width_px(&self) -> u32 {
        self.viewport_width_px
    }

    /// Returns the active viewport height in physical pixels.
    #[must_use]
    pub const fn viewport_height_px(&self) -> u32 {
        self.viewport_height_px
    }

    /// Returns the active viewport dimensions.
    #[must_use]
    pub const fn viewport_px(&self) -> (u32, u32) {
        (self.viewport_width_px, self.viewport_height_px)
    }

    /// Returns the allocated backing width.
    #[must_use]
    pub const fn allocated_width_px(&self) -> u32 {
        self.allocated_width_px
    }

    /// Returns the allocated backing height.
    #[must_use]
    pub const fn allocated_height_px(&self) -> u32 {
        self.allocated_height_px
    }

    /// Returns the allocated backing dimensions.
    #[must_use]
    pub const fn allocated_px(&self) -> (u32, u32) {
        (self.allocated_width_px, self.allocated_height_px)
    }

    /// Returns whether the viewport is minimized and rendering should pause.
    #[must_use]
    pub const fn is_minimized(&self) -> bool {
        self.minimized
    }
}

/// Reallocates one axis only when it grows past capacity or clears its shrink threshold.
fn resize_axis(viewport: u32, allocated: &mut u32, interactive_resize: bool) -> bool {
    if viewport > *allocated {
        *allocated = SurfaceExtent::align_step(viewport);
        return true;
    }
    let slack = *allocated - viewport;
    if !interactive_resize && slack >= SurfaceExtent::SHRINK_HYSTERESIS_PX {
        *allocated = SurfaceExtent::align_step(viewport);
        return true;
    }
    false
}

/// Converts a validated positive float dimension for a structured range error.
fn checked_dimension(value: f32) -> u32 {
    if value >= u32::MAX as f32 {
        u32::MAX
    } else {
        value.ceil() as u32
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Checks configuration validation and the minimized zero-size exception.
    #[test]
    fn window_config_checks_dimensions_and_supports_minimized_state() {
        let valid = WindowConfig::new("valid", Size::new(Px(640.0), Px(400.0)));
        assert!(valid.validate().is_ok());
        assert!(
            WindowConfig::new("minimized", Size::new(Px(0.0), Px(0.0)))
                .validate()
                .is_ok()
        );
        for size in [
            Size::new(Px(f32::NAN), Px(2.0)),
            Size::new(Px(f32::INFINITY), Px(2.0)),
            Size::new(Px(-1.0), Px(2.0)),
            Size::new(Px(0.0), Px(2.0)),
        ] {
            assert_eq!(
                WindowConfig::new("invalid", size).validate(),
                Err(PlatformError::InvalidWindowConfig)
            );
        }
        assert!(matches!(
            WindowConfig::new("large", Size::new(Px(20_000.0), Px(800.0))).validate(),
            Err(PlatformError::SurfaceDimensionOutOfRange { .. })
        ));
    }

    /// Checks independent 256-pixel axis growth, 512-pixel shrink hysteresis, and interactive suppression.
    #[test]
    fn surface_extent_uses_independent_axis_steps_and_shrink_hysteresis() {
        let mut extent = SurfaceExtent::new(1_020, 1_020).expect("valid dimensions");
        assert_eq!(extent.allocated_px(), (1_024, 1_024));
        assert!(extent.resize(1_030, 1_020, false).expect("valid resize"));
        assert_eq!(extent.allocated_px(), (1_280, 1_024));
        assert!(!extent.resize(1_030, 513, false).expect("valid resize"));
        assert_eq!(extent.allocated_px(), (1_280, 1_024));
        assert!(!extent.resize(1_030, 511, true).expect("interactive resize"));
        assert_eq!(extent.allocated_px(), (1_280, 1_024));
        assert!(extent.resize(1_030, 512, false).expect("settled resize"));
        assert_eq!(extent.allocated_px(), (1_280, 512));
    }

    /// Checks minimization preserves backing allocations and oversize dimensions return an error.
    #[test]
    fn surface_extent_minimize_preserves_backing_and_rejects_oversize() {
        let mut extent = SurfaceExtent::new(1_024, 768).expect("valid dimensions");
        let allocated = extent.allocated_px();
        assert!(!extent.resize(0, 0, false).expect("minimize"));
        assert!(extent.is_minimized());
        assert_eq!(extent.viewport_px(), (0, 0));
        assert_eq!(extent.allocated_px(), allocated);
        assert!(matches!(
            SurfaceExtent::new(16_385, 800),
            Err(PlatformError::SurfaceDimensionOutOfRange { .. })
        ));
        assert!(matches!(
            extent.resize(20_000, 800, false),
            Err(PlatformError::SurfaceDimensionOutOfRange { .. })
        ));
    }
}
