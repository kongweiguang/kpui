// @author kongweiguang

//! Window configuration `WindowConfig`, independent dual-axis hysteresis `256px`-stepped `SurfaceExtent`, and atomic coalescing waker `CoalescedWaker`.

use crate::PlatformError;
use core::sync::atomic::{AtomicBool, Ordering};
use kpui_types::{Px, Size};

/// Cross-boundary window launch configuration (seam builder: private fields + by-value `with_*` + `is_*`/`has_*` getters).
#[derive(Clone, Debug, PartialEq)]
pub struct WindowConfig {
    title: String,
    initial_size: Size<Px>,
    resizable: bool,
    custom_titlebar: bool,
}

impl WindowConfig {
    /// Constructs a window configuration that is resizable and uses a custom titlebar by default.
    #[must_use]
    pub fn new(title: impl Into<String>, initial_size: Size<Px>) -> Self {
        Self {
            title: title.into(),
            initial_size,
            resizable: true,
            custom_titlebar: true,
        }
    }

    /// Sets whether users can drag window edges to resize.
    #[must_use]
    pub const fn with_resizable(mut self, resizable: bool) -> Self {
        self.resizable = resizable;
        self
    }

    /// Sets whether to enable the custom integrated titlebar with system `Snap Layouts`.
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

    /// Whether the window can be resized.
    #[must_use]
    pub const fn is_resizable(&self) -> bool {
        self.resizable
    }

    /// Whether the custom titlebar is enabled.
    #[must_use]
    pub const fn has_custom_titlebar(&self) -> bool {
        self.custom_titlebar
    }
}

/// Stepped over-allocated swapchain size manager (eliminates 20 ms stalls and right-edge black bars from repeated `ResizeBuffers` during 4K drag resizing).
///
/// Design invariants (fixes `A16` arithmetic overflow, coupled axes, and `0x0` minimize crash):
/// 1. All inputs are clamped to `1..=16_384` (`MAX_TEXTURE_DIM_PX == 64 * 256`) using checked/saturating math, preventing `u32` round-up and hysteresis addition overflow;
/// 2. Minimizing to `0x0` sets `minimized = true`, keeps existing non-zero GPU backing buffers allocated, and returns `false` (never allocates a zero-sized texture);
/// 3. **X and Y hysteresis are completely independent**: growing horizontally only recomputes `allocated_width_px` and never shrinks or resets an in-band `allocated_height_px`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SurfaceExtent {
    viewport_width_px: u32,
    viewport_height_px: u32,
    allocated_width_px: u32,
    allocated_height_px: u32,
    minimized: bool,
}

impl SurfaceExtent {
    /// Swapchain physical buffer stepping granularity (`256` physical pixels).
    pub const STEP_PX: u32 = 256;
    /// `Direct3D` 11 per-axis hardware texture limit in physical pixels (`64 * 256 == 16,384`).
    pub const MAX_TEXTURE_DIM_PX: u32 = 16_384;

    #[inline]
    const fn align_step_clamped(dim: u32) -> u32 {
        let clamped = if dim < 1 {
            1
        } else if dim > Self::MAX_TEXTURE_DIM_PX {
            Self::MAX_TEXTURE_DIM_PX
        } else {
            dim
        };
        let steps = clamped.div_ceil(Self::STEP_PX);
        let aligned = steps.saturating_mul(Self::STEP_PX);
        if aligned > Self::MAX_TEXTURE_DIM_PX {
            Self::MAX_TEXTURE_DIM_PX
        } else {
            aligned
        }
    }

    /// Constructs surface sizing state: `width == 0 || height == 0` enters the `is_minimized()` safe state with a `256x256` floor allocation; inputs above `MAX_TEXTURE_DIM_PX` clamp to `16,384`.
    #[must_use]
    pub const fn new(width: u32, height: u32) -> Self {
        let vw = if width > Self::MAX_TEXTURE_DIM_PX {
            Self::MAX_TEXTURE_DIM_PX
        } else {
            width
        };
        let vh = if height > Self::MAX_TEXTURE_DIM_PX {
            Self::MAX_TEXTURE_DIM_PX
        } else {
            height
        };
        Self {
            viewport_width_px: vw,
            viewport_height_px: vh,
            allocated_width_px: Self::align_step_clamped(vw),
            allocated_height_px: Self::align_step_clamped(vh),
            minimized: width == 0 || height == 0,
        }
    }

    /// Strictly validated constructor: returns `PlatformError::SurfaceDimensionOutOfRange` when either dimension exceeds `MAX_TEXTURE_DIM_PX`.
    pub const fn try_new(width: u32, height: u32) -> Result<Self, PlatformError> {
        if width > Self::MAX_TEXTURE_DIM_PX || height > Self::MAX_TEXTURE_DIM_PX {
            return Err(PlatformError::SurfaceDimensionOutOfRange { width, height });
        }
        Ok(Self::new(width, height))
    }

    /// Updates the physical viewport size; returns `true` only when an axis exceeds its allocated ceiling or drops below its independent hysteresis floor (triggering swapchain reallocation).
    pub fn resize(&mut self, width: u32, height: u32) -> bool {
        if width == 0 || height == 0 {
            self.minimized = true;
            self.viewport_width_px = width.min(Self::MAX_TEXTURE_DIM_PX);
            self.viewport_height_px = height.min(Self::MAX_TEXTURE_DIM_PX);
            return false;
        }
        self.minimized = false;
        let vw = width.clamp(1, Self::MAX_TEXTURE_DIM_PX);
        let vh = height.clamp(1, Self::MAX_TEXTURE_DIM_PX);
        self.viewport_width_px = vw;
        self.viewport_height_px = vh;

        let hysteresis = Self::STEP_PX.saturating_mul(2);
        let need_w =
            vw > self.allocated_width_px || vw.saturating_add(hysteresis) < self.allocated_width_px;
        let need_h = vh > self.allocated_height_px
            || vh.saturating_add(hysteresis) < self.allocated_height_px;

        if need_w {
            self.allocated_width_px = Self::align_step_clamped(vw);
        }
        if need_h {
            self.allocated_height_px = Self::align_step_clamped(vh);
        }
        need_w || need_h
    }

    /// Current active viewport width in physical pixels.
    #[must_use]
    pub const fn viewport_width_px(&self) -> u32 {
        self.viewport_width_px
    }

    /// Current active viewport height in physical pixels.
    #[must_use]
    pub const fn viewport_height_px(&self) -> u32 {
        self.viewport_height_px
    }

    /// Current active viewport `(width, height)` in physical pixels.
    #[must_use]
    pub const fn viewport_px(&self) -> (u32, u32) {
        (self.viewport_width_px, self.viewport_height_px)
    }

    /// Allocated backing swapchain width in physical pixels (always `>= 256`).
    #[must_use]
    pub const fn allocated_width_px(&self) -> u32 {
        self.allocated_width_px
    }

    /// Allocated backing swapchain height in physical pixels (always `>= 256`).
    #[must_use]
    pub const fn allocated_height_px(&self) -> u32 {
        self.allocated_height_px
    }

    /// Allocated backing swapchain `(width, height)` in physical pixels.
    #[must_use]
    pub const fn allocated_px(&self) -> (u32, u32) {
        (self.allocated_width_px, self.allocated_height_px)
    }

    /// Whether the window is minimized (`0x0` viewport) with rendering paused.
    #[must_use]
    pub const fn is_minimized(&self) -> bool {
        self.minimized
    }
}

/// Edge-latched zero-drop coalescing waker backed by `AtomicBool` (prevents OS wakeup syscall storms from high-frequency worker messages).
#[derive(Debug, Default)]
pub struct CoalescedWaker {
    pending: AtomicBool,
}

impl CoalescedWaker {
    /// Creates a latch with no pending wake request.
    #[must_use]
    pub const fn new() -> Self {
        Self {
            pending: AtomicBool::new(false),
        }
    }

    /// Requests an event-loop wake; returns `true` only on the rising edge (signaling the caller to issue the real OS wake syscall).
    #[inline]
    pub fn request_wake(&self) -> bool {
        !self.pending.swap(true, Ordering::AcqRel)
    }

    /// Atomically consumes and clears the pending flag; returns `true` if at least one wake occurred since the previous drain.
    #[inline]
    pub fn take_wake(&self) -> bool {
        self.pending.swap(false, Ordering::AcqRel)
    }

    /// Non-destructively checks whether a wake request is pending.
    #[inline]
    #[must_use]
    pub fn is_pending(&self) -> bool {
        self.pending.load(Ordering::Acquire)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn surface_extent_has_independent_xy_hysteresis_and_safe_zero_minimize_and_overflow_clamp() {
        let mut ext = SurfaceExtent::new(1020, 1020);
        assert_eq!(ext.allocated_px(), (1024, 1024));
        assert!(!ext.is_minimized());

        assert!(ext.resize(1020, 1030));
        assert_eq!(ext.allocated_px(), (1024, 1280));
        assert!(!ext.resize(1020, 770));
        assert_eq!(ext.allocated_px(), (1024, 1280));

        assert!(ext.resize(1030, 770));
        assert_eq!(ext.allocated_px(), (1280, 1280));

        assert!(!ext.resize(0, 0));
        assert!(ext.is_minimized());
        assert_eq!(ext.viewport_px(), (0, 0));
        assert_eq!(ext.allocated_px(), (1280, 1280));

        let clamped = SurfaceExtent::new(u32::MAX, u32::MAX);
        assert_eq!(clamped.allocated_px(), (16_384, 16_384));
        assert!(SurfaceExtent::try_new(20_000, 800).is_err());
    }

    #[test]
    fn coalesced_waker_fires_only_on_rising_edge() {
        let waker = CoalescedWaker::new();
        assert!(!waker.is_pending());
        assert!(waker.request_wake());
        assert!(!waker.request_wake());
        assert!(waker.is_pending());
        assert!(waker.take_wake());
        assert!(!waker.take_wake());
    }
}
