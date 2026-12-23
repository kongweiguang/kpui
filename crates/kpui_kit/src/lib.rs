// @author kongweiguang

#![deny(unsafe_code)]

//! Standard desktop style exports and semantic theme tokens.

pub mod controls;
pub mod inputs;
pub mod overlays;
mod tokens;
pub mod vscode_theme;

pub use controls::{
    Button, Checkbox, IconButton, RadioOption, Scrollbar, ShortcutBadge, Splitter, ToggleSwitch,
};
pub use inputs::{DropdownSelect, InputFlags, SearchInput, TextInput};
pub use kpui_style::{
    ColorVal, DisplayMode, LayoutAlgoId, LayoutStyle, PaintOverride, PaintStyle, Palette,
    ResolvedStyle, ScrollGutterPolicy, Sizing, StyleEntry, StyleError, StyleTable, ThemeTokenId,
    VariantSet,
};
pub use overlays::{CommandPaletteShell, Menu, ModalShell, Toast, ToastKind};
pub use tokens::ThemeTokens;
pub use vscode_theme::{
    SyntaxFontStyle, SyntaxScopeSlot, ThemeLoadReport, ThemeParseError, ThemeParseWarning,
    ThemeWarningKind, UiTheme, parse_vscode_theme,
};
