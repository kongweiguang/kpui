// @author kongweiguang

//! KPUI 零外部依赖核心原语层。
//!
//! 设计约束：本 crate 位于整个依赖图最底端，严禁引入任何第三方依赖，
//! 且所有跨组件句柄必须保持 8 字节或 4 字节 `Copy` 值语义，从根源上消除 UI 树中的 `'a` 借用传染。

pub mod color;
pub mod geometry;
pub mod id;
pub mod state_mask;

pub use color::Color;
pub use geometry::{DevicePx, DocPx, Edges, Point, Px, Rect, Size};
pub use id::{ActionId, AssetId, NodeId, NodeKey, RowKey, ScopeId, StyleId, TopicId};
pub use state_mask::StateMask;
