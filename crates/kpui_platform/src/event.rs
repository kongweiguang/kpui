// @author kongweiguang

//! Normalized cross-platform input, lifecycle, DPI, IME, and surface events.

use kpui_types::{ImeTargetSnapshot, Point, Px, ScaleFactor, Size, SurfaceId, WindowId};

/// Reason a renderer must replace or rebuild a surface resource.
#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SurfaceLossReason {
    DeviceRemoved,
    DeviceReset,
    ResizeFailed,
    Unknown,
}

/// Normalized pointer button identity.
#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PointerButton {
    Primary,
    Secondary,
    Middle,
    Other(u16),
}

/// Normalized platform input and window lifecycle events.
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
    Moved {
        window: WindowId,
        position: Point<Px>,
    },
    ScaleFactorChanged {
        window: WindowId,
        scale_factor: ScaleFactor,
    },
    PointerMoved {
        window: WindowId,
        position: Point<Px>,
    },
    PointerButton {
        window: WindowId,
        button: PointerButton,
        pressed: bool,
        position: Point<Px>,
    },
    PointerWheel {
        window: WindowId,
        delta: Point<Px>,
    },
    PointerLeft {
        window: WindowId,
    },
    PointerCaptureLost {
        window: WindowId,
    },
    KeyInput {
        window: WindowId,
        virtual_key: u32,
        pressed: bool,
        modifiers: u16,
    },
    TextInput {
        window: WindowId,
        text: String,
    },
    ImeComposition {
        window: WindowId,
        composition: String,
    },
    ImeTargetChanged {
        window: WindowId,
        snapshot: ImeTargetSnapshot,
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
    WindowDestroyed {
        window: WindowId,
    },
    SurfaceLost {
        surface: SurfaceId,
        reason: SurfaceLossReason,
    },
    FontCollectionChanged,
}
