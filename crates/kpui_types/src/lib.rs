// @author kongweiguang

//! Zero-dependency core primitives layer for KPUI.
//!
//! Design constraint: sits at the bottom of the dependency graph with zero third-party crates;
//! all cross-component handles remain 4- or 8-byte `Copy` values to eliminate `'a` lifetime infection across the UI tree.

pub mod color;
pub mod geometry;
pub mod id;
pub mod state_mask;

pub use color::Color;
pub use geometry::{
    Affine2D, Corners, DevicePx, DocPx, Edges, GeometryError, Point, Px, Rect, ScaleFactor, Size,
};
pub use id::{
    ActionId, AssetId, ClipId, GlyphCacheId, NodeId, NodeKey, Revision, RouteId, RowKey, ScopeId,
    SignalId, StyleId, TopicId, TransformId, mix64, next_generation,
};
pub use state_mask::{DirtyFlags, SourceSite, StateMask};
