// @author kongweiguang

//! Cross-platform window contracts, normalized events, surface sizing, and idle wake policy.

#![deny(unsafe_code)]

pub mod command;
pub mod config;
pub mod event;
pub mod idle;
pub mod mock;
pub mod surface;

use core::fmt;
use kpui_types::{Point, Px, Rect, Size};

pub use command::{CursorIcon, PlatformCommand};
pub use config::{SurfaceExtent, WindowConfig};
pub use event::{PlatformEvent, PointerButton, SurfaceLossReason};
pub use idle::{CoalescedWaker, Deadline, IdleContract};
pub use kpui_types::{ImeTargetSnapshot, PopupId, SurfaceId, WindowId};
pub use mock::{MockPlatformHost, PostMessageError};

/// Platform host and surface validation errors.
#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PlatformError {
    /// Window dimensions are non-finite, negative, or only one axis is zero.
    InvalidWindowConfig,
    /// A requested physical surface dimension exceeds the 16,384-pixel hardware limit.
    SurfaceDimensionOutOfRange { width: u32, height: u32 },
    /// References a non-existent or destroyed window.
    UnknownWindow(WindowId),
    /// References a non-existent or closed popup.
    UnknownPopup(PopupId),
    /// The platform host event loop has already shut down.
    HostClosed,
    /// The operating system windowing operation failed.
    BackendFailure(&'static str),
}

impl fmt::Display for PlatformError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidWindowConfig => write!(f, "window configuration dimensions are invalid"),
            Self::SurfaceDimensionOutOfRange { width, height } => {
                write!(f, "surface dimensions {width}x{height} exceed 16384 limit")
            }
            Self::UnknownWindow(id) => write!(f, "unknown window id {}", id.raw()),
            Self::UnknownPopup(id) => write!(f, "unknown popup id {}", id.raw()),
            Self::HostClosed => write!(f, "platform host event loop is closed"),
            Self::BackendFailure(message) => write!(f, "platform backend failure: {message}"),
        }
    }
}

impl core::error::Error for PlatformError {}

/// Cross-platform top-level native window host contract.
pub trait PlatformHost: fmt::Debug {
    /// Validates `config` and creates a native top-level window.
    fn create_window(&mut self, config: WindowConfig) -> Result<WindowId, PlatformError>;

    /// Waits for the next platform event or the supplied monotonic deadline.
    fn next_event(&mut self, deadline: Option<Deadline>) -> Result<PlatformEvent, PlatformError>;

    /// Triggers a coalesced wake from any thread.
    fn request_wakeup(&self) -> Result<(), PlatformError>;

    /// Applies one platform side-effect command.
    fn apply(&mut self, command: PlatformCommand) -> Result<(), PlatformError>;

    /// Requests closing and releasing a top-level window.
    fn close_window(&mut self, window: WindowId) -> Result<(), PlatformError>;
}

/// Physical backing mode for popup surfaces.
#[non_exhaustive]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum PopupPlacementMode {
    /// Independent transparent operating-system surface.
    #[default]
    BeyondWindowSurface,
    /// In-window overlay fallback for constrained or headless environments.
    InWindowOverlay,
}

/// Popup placement descriptor with a parent-relative anchor and desired content size.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PopupFrame {
    parent: WindowId,
    anchor_in_window: Rect<Px>,
    content_size: Size<Px>,
    dismiss_on_outside_press: bool,
}

impl PopupFrame {
    /// Constructs a popup layout request anchored to the parent client area.
    #[must_use]
    pub const fn new(parent: WindowId, anchor_in_window: Rect<Px>, content_size: Size<Px>) -> Self {
        Self {
            parent,
            anchor_in_window,
            content_size,
            dismiss_on_outside_press: true,
        }
    }

    /// Controls whether outside presses dispatch `PlatformEvent::OutsidePress`.
    #[must_use]
    pub const fn with_dismiss_on_outside_press(mut self, dismiss: bool) -> Self {
        self.dismiss_on_outside_press = dismiss;
        self
    }

    /// Returns the owning parent window.
    #[must_use]
    pub const fn parent(&self) -> WindowId {
        self.parent
    }

    /// Returns the popup anchor in parent client coordinates.
    #[must_use]
    pub const fn anchor_in_window(&self) -> Rect<Px> {
        self.anchor_in_window
    }

    /// Returns the requested popup content size.
    #[must_use]
    pub const fn content_size(&self) -> Size<Px> {
        self.content_size
    }

    /// Returns whether outside presses should dismiss the popup.
    #[must_use]
    pub const fn dismiss_on_outside_press(&self) -> bool {
        self.dismiss_on_outside_press
    }
}

/// Cross-platform host contract for logical-tree popup surfaces.
pub trait PlatformPopupHost: fmt::Debug {
    /// Returns the popup backing mode supported by this host.
    fn placement_mode(&self) -> PopupPlacementMode;

    /// Queries the usable screen area containing a parent-relative anchor.
    fn available_screen_room(&self, anchor_in_window: Point<Px>) -> Option<Rect<Px>>;

    /// Creates and displays a popup without taking keyboard focus from its parent.
    fn show_popup(&mut self, frame: PopupFrame) -> Result<PopupId, PlatformError>;

    /// Updates an open popup position or size.
    fn update_popup(&mut self, id: PopupId, frame: PopupFrame) -> Result<(), PlatformError>;

    /// Hides and reclaims an open popup.
    fn hide_popup(&mut self, id: PopupId) -> Result<(), PlatformError>;
}
