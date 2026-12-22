// @author kongweiguang

//! Cross-platform window host contract `PlatformHost`, stepped surface extent `SurfaceExtent`, coalesced waker, and beyond-window popup host `PlatformPopupHost`.

pub mod surface;

use core::fmt;
use kpui_types::{Point, Px, Rect, ScaleFactor, Size};

pub use surface::{CoalescedWaker, SurfaceExtent, WindowConfig};

/// Unique handle for a logical window.
#[repr(transparent)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct WindowId(pub u64);

/// Unique handle for a popup/popover surface that may extend beyond the main window bounds.
#[repr(transparent)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct PopupId(pub u64);

/// Event-loop wait timeout deadline (monotonic milliseconds; private field).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Deadline {
    millis_from_start: u64,
}

impl Deadline {
    /// Constructs a millisecond deadline relative to runtime start.
    #[inline]
    #[must_use]
    pub const fn from_millis(millis_from_start: u64) -> Self {
        Self { millis_from_start }
    }

    /// Returns the deadline timestamp in milliseconds.
    #[inline]
    #[must_use]
    pub const fn millis(self) -> u64 {
        self.millis_from_start
    }
}

/// Cross-platform cursor icon variants.
#[non_exhaustive]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum CursorIcon {
    #[default]
    Default,
    Pointer,
    Text,
    Grab,
    Grabbing,
    EwResize,
    NsResize,
    NeswResize,
    NwseResize,
    NotAllowed,
    Wait,
    Hidden,
}

/// Platform host and swapchain sizing errors (corresponds to diagnostic code `KUI025`).
#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PlatformError {
    /// Initial window dimensions or config are invalid (e.g., `NaN`, `Inf`, or `<= 0`).
    InvalidWindowConfig,
    /// Requested physical surface dimensions exceed the `16,384` GPU hardware texture limit.
    SurfaceDimensionOutOfRange { width: u32, height: u32 },
    /// References a non-existent or destroyed `WindowId`.
    UnknownWindow(WindowId),
    /// References a non-existent or closed `PopupId`.
    UnknownPopup(PopupId),
    /// Host event loop has already shut down.
    HostClosed,
    /// Underlying OS windowing call failed.
    BackendFailure(&'static str),
}

impl fmt::Display for PlatformError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidWindowConfig => write!(f, "window configuration dimensions are invalid"),
            Self::SurfaceDimensionOutOfRange { width, height } => {
                write!(f, "surface dimensions {width}x{height} exceed 16384 limit")
            }
            Self::UnknownWindow(id) => write!(f, "unknown window id {}", id.0),
            Self::UnknownPopup(id) => write!(f, "unknown popup id {}", id.0),
            Self::HostClosed => write!(f, "platform host event loop is closed"),
            Self::BackendFailure(msg) => write!(f, "platform backend failure: {msg}"),
        }
    }
}

impl core::error::Error for PlatformError {}

/// Normalized cross-platform input and window-lifecycle events (`#[non_exhaustive]` keeps future trackpad gestures source-compatible).
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq)]
pub enum PlatformEvent {
    Resized {
        window: WindowId,
        size: Size<Px>,
        scale_factor: ScaleFactor,
    },
    Minimized {
        window: WindowId,
    },
    ScaleFactorChanged {
        window: WindowId,
        scale_factor: ScaleFactor,
    },
    PointerMoved {
        window: WindowId,
        position: Point<Px>,
    },
    Focused {
        window: WindowId,
        focused: bool,
    },
    OutsidePress,
    WakeRequested,
    IdleTimeout,
    CloseRequested {
        window: WindowId,
    },
}

/// Commands issued to the OS windowing layer during `Phase::Effects`.
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq)]
pub enum PlatformCommand {
    /// Updates the native window titlebar text.
    SetTitle { window: WindowId, title: String },
    /// Switches the pointer cursor shape.
    SetCursor {
        window: WindowId,
        cursor: CursorIcon,
    },
    /// Updates the IME candidate-window anchor rectangle (logical pixels in window client coordinates).
    SetImeCursorArea { window: WindowId, area: Rect<Px> },
    /// Requests a redraw of the target window on the next vsync slot.
    RequestRedraw { window: WindowId },
}

/// One of the eight open extension families: cross-platform native window and zero-idle-wake host contract.
pub trait PlatformHost: fmt::Debug {
    /// Validates `config` and creates a native top-level window.
    fn create_window(&mut self, config: WindowConfig) -> Result<WindowId, PlatformError>;

    /// Blocks until the next platform event or `deadline` (passing `None` with no timers yields 0% CPU zero-wake sleep).
    fn next_event(&mut self, deadline: Option<Deadline>) -> Result<PlatformEvent, PlatformError>;

    /// Triggers a coalesced wake from any thread.
    fn request_wakeup(&self) -> Result<(), PlatformError>;

    /// Applies a single platform window side-effect command.
    fn apply(&mut self, command: PlatformCommand) -> Result<(), PlatformError>;

    /// Requests closing and releasing the specified top-level window.
    fn close_window(&mut self, window: WindowId) -> Result<(), PlatformError>;
}

/// Physical popup backing mode (accommodates independent OS surfaces on Windows and constrained Wayland compositors).
#[non_exhaustive]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum PopupPlacementMode {
    /// Independent transparent OS surface able to extend beyond a tiny parent window (Windows / `macOS` default).
    #[default]
    BeyondWindowSurface,
    /// Falls back to an in-window collision-flipping overlay under restricted environments (headless tests or sandboxes).
    InWindowOverlay,
}

/// Positioning descriptor for popup menus, completion lists, and popovers (seam builder with private fields).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PopupFrame {
    parent: WindowId,
    anchor_in_window: Rect<Px>,
    content_size: Size<Px>,
    dismiss_on_outside_press: bool,
}

impl PopupFrame {
    /// Constructs a popup surface layout request anchored to `anchor_in_window`.
    #[must_use]
    pub const fn new(parent: WindowId, anchor_in_window: Rect<Px>, content_size: Size<Px>) -> Self {
        Self {
            parent,
            anchor_in_window,
            content_size,
            dismiss_on_outside_press: true,
        }
    }

    /// Controls whether pressing outside the popup automatically dispatches `PlatformEvent::OutsidePress`.
    #[must_use]
    pub const fn with_dismiss_on_outside_press(mut self, dismiss: bool) -> Self {
        self.dismiss_on_outside_press = dismiss;
        self
    }

    /// Owning parent window handle.
    #[must_use]
    pub const fn parent(&self) -> WindowId {
        self.parent
    }

    /// Anchor bounding box in parent window client coordinates.
    #[must_use]
    pub const fn anchor_in_window(&self) -> Rect<Px> {
        self.anchor_in_window
    }

    /// Desired logical size of the popup surface.
    #[must_use]
    pub const fn content_size(&self) -> Size<Px> {
        self.content_size
    }

    /// Whether pressing outside automatically dismisses the popup.
    #[must_use]
    pub const fn dismiss_on_outside_press(&self) -> bool {
        self.dismiss_on_outside_press
    }
}

/// One of the eight open extension families (bridge pattern): single-logical-tree beyond-window popup surface host contract.
pub trait PlatformPopupHost: fmt::Debug {
    /// Returns the physical popup backing mode supported by this host.
    fn placement_mode(&self) -> PopupPlacementMode;

    /// Queries the usable monitor work area containing the parent anchor (excludes taskbar for four-way flip placement).
    fn available_screen_room(&self, anchor_in_window: Point<Px>) -> Option<Rect<Px>>;

    /// Creates and displays a non-activating (`WS_EX_NOACTIVATE`) beyond-window popup surface without breaking main-window keyboard focus or IME.
    fn show_popup(&mut self, frame: PopupFrame) -> Result<PopupId, PlatformError>;

    /// Updates the position or size of an open popup surface without flicker.
    fn update_popup(&mut self, id: PopupId, frame: PopupFrame) -> Result<(), PlatformError>;

    /// Hides and reclaims the specified popup surface.
    fn hide_popup(&mut self, id: PopupId) -> Result<(), PlatformError>;
}
