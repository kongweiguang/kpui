// @author kongweiguang

//! Zero-third-party-dependency flyweight style table (`StyleTable`), semantic `Palette`, and invalidation classifier for KPUI.
//!
//! Rationale (breaks cycle `A01`): `kpui_layout` and `kpui_scene` read geometry and paint properties for a `StyleId`,
//! while `kpui_kit` depends on `kpui_layout` to build standard widgets. Sinking style schemas, canonical hash deduplication,
//! and `DirtyFlags` diffing into Tier-1 `kpui_style` (depending only on `kpui_types`) lets minimal kit-free apps keep full flyweight styling and live palette switching.

pub mod canonical;
pub mod palette;
pub mod schema;
pub mod table;
pub mod variants;

pub use palette::{ColorVal, Palette, ThemeTokenId};
pub use schema::{DisplayMode, LayoutAlgoId, LayoutStyle, PaintStyle, ScrollGutterPolicy, Sizing};
pub use table::{StyleError, StyleTable};
pub use variants::{PaintOverride, ResolvedStyle, StyleEntry, VariantSet};
