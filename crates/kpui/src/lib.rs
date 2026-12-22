// @author kongweiguang

//! # KPUI
//!
//! Public facade for KPUI: an ultra-high-performance, tiny-binary (`<= 2.5 MB`), extensible native Rust UI framework built for the AI Agent era.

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

/// Minimal prelude re-exporting core value types, flyweight style builders, phase contexts, and extension handles.
pub mod prelude {
    pub use kpui_kernel::{
        BoundAction, ComponentDriver, ComponentId, DomainHandle, Phase, PropBinding,
        PropsChangeOutcome, ReadCtx, ReduceError, Registry, Route, Slot, SlotFlags, SlotKind,
        SlotWriter, StoreState, Tx, TxBatch, ValueState,
    };
    pub use kpui_layout::{
        FlexItemSpec, LayoutAlgorithm, LayoutBox, LayoutDeps, LayoutMemo, RowChange, RowSource,
        ScrollStrategy,
    };
    pub use kpui_platform::{
        PlatformCommand, PlatformEvent, PlatformHost, PlatformPopupHost, WindowConfig,
    };
    pub use kpui_scene::FramePlan;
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
