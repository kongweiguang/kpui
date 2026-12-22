// @author kongweiguang

//! Side-effect commands sent from the runtime to a platform host.

use crate::WindowId;
use kpui_types::{ImeTargetSnapshot, Px, Rect};

/// Cross-platform cursor shapes supported by host implementations.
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

/// Commands issued to the operating system during the runtime effects phase.
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq)]
pub enum PlatformCommand {
    SetTitle {
        window: WindowId,
        title: String,
    },
    SetCursor {
        window: WindowId,
        cursor: CursorIcon,
    },
    SetImeCursorArea {
        window: WindowId,
        area: Rect<Px>,
    },
    SetImeTarget {
        window: WindowId,
        snapshot: ImeTargetSnapshot,
    },
    SetClipboardText {
        text: String,
    },
    RequestClipboardText {
        window: WindowId,
    },
    RequestRedraw {
        window: WindowId,
    },
}

impl PlatformCommand {
    /// Returns the associated window when this command is window-scoped.
    #[must_use]
    pub const fn window(&self) -> Option<WindowId> {
        match self {
            Self::SetTitle { window, .. }
            | Self::SetCursor { window, .. }
            | Self::SetImeCursorArea { window, .. }
            | Self::SetImeTarget { window, .. }
            | Self::RequestClipboardText { window }
            | Self::RequestRedraw { window } => Some(*window),
            Self::SetClipboardText { .. } => None,
        }
    }
}
