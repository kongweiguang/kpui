// @author kongweiguang
#![deny(unsafe_code)]

//! Evolving public value types for imported VS Code themes and diagnostics.

use kpui_types::Color;
use std::fmt;
/// Built-in base selected by VS Code's `uiTheme` declaration.
#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UiTheme {
    /// VS Code's dark base theme.
    Dark,
    /// VS Code's light base theme.
    Light,
}

/// One of the fixed syntax-color slots accepted by the small VS Code scope mapper.
#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum SyntaxScopeSlot {
    /// Comment scopes.
    Comment,
    /// String literal scopes.
    String,
    /// Numeric constant scopes.
    ConstantNumeric,
    /// Language constant scopes.
    ConstantLanguage,
    /// Keyword scopes.
    Keyword,
    /// Storage modifier scopes.
    Storage,
    /// Function name scopes.
    Function,
    /// Type and class name scopes.
    Type,
    /// Variable name scopes.
    Variable,
    /// Function parameter scopes.
    Parameter,
    /// Built-in function scopes.
    SupportFunction,
    /// Built-in type scopes.
    SupportType,
    /// Markup tag scopes.
    Tag,
    /// Markup attribute scopes.
    Attribute,
    /// Punctuation scopes.
    Punctuation,
    /// Invalid syntax scopes.
    Invalid,
    /// Markup heading scopes.
    MarkupHeading,
    /// Bold markup scopes.
    MarkupBold,
    /// Italic markup scopes.
    MarkupItalic,
    /// Inline raw markup scopes.
    MarkupRaw,
    /// Quoted markup scopes.
    MarkupQuote,
    /// List markup scopes.
    MarkupList,
    /// Operator scopes.
    Operator,
    /// General source and text scopes.
    Text,
}

impl SyntaxScopeSlot {
    /// Returns the stable index in the 24-color syntax palette.
    #[must_use]
    pub const fn index(self) -> usize {
        self as usize
    }

    /// Maps supported VS Code `TextMate` scope prefixes to stable palette slots.
    pub(super) fn from_scope(scope: &str) -> Option<Self> {
        let scope = scope.trim();
        if scope.starts_with("comment") {
            Some(Self::Comment)
        } else if scope.starts_with("string") {
            Some(Self::String)
        } else if scope.starts_with("constant.numeric") {
            Some(Self::ConstantNumeric)
        } else if scope.starts_with("constant.language") {
            Some(Self::ConstantLanguage)
        } else if scope.starts_with("keyword.operator") {
            Some(Self::Operator)
        } else if scope.starts_with("keyword") {
            Some(Self::Keyword)
        } else if scope.starts_with("storage") {
            Some(Self::Storage)
        } else if scope.starts_with("entity.name.function") {
            Some(Self::Function)
        } else if scope.starts_with("entity.name.type")
            || scope.starts_with("entity.name.class")
            || scope.starts_with("entity.name.struct")
        {
            Some(Self::Type)
        } else if scope.starts_with("variable.parameter") {
            Some(Self::Parameter)
        } else if scope.starts_with("variable") {
            Some(Self::Variable)
        } else if scope.starts_with("support.function") {
            Some(Self::SupportFunction)
        } else if scope.starts_with("support.type") {
            Some(Self::SupportType)
        } else if scope.starts_with("entity.name.tag") {
            Some(Self::Tag)
        } else if scope.starts_with("entity.other.attribute-name") {
            Some(Self::Attribute)
        } else if scope.starts_with("punctuation") {
            Some(Self::Punctuation)
        } else if scope.starts_with("invalid") {
            Some(Self::Invalid)
        } else if scope.starts_with("markup.heading") {
            Some(Self::MarkupHeading)
        } else if scope.starts_with("markup.bold") {
            Some(Self::MarkupBold)
        } else if scope.starts_with("markup.italic") {
            Some(Self::MarkupItalic)
        } else if scope.starts_with("markup.inline.raw") || scope.starts_with("markup.raw") {
            Some(Self::MarkupRaw)
        } else if scope.starts_with("markup.quote") {
            Some(Self::MarkupQuote)
        } else if scope.starts_with("markup.list") {
            Some(Self::MarkupList)
        } else if scope == "source" || scope == "text" {
            Some(Self::Text)
        } else {
            None
        }
    }
}

/// Font emphasis flags for one syntax scope slot.
#[non_exhaustive]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SyntaxFontStyle {
    bold: bool,
    italic: bool,
    underline: bool,
    strikethrough: bool,
}

impl SyntaxFontStyle {
    /// Creates an unadorned syntax font style.
    #[must_use]
    pub const fn new() -> Self {
        Self {
            bold: false,
            italic: false,
            underline: false,
            strikethrough: false,
        }
    }

    /// Sets bold emphasis.
    #[must_use]
    pub const fn with_bold(mut self, bold: bool) -> Self {
        self.bold = bold;
        self
    }

    /// Sets italic emphasis.
    #[must_use]
    pub const fn with_italic(mut self, italic: bool) -> Self {
        self.italic = italic;
        self
    }

    /// Sets underline emphasis.
    #[must_use]
    pub const fn with_underline(mut self, underline: bool) -> Self {
        self.underline = underline;
        self
    }

    /// Sets strikethrough emphasis.
    #[must_use]
    pub const fn with_strikethrough(mut self, strikethrough: bool) -> Self {
        self.strikethrough = strikethrough;
        self
    }

    /// Returns whether bold emphasis is active.
    #[must_use]
    pub const fn is_bold(self) -> bool {
        self.bold
    }

    /// Returns whether italic emphasis is active.
    #[must_use]
    pub const fn is_italic(self) -> bool {
        self.italic
    }

    /// Returns whether underline emphasis is active.
    #[must_use]
    pub const fn is_underline(self) -> bool {
        self.underline
    }

    /// Returns whether strikethrough emphasis is active.
    #[must_use]
    pub const fn is_strikethrough(self) -> bool {
        self.strikethrough
    }
}

/// Reason a syntactically valid theme entry fell back to the declared built-in theme.
#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ThemeWarningKind {
    /// An external `include` chain cannot be resolved by this in-memory parser.
    UnsupportedInclude,
    /// A color literal did not use a supported hexadecimal form.
    InvalidColorLiteral,
    /// A `uiTheme` value other than `vs` or `vs-dark` was supplied.
    UnsupportedUiTheme,
}

/// A recoverable theme issue with its source line and stable warning category.
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ThemeParseWarning {
    line: usize,
    kind: ThemeWarningKind,
    message: String,
}

impl ThemeParseWarning {
    /// Creates a warning tied to one source line.
    #[must_use]
    pub fn new(line: usize, kind: ThemeWarningKind, message: impl Into<String>) -> Self {
        Self {
            line: line.max(1),
            kind,
            message: message.into(),
        }
    }

    /// Sets the 1-based source line.
    #[must_use]
    pub const fn with_line(mut self, line: usize) -> Self {
        self.line = if line == 0 { 1 } else { line };
        self
    }

    /// Sets the warning category.
    #[must_use]
    pub const fn with_kind(mut self, kind: ThemeWarningKind) -> Self {
        self.kind = kind;
        self
    }

    /// Replaces the human-readable fallback detail.
    #[must_use]
    pub fn with_message(mut self, message: impl Into<String>) -> Self {
        self.message = message.into();
        self
    }

    /// Returns the 1-based source line.
    #[must_use]
    pub const fn line(&self) -> usize {
        self.line
    }

    /// Returns the warning category.
    #[must_use]
    pub const fn kind(&self) -> ThemeWarningKind {
        self.kind
    }

    /// Returns the human-readable fallback detail.
    #[must_use]
    pub fn message(&self) -> &str {
        &self.message
    }
}

/// JSONC syntax failure with a 1-based source position.
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ThemeParseError {
    message: String,
    line: usize,
    column: usize,
}

impl ThemeParseError {
    /// Creates a syntax error at a 1-based source position.
    #[must_use]
    pub fn new(message: impl Into<String>, line: usize, column: usize) -> Self {
        Self {
            message: message.into(),
            line: line.max(1),
            column: column.max(1),
        }
    }

    /// Replaces the error detail.
    #[must_use]
    pub fn with_message(mut self, message: impl Into<String>) -> Self {
        self.message = message.into();
        self
    }

    /// Sets the 1-based source line.
    #[must_use]
    pub const fn with_line(mut self, line: usize) -> Self {
        self.line = if line == 0 { 1 } else { line };
        self
    }

    /// Sets the 1-based source column.
    #[must_use]
    pub const fn with_column(mut self, column: usize) -> Self {
        self.column = if column == 0 { 1 } else { column };
        self
    }

    /// Returns the error detail.
    #[must_use]
    pub fn message(&self) -> &str {
        &self.message
    }

    /// Returns the 1-based source line.
    #[must_use]
    pub const fn line(&self) -> usize {
        self.line
    }

    /// Returns the 1-based source column.
    #[must_use]
    pub const fn column(&self) -> usize {
        self.column
    }
}

impl fmt::Display for ThemeParseError {
    /// Formats a compact source-positioned parser diagnostic.
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            formatter,
            "{} at {}:{}",
            self.message, self.line, self.column
        )
    }
}

impl std::error::Error for ThemeParseError {}

/// Parsed semantic tokens, 24 syntax colors, emphasis flags, and recoverable diagnostics.
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq)]
pub struct ThemeLoadReport {
    tokens: crate::ThemeTokens,
    ui_theme: UiTheme,
    syntax_colors: [Color; 24],
    syntax_font_styles: [SyntaxFontStyle; 24],
    warnings: Vec<ThemeParseWarning>,
}

impl ThemeLoadReport {
    /// Creates a report from complete theme values and source diagnostics.
    #[must_use]
    pub fn new(
        tokens: crate::ThemeTokens,
        ui_theme: UiTheme,
        syntax_colors: [Color; 24],
        syntax_font_styles: [SyntaxFontStyle; 24],
        warnings: Vec<ThemeParseWarning>,
    ) -> Self {
        Self {
            tokens,
            ui_theme,
            syntax_colors,
            syntax_font_styles,
            warnings,
        }
    }

    /// Replaces semantic theme tokens.
    #[must_use]
    pub fn with_tokens(mut self, tokens: crate::ThemeTokens) -> Self {
        self.tokens = tokens;
        self
    }

    /// Sets the selected built-in base theme.
    #[must_use]
    pub const fn with_ui_theme(mut self, ui_theme: UiTheme) -> Self {
        self.ui_theme = ui_theme;
        self
    }

    /// Replaces the fixed syntax foreground palette.
    #[must_use]
    pub const fn with_syntax_colors(mut self, colors: [Color; 24]) -> Self {
        self.syntax_colors = colors;
        self
    }

    /// Replaces syntax font emphasis for all fixed slots.
    #[must_use]
    pub const fn with_syntax_font_styles(mut self, styles: [SyntaxFontStyle; 24]) -> Self {
        self.syntax_font_styles = styles;
        self
    }

    /// Replaces recoverable source diagnostics.
    #[must_use]
    pub fn with_warnings(mut self, warnings: Vec<ThemeParseWarning>) -> Self {
        self.warnings = warnings;
        self
    }

    /// Returns the selected light or dark base.
    #[must_use]
    pub const fn ui_theme(&self) -> UiTheme {
        self.ui_theme
    }

    /// Returns semantic colors mapped from `colors` and the built-in base.
    #[must_use]
    pub const fn tokens(&self) -> &crate::ThemeTokens {
        &self.tokens
    }

    /// Returns the fixed 24-slot syntax foreground palette.
    #[must_use]
    pub const fn syntax_colors(&self) -> &[Color; 24] {
        &self.syntax_colors
    }

    /// Returns font emphasis for the same 24 syntax slots.
    #[must_use]
    pub const fn syntax_font_styles(&self) -> &[SyntaxFontStyle; 24] {
        &self.syntax_font_styles
    }

    /// Returns recoverable source warnings in document order.
    #[must_use]
    pub fn warnings(&self) -> &[ThemeParseWarning] {
        &self.warnings
    }

    /// Projects semantic colors into a new versioned shared palette.
    #[must_use]
    pub fn to_palette(&self) -> crate::Palette {
        self.tokens.to_palette()
    }

    /// Applies semantic colors to an existing palette without replacing its style table.
    pub fn apply_to_palette(&self, palette: &mut crate::Palette) -> Result<(), crate::StyleError> {
        self.tokens.apply_to_palette(palette)
    }
}
