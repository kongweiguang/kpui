// @author kongweiguang

//! Cross-platform window contracts, normalized events, surface sizing, and idle wake policy.

#![deny(unsafe_code)]

pub mod command;
pub mod config;
pub mod desktop;
pub mod event;
pub mod frame;
pub mod idle;
pub mod mock;
pub mod popup;
pub mod surface;

use core::fmt;

pub use command::{CursorIcon, PlatformCommand};
pub use config::{SurfaceExtent, WindowConfig};
pub use desktop::{DesktopClient, DesktopCommands, HostSession, LoopControl, WakeHandle};
pub use event::{PlatformEvent, PointerButton, SurfaceLossReason};
pub use frame::{FramePermit, FramePermitBook, FramePermitError};
pub use idle::{CoalescedWaker, Deadline, IdleContract};
pub use kpui_types::{ImeTargetSnapshot, PopupId, SurfaceId, WindowId};
pub use mock::{MockPlatformHost, PostMessageError};
pub use popup::{
    MonitorWorkArea, PlatformPopupHost, PopupFrame, PopupPlacementMode, PopupPlacementSide,
    PopupPlacementSolution, solve_popup_placement,
};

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
