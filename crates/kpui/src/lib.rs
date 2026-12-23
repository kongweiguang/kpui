// @author kongweiguang

#![deny(unsafe_code)]

//! # KPUI
//!
//! Public facade for KPUI: an ultra-high-performance native Rust UI framework with one shared desktop and headless runtime.

pub mod application;
pub mod desktop;
pub mod host;
pub mod inspect_bridge;
pub mod realize;
pub mod runtime;

pub use application::{AppSetup, Application};
pub use desktop::{
    DesktopRuntime, DesktopRuntimeError, EngineCore, ExitPolicy, WindowCloseState, WindowRole,
    WindowState,
};
pub use realize::{
    MAX_VIRTUAL_NESTING, MIN_ROW_HEIGHT_PX, RealizationResult, RealizationStats, RealizeError,
    RealizeRequest, RealizedRow, RowMeasurer, realize_viewport,
};
pub use runtime::{
    AppRuntime, FrameMetrics, PROP_COLOR, PROP_OFFSET_X, PresentationUpdate, RuntimeError,
};

pub use kpui_base as base;
pub use kpui_diagnostics as diagnostics;
pub use kpui_kernel as kernel;
pub use kpui_layout as layout;
pub use kpui_platform as platform;
pub use kpui_render as render;
pub use kpui_scene as scene;
pub use kpui_style as style;
pub use kpui_text as text;
pub use kpui_types as types;

#[cfg(all(feature = "desktop", target_os = "windows"))]
pub use kpui_platform_windows as platform_windows;

#[cfg(all(feature = "gpu", target_os = "windows"))]
pub use kpui_hal_d3d11 as hal_d3d11;

#[cfg(feature = "cpu")]
pub use kpui_renderer_cpu as renderer_cpu;

#[cfg(all(feature = "text-native", target_os = "windows"))]
pub use kpui_text_windows as text_windows;

#[cfg(feature = "text-portable")]
pub use kpui_text_portable as text_portable;

#[cfg(feature = "kit")]
pub use kpui_kit as kit;

#[cfg(feature = "dock")]
pub use kpui_dock as dock;

#[cfg(feature = "data")]
pub use kpui_data as data;

#[cfg(feature = "canvas")]
pub use kpui_canvas as canvas;

#[cfg(feature = "ext")]
pub use kpui_ext as ext;

#[cfg(feature = "inspect")]
pub use kpui_inspect as inspect;

/// Public entry-point imports for application, runtime, host, and extension composition.
pub mod prelude {
    pub use crate::application::{AppSetup, Application};
    pub use crate::desktop::{
        DesktopRuntime, DesktopRuntimeError, EngineCore, ExitPolicy, WindowCloseState, WindowRole,
        WindowState,
    };
    pub use crate::host::{HeadlessHost, HostCapabilities, HostError, RuntimeHost};
    pub use crate::runtime::{
        AppRuntime, FrameMetrics, PROP_COLOR, PROP_OFFSET_X, PresentationUpdate, RuntimeError,
    };
    pub use kpui_kernel::{
        ActionPayload, BoundAction, ComponentDriver, ComponentId, DomainHandle, Phase, PropBinding,
        PropsChangeOutcome, ReadCtx, ReduceError, Reducer, Registry, Route, Slot, SlotFlags,
        SlotKind, SlotWriter, StoreState, Tx, TxBatch, ValueState,
    };
    #[cfg(feature = "kit")]
    pub use kpui_kit::ThemeTokens;
    pub use kpui_layout::{
        FlexItemSpec, LayoutAlgorithm, LayoutBox, LayoutDeps, LayoutMemo, RowChange, RowSource,
        ScrollStrategy,
    };
    pub use kpui_platform::{
        DesktopClient, DesktopCommands, FramePermit, FramePermitBook, LoopControl, PlatformCommand,
        PlatformEvent, PlatformHost, PlatformPopupHost, WakeHandle, WindowConfig,
    };
    pub use kpui_scene::{FramePlan, RenderOp};
    pub use kpui_style::{
        ColorVal, DisplayMode, LayoutStyle, PaintOverride, PaintStyle, Palette, ResolvedStyle,
        ScrollGutterPolicy, Sizing, StyleEntry, StyleTable, ThemeTokenId, VariantSet,
    };
    pub use kpui_types::{
        ActionId, Affine2D, AssetId, ClipId, Color, Corners, DevicePx, DirtyFlags, DocPx, Edges,
        GlyphCacheId, ImeTargetSnapshot, LocalNodeKey, MAX_LAYOUT_EXTENT_PX, NodeId, NodeKey,
        Point, PopupId, Px, Rect, Revision, RouteId, RowKey, ScaleFactor, ScopeId, SignalId, Size,
        SourceSite, StateMask, StyleId, SurfaceId, TopicId, TransformId, WindowId,
    };
}
