// @author kongweiguang

//! # KPUI
//!
//! 面向 AI Agent 时代的新一代超高性能、极小包体积（`<= 2.5 MB`）、强扩展 Rust 原生 UI 框架公开门面。

pub use kpui_base as base;
pub use kpui_diagnostics as diagnostics;
pub use kpui_kernel as kernel;
pub use kpui_layout as layout;
pub use kpui_platform as platform;
pub use kpui_render as render;
pub use kpui_scene as scene;
pub use kpui_text as text;
pub use kpui_types as types;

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

/// 常用核心值类型与句柄的精简预导入集。
pub mod prelude {
    pub use kpui_kernel::{ActionBinding, Phase, PropBinding, Slot, SlotKind};
    pub use kpui_layout::{LayoutBox, LayoutDeps, Sizing};
    pub use kpui_platform::WindowConfig;
    pub use kpui_types::{
        ActionId, AssetId, Color, DevicePx, DocPx, Edges, NodeId, NodeKey, Point, Px, Rect, RowKey,
        ScopeId, Size, StateMask, StyleId, TopicId,
    };
}
