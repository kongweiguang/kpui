// @author kongweiguang

//! Windows native `Win32` + `DirectComposition` window host and reentrancy-safe message dispatch layer.

use kpui_platform::{SurfaceExtent, WindowConfig};

/// Windows platform host facade.
#[derive(Debug, Default)]
pub struct Win32PlatformHost;

impl Win32PlatformHost {
    /// Creates a stateless `Win32` platform host instance.
    #[must_use]
    pub const fn new() -> Self {
        Self
    }

    /// Strictly validates window configuration: initial width and height must be finite, positive, and within the hardware texture limit.
    ///
    /// Design constraint (fixes `A16`): checking only `> 0.0` previously let `+inf` through, causing
    /// undefined truncation or creation failures when converting to integer pixel dimensions.
    #[must_use]
    pub fn validate_config(&self, config: &WindowConfig) -> bool {
        let size = config.initial_size();
        let max_dim = SurfaceExtent::MAX_TEXTURE_DIM_PX as f32;
        size.width.0.is_finite()
            && size.height.0.is_finite()
            && size.width.0 > 0.0
            && size.height.0 > 0.0
            && size.width.0 <= max_dim
            && size.height.0 <= max_dim
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kpui_types::{Px, Size};

    #[test]
    fn validate_config_rejects_infinity_nan_zero_and_oversized_dimensions() {
        let host = Win32PlatformHost::new();
        assert!(host.validate_config(&WindowConfig::new(
            "Valid",
            Size::new(Px(1280.0), Px(800.0))
        )));
        assert!(!host.validate_config(&WindowConfig::new(
            "InfWidth",
            Size::new(Px(f32::INFINITY), Px(800.0))
        )));
        assert!(!host.validate_config(&WindowConfig::new(
            "NanHeight",
            Size::new(Px(1280.0), Px(f32::NAN))
        )));
        assert!(!host.validate_config(&WindowConfig::new("Zero", Size::new(Px(0.0), Px(800.0)))));
        assert!(!host.validate_config(&WindowConfig::new(
            "Huge",
            Size::new(Px(30_000.0), Px(800.0))
        )));
    }
}
