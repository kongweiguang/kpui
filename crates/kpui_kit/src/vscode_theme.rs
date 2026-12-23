// @author kongweiguang
#![deny(unsafe_code)]

//! Strict, dependency-free VS Code JSONC theme import and semantic palette mapping.

#[path = "vscode_theme/jsonc.rs"]
mod jsonc;
mod mapping;
mod types;

pub use mapping::parse_vscode_theme;
pub use types::{
    SyntaxFontStyle, SyntaxScopeSlot, ThemeLoadReport, ThemeParseError, ThemeParseWarning,
    ThemeWarningKind, UiTheme,
};

#[cfg(test)]
#[path = "vscode_theme/tests.rs"]
mod tests;
