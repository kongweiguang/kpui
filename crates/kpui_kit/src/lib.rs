// @author kongweiguang

#![deny(unsafe_code)]

//! Standard desktop style exports and semantic theme tokens.

pub mod controls;
pub mod declarative;
pub mod inputs;
pub mod overlays;
mod tokens;
pub mod vscode_theme;

pub use controls::{
    Button, Checkbox, IconButton, RadioOption, Scrollbar, ShortcutBadge, Splitter, ToggleSwitch,
};
pub use declarative::SlotWriterExt;
pub use inputs::{DropdownSelect, InputFlags, SearchInput, TextInput};
pub use kpui_kernel::BoundAction;
pub use kpui_style::{
    AlignItems, ColorVal, DisplayMode, Elevation, JustifyContent, LayoutAlgoId, LayoutStyle,
    PaintOverride, PaintStyle, Palette, ResolvedStyle, ScrollGutterPolicy, ShadowSpec, Sizing,
    StyleEntry, StyleError, StyleTable, ThemeTokenId, VariantSet,
};
pub use overlays::{CommandPaletteShell, Menu, ModalShell, Toast, ToastKind};
pub use tokens::ThemeTokens;
pub use vscode_theme::{
    SyntaxFontStyle, SyntaxScopeSlot, ThemeLoadReport, ThemeParseError, ThemeParseWarning,
    ThemeWarningKind, UiTheme, parse_vscode_theme,
};
