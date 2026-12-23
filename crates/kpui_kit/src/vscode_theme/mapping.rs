// @author kongweiguang
#![deny(unsafe_code)]

//! Theme color mapping and fixed syntax palette construction.

use super::jsonc;
use super::{
    SyntaxFontStyle, SyntaxScopeSlot, ThemeLoadReport, ThemeParseError, ThemeParseWarning,
    ThemeWarningKind, UiTheme,
};
use kpui_types::Color;
/// Parses the supported VS Code JSONC subset without `serde` or external file access.
pub fn parse_vscode_theme(source: &str) -> Result<ThemeLoadReport, ThemeParseError> {
    let root = jsonc::parse(source)?;
    if root.as_object().is_none() {
        return Err(ThemeParseError::new(
            "theme root must be an object",
            root.line(),
            1,
        ));
    }
    let (ui_theme, mut warnings) = selected_base(&root);
    let mut tokens = base_tokens(ui_theme);
    apply_colors(&root, &mut tokens, &mut warnings);
    let (mut syntax_colors, mut syntax_styles) = default_syntax(ui_theme, &tokens);
    apply_token_colors(&root, &mut syntax_colors, &mut syntax_styles, &mut warnings);
    Ok(ThemeLoadReport::new(
        tokens,
        ui_theme,
        syntax_colors,
        syntax_styles,
        warnings,
    ))
}

/// Chooses the fallback base before applying overrides, so bad literals stay deterministic.
fn selected_base(root: &jsonc::Value) -> (UiTheme, Vec<ThemeParseWarning>) {
    let mut warnings = Vec::new();
    if let Some(include) = field(root, "include") {
        warnings.push(ThemeParseWarning::new(
            include.line(),
            ThemeWarningKind::UnsupportedInclude,
            "external include chains are not loaded; using the declared base theme",
        ));
    }
    let theme = field(root, "uiTheme").and_then(jsonc::Value::as_str);
    let selected = match theme {
        Some("vs") => UiTheme::Light,
        Some("vs-dark") | None => UiTheme::Dark,
        Some(value) => {
            let line = field(root, "uiTheme").map_or(1, jsonc::Value::line);
            warnings.push(ThemeParseWarning::new(
                line,
                ThemeWarningKind::UnsupportedUiTheme,
                format!("unsupported uiTheme '{value}'; using the dark base"),
            ));
            UiTheme::Dark
        }
    };
    (selected, warnings)
}

/// Starts from the palette declared by `uiTheme` before applying any imported color.
fn base_tokens(theme: UiTheme) -> crate::ThemeTokens {
    match theme {
        UiTheme::Dark => crate::ThemeTokens::dark(),
        UiTheme::Light => crate::ThemeTokens::light(),
    }
}

/// Applies recognized VS Code workbench color names and warns on malformed literals.
fn apply_colors(
    root: &jsonc::Value,
    tokens: &mut crate::ThemeTokens,
    warnings: &mut Vec<ThemeParseWarning>,
) {
    let Some(colors) = field(root, "colors").and_then(jsonc::Value::as_object) else {
        return;
    };
    for (key, value) in colors {
        let Some(literal) = value.as_str() else {
            continue;
        };
        let Some(color) = parse_color(literal) else {
            warnings.push(ThemeParseWarning::new(
                value.line(),
                ThemeWarningKind::InvalidColorLiteral,
                format!("invalid color literal for '{key}'; using the base token"),
            ));
            continue;
        };
        apply_semantic_color(tokens, key, color);
    }
}

/// Maps stable VS Code workbench keys into the kit's existing semantic token set.
fn apply_semantic_color(tokens: &mut crate::ThemeTokens, key: &str, color: Color) {
    match key {
        "editor.background" | "sideBar.background" | "activityBar.background" => {
            if key == "editor.background" {
                *tokens = tokens.clone().with_background(color);
            } else {
                *tokens = tokens.clone().with_surface(color);
            }
        }
        "editor.foreground" | "foreground" | "sideBar.foreground" => {
            *tokens = tokens.clone().with_foreground(color);
        }
        "button.background" | "focusBorder" | "progressBar.background" => {
            *tokens = tokens.clone().with_primary(color);
        }
        "editorWidget.border" | "contrastBorder" | "panel.border" => {
            *tokens = tokens.clone().with_border(color);
        }
        "textLink.foreground" | "editorLink.activeForeground" => {
            *tokens = tokens.clone().with_accent(color);
        }
        "editorLineNumber.foreground" | "descriptionForeground" => {
            *tokens = tokens.clone().with_muted(color);
        }
        "editorWarning.foreground" | "problemsWarningIcon.foreground" => {
            *tokens = tokens.clone().with_warning(color);
        }
        "editorError.foreground" | "errorForeground" => {
            *tokens = tokens.clone().with_danger(color);
        }
        "editor.selectionBackground" | "list.activeSelectionBackground" => {
            *tokens = tokens.clone().with_selection_bg(color);
        }
        _ => {}
    }
}

/// Converts a supported short or long VS Code hex literal to premultiplied sRGB.
fn parse_color(input: &str) -> Option<Color> {
    let digits = input.strip_prefix('#')?;
    let bytes = digits.as_bytes();
    let rgba = match bytes.len() {
        3 | 4 => {
            let r = expand_nibble(*bytes.first()?)?;
            let g = expand_nibble(*bytes.get(1)?)?;
            let b = expand_nibble(*bytes.get(2)?)?;
            let a = if let Some(alpha) = bytes.get(3) {
                expand_nibble(*alpha)?
            } else {
                255
            };
            [r, g, b, a]
        }
        6 | 8 => {
            let r = parse_hex_pair(bytes, 0)?;
            let g = parse_hex_pair(bytes, 2)?;
            let b = parse_hex_pair(bytes, 4)?;
            let a = if bytes.len() == 8 {
                parse_hex_pair(bytes, 6)?
            } else {
                255
            };
            [r, g, b, a]
        }
        _ => return None,
    };
    Some(Color::from_rgba8_unpremultiplied(
        rgba[0], rgba[1], rgba[2], rgba[3],
    ))
}

/// Expands one hexadecimal nibble to a full byte.
fn expand_nibble(value: u8) -> Option<u8> {
    Some(hex_digit(value)? * 17)
}

/// Parses a two-digit hexadecimal byte without accepting prefixes or whitespace.
fn parse_hex_pair(bytes: &[u8], start: usize) -> Option<u8> {
    let high = hex_digit(*bytes.get(start)?)?;
    let low = hex_digit(*bytes.get(start + 1)?)?;
    Some(high * 16 + low)
}

/// Converts one ASCII hexadecimal digit to its numeric value.
fn hex_digit(value: u8) -> Option<u8> {
    match value {
        b'0'..=b'9' => Some(value - b'0'),
        b'a'..=b'f' => Some(value - b'a' + 10),
        b'A'..=b'F' => Some(value - b'A' + 10),
        _ => None,
    }
}

/// Builds a base syntax palette whose scope defaults follow the selected UI theme.
fn default_syntax(
    theme: UiTheme,
    tokens: &crate::ThemeTokens,
) -> ([Color; 24], [SyntaxFontStyle; 24]) {
    let foreground = tokens.foreground();
    let muted = tokens.muted();
    let primary = tokens.primary();
    let accent = tokens.accent();
    let warning = tokens.warning();
    let danger = tokens.danger();
    let green = match theme {
        UiTheme::Dark => Color::from_rgba8_unpremultiplied(152, 195, 121, 255),
        UiTheme::Light => Color::from_rgba8_unpremultiplied(34, 120, 72, 255),
    };
    let orange = match theme {
        UiTheme::Dark => Color::from_rgba8_unpremultiplied(209, 154, 102, 255),
        UiTheme::Light => Color::from_rgba8_unpremultiplied(174, 88, 21, 255),
    };
    let colors = [
        muted, green, orange, accent, primary, primary, accent, primary, foreground, accent,
        accent, primary, danger, warning, muted, danger, primary, primary, primary, green, muted,
        accent, accent, foreground,
    ];
    (colors, [SyntaxFontStyle::new(); 24])
}

/// Applies `tokenColors` foreground and font style to all recognized scope slots.
fn apply_token_colors(
    root: &jsonc::Value,
    colors: &mut [Color; 24],
    styles: &mut [SyntaxFontStyle; 24],
    warnings: &mut Vec<ThemeParseWarning>,
) {
    let Some(entries) = field(root, "tokenColors").and_then(jsonc::Value::as_array) else {
        return;
    };
    for entry in entries {
        apply_token_entry(entry, colors, styles, warnings);
    }
}

/// Applies one token rule to each of its string or string-array scopes.
fn apply_token_entry(
    entry: &jsonc::Value,
    colors: &mut [Color; 24],
    styles: &mut [SyntaxFontStyle; 24],
    warnings: &mut Vec<ThemeParseWarning>,
) {
    let Some(settings) = field(entry, "settings").and_then(jsonc::Value::as_object) else {
        return;
    };
    let foreground = settings
        .iter()
        .find(|(key, _)| key == "foreground")
        .map(|(_, value)| value);
    let color = foreground
        .and_then(jsonc::Value::as_str)
        .and_then(parse_color);
    if let Some(value) = foreground
        && color.is_none()
    {
        warnings.push(ThemeParseWarning::new(
            value.line(),
            ThemeWarningKind::InvalidColorLiteral,
            "invalid token foreground; retaining the base syntax color",
        ));
    }
    let font_style = settings
        .iter()
        .find(|(key, _)| key == "fontStyle")
        .and_then(|(_, value)| value.as_str())
        .map(parse_font_style)
        .unwrap_or_default();
    let Some(scope_value) = field(entry, "scope") else {
        return;
    };
    for scope in scope_strings(scope_value) {
        let Some(slot) = SyntaxScopeSlot::from_scope(scope) else {
            continue;
        };
        let index = slot.index();
        if let Some(color) = color {
            colors[index] = color;
        }
        styles[index] = font_style;
    }
}

/// Turns the VS Code space-separated `fontStyle` value into explicit emphasis flags.
fn parse_font_style(value: &str) -> SyntaxFontStyle {
    value
        .split_ascii_whitespace()
        .fold(SyntaxFontStyle::new(), |style, part| {
            style
                .with_bold(part == "bold" || style.is_bold())
                .with_italic(part == "italic" || style.is_italic())
                .with_underline(part == "underline" || style.is_underline())
                .with_strikethrough(part == "strikethrough" || style.is_strikethrough())
        })
}

/// Yields supported scope strings from a single scope or a string array.
fn scope_strings(value: &jsonc::Value) -> Vec<&str> {
    match value.as_str() {
        Some(scope) => vec![scope],
        None => value
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(jsonc::Value::as_str)
            .collect(),
    }
}

/// Looks up an object property without copying its JSONC value.
fn field<'value>(value: &'value jsonc::Value, name: &str) -> Option<&'value jsonc::Value> {
    value
        .as_object()?
        .iter()
        .find(|(key, _)| key == name)
        .map(|(_, child)| child)
}
