// @author kongweiguang
#![deny(unsafe_code)]

//! Importer tests cover JSONC syntax, fallback diagnostics, and every fixed syntax slot.

use super::{SyntaxScopeSlot, ThemeParseError, ThemeWarningKind, UiTheme, parse_vscode_theme};
use kpui_types::Color;

/// Parses a BOM-prefixed dark theme with comments, commas, all color widths, and surrogate escapes.
#[test]
fn dark_jsonc_theme_decodes_supported_colors_and_unicode_escapes() {
    let source = concat!(
        "\u{feff}{\n",
        "  // UI base comment\n",
        "  \"name\": \"Rocket \\uD83D\\uDE80\",\n",
        "  \"uiTheme\": \"vs-dark\",\n",
        "  /* workbench colors */\n",
        "  \"colors\": {\n",
        "    \"editor.background\": \"#123\",\n",
        "    \"editor.foreground\": \"#1238\",\n",
        "    \"sideBar.background\": \"#112233\",\n",
        "    \"editor.selectionBackground\": \"#11223380\",\n",
        "  },\n",
        "  \"tokenColors\": [\n",
        "    { \"scope\": \"comment.line\", \"settings\": { \"foreground\": \"#abc\", \"fontStyle\": \"italic bold\", }, },\n",
        "  ],\n",
        "}\n",
    );
    let report = parse_vscode_theme(source).unwrap_or_else(|error| panic!("{error}"));
    assert_eq!(report.ui_theme(), UiTheme::Dark);
    assert_eq!(
        report.tokens().background(),
        Color::from_rgba8_unpremultiplied(17, 34, 51, 255)
    );
    assert_eq!(
        report.tokens().surface(),
        Color::from_rgba8_unpremultiplied(17, 34, 51, 255)
    );
    assert_eq!(
        report.tokens().foreground().to_rgba8_premul(),
        [9, 18, 27, 136]
    );
    assert_eq!(
        report.tokens().selection_bg(),
        Color::from_rgba8_unpremultiplied(17, 34, 51, 128)
    );
    let comment = SyntaxScopeSlot::Comment.index();
    assert_eq!(
        report.syntax_colors()[comment],
        Color::from_rgba8_unpremultiplied(170, 187, 204, 255)
    );
    assert!(report.syntax_font_styles()[comment].is_bold());
    assert!(report.syntax_font_styles()[comment].is_italic());
    assert!(report.warnings().is_empty());
}

/// Selects the light base and verifies scope arrays fill all 24 stable syntax slots.
#[test]
fn light_jsonc_theme_maps_every_supported_scope_slot() {
    let scopes = [
        "comment.line",
        "string.quoted",
        "constant.numeric",
        "constant.language",
        "keyword.control",
        "storage.type",
        "entity.name.function",
        "entity.name.type",
        "variable.other",
        "variable.parameter",
        "support.function",
        "support.type",
        "entity.name.tag",
        "entity.other.attribute-name",
        "punctuation.definition",
        "invalid.illegal",
        "markup.heading.1",
        "markup.bold",
        "markup.italic",
        "markup.inline.raw",
        "markup.quote",
        "markup.list.numbered",
        "keyword.operator",
        "source",
    ];
    let scope_json = scopes
        .iter()
        .map(|scope| format!("\"{scope}\""))
        .collect::<Vec<_>>()
        .join(",");
    let source = format!(
        "{{\"uiTheme\":\"vs\",\"tokenColors\":[{{\"scope\":[{scope_json}],\"settings\":{{\"foreground\":\"#010203\",\"fontStyle\":\"underline strikethrough\"}}}}]}}"
    );
    let report = parse_vscode_theme(&source).unwrap_or_else(|error| panic!("{error}"));
    let expected = Color::from_rgba8_unpremultiplied(1, 2, 3, 255);
    assert_eq!(report.ui_theme(), UiTheme::Light);
    assert_eq!(report.syntax_colors().len(), 24);
    assert!(
        report
            .syntax_colors()
            .iter()
            .all(|color| *color == expected)
    );
    assert!(
        report
            .syntax_font_styles()
            .iter()
            .all(|style| style.is_underline() && style.is_strikethrough())
    );
}

/// Reports include and malformed-color fallbacks on their exact source lines.
#[test]
fn include_and_bad_color_warn_with_lines_and_keep_the_light_base() {
    let source = concat!(
        "{\n",
        "  \"uiTheme\": \"vs\",\n",
        "  \"include\": \"./base-theme.json\",\n",
        "  \"colors\": {\n",
        "    \"editor.background\": \"#12GG56\",\n",
        "  },\n",
        "}\n",
    );
    let report = parse_vscode_theme(source).unwrap_or_else(|error| panic!("{error}"));
    assert_eq!(report.warnings().len(), 2);
    assert_eq!(report.warnings()[0].line(), 3);
    assert_eq!(
        report.warnings()[0].kind(),
        ThemeWarningKind::UnsupportedInclude
    );
    assert_eq!(report.warnings()[1].line(), 5);
    assert_eq!(
        report.warnings()[1].kind(),
        ThemeWarningKind::InvalidColorLiteral
    );
    assert_eq!(
        report.tokens().background(),
        crate::ThemeTokens::light().background()
    );
}

/// Rejects malformed JSONC without panicking and always returns a 1-based diagnostic position.
#[test]
fn malformed_jsonc_corpus_returns_positioned_errors() {
    let malformed = [
        "{",
        "[1,",
        "{\"a\":",
        "{\"a\":\"\\uD800\"}",
        "/* never closes",
        "{\"a\":01}",
        "{\"a\": tru}",
        "{\"a\" \"b\"}",
    ];
    for input in malformed {
        let result = parse_vscode_theme(input);
        let Err(error) = result else {
            panic!("malformed input unexpectedly parsed: {input}");
        };
        assert!(error.line() > 0);
        assert!(error.column() > 0);
    }
}

/// Keeps syntax errors consumable as standard error values with explicit coordinates.
#[test]
fn parse_error_exposes_message_and_location() {
    let result = parse_vscode_theme("{\n  \"colors\": [\n}");
    let Err(error) = result else {
        panic!("truncated theme unexpectedly parsed");
    };
    let error: &ThemeParseError = &error;
    assert!(!error.message().is_empty());
    assert_eq!(error.line(), 3);
    assert!(error.column() > 0);
}
