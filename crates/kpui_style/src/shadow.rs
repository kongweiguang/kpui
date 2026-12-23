// @author kongweiguang

//! Semantic elevation levels and theme-resolved shadow geometry.

use crate::ColorVal;
use kpui_types::{Point, Px};

/// Stable theme elevation tokens used to select a `ShadowSpec`.
#[non_exhaustive]
#[repr(u8)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Elevation {
    /// No raised surface shadow.
    #[default]
    Flat = 0,
    /// Small separation for controls and cards.
    Low = 1,
    /// Raised panels and menus.
    Medium = 2,
    /// Floating tooltips and transient surfaces.
    High = 3,
    /// Large overlays.
    Overlay = 4,
    /// Modal surfaces above the overlay stack.
    Modal = 5,
}

impl Elevation {
    /// Returns the stable slot used by theme shadow tables.
    #[must_use]
    pub const fn index(self) -> usize {
        self as usize
    }
}

/// Theme-owned Gaussian shadow parameters; color is applied after grayscale mask generation.
#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ShadowSpec {
    sigma: Px,
    spread: Px,
    offset: Point<Px>,
    color: ColorVal,
}

impl Default for ShadowSpec {
    fn default() -> Self {
        Self::new(
            Px(0.0),
            Px(0.0),
            Point::new(Px(0.0), Px(0.0)),
            ColorVal::TRANSPARENT,
        )
    }
}

impl ShadowSpec {
    /// Creates a shadow specification in physical mask pixels and a premultiplied theme color.
    #[must_use]
    pub const fn new(sigma: Px, spread: Px, offset: Point<Px>, color: ColorVal) -> Self {
        Self {
            sigma,
            spread,
            offset,
            color,
        }
    }

    /// Replaces the finite Gaussian standard deviation.
    #[must_use]
    pub const fn with_sigma(mut self, sigma: Px) -> Self {
        self.sigma = sigma;
        self
    }

    /// Replaces the signed silhouette expansion in physical pixels.
    #[must_use]
    pub const fn with_spread(mut self, spread: Px) -> Self {
        self.spread = spread;
        self
    }

    /// Replaces the physical shadow offset.
    #[must_use]
    pub const fn with_offset(mut self, offset: Point<Px>) -> Self {
        self.offset = offset;
        self
    }

    /// Replaces the theme-resolved shadow color.
    #[must_use]
    pub const fn with_color(mut self, color: ColorVal) -> Self {
        self.color = color;
        self
    }

    /// Returns the Gaussian standard deviation.
    #[must_use]
    pub const fn sigma(self) -> Px {
        self.sigma
    }

    /// Returns the signed silhouette expansion.
    #[must_use]
    pub const fn spread(self) -> Px {
        self.spread
    }

    /// Returns the shadow offset.
    #[must_use]
    pub const fn offset(self) -> Point<Px> {
        self.offset
    }

    /// Returns the theme-resolved premultiplied color descriptor.
    #[must_use]
    pub const fn color(self) -> ColorVal {
        self.color
    }
}
