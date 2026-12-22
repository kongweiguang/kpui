// @author kongweiguang

//! Schema v1 JSON escaping, finite-number, and parser regression tests.

use crate::{DiagCode, Diagnostic, DiagnosticCause, FactDetail, GeometryIssue, TextClipKind};
use kpui_types::SourceSite;

/// Checks escaping for quotes, slashes, all short escapes, and remaining control bytes.
#[test]
fn json_escapes_every_string_path_and_classifies_non_finite_numbers_as_null() {
    let diagnostic = Diagnostic::new(
        DiagCode::UnintentionalTextClip,
        "p\"\\\n\r\t\u{0008}\u{000c}\u{0001}",
        SourceSite::synthetic("f\"\\\n\t.rs", 4, 2),
        "message \"\\\n\r\t\u{0000}",
    )
    .with_cause(DiagnosticCause::FixedAxisConstraint {
        ancestor_path: "a\"\\\n".to_owned(),
        axis: "x\"\\",
        limit_px: f32::NAN,
        site: SourceSite::synthetic("cause\u{0002}.rs", 8, 1),
    });
    let json = diagnostic.to_compact_json();
    assert!(json.contains("\\\\"));
    assert!(json.contains("\\b\\f"));
    assert!(json.contains("\\u0001"));
    assert!(json.contains("\\u0002"));
    assert!(json.contains("\"limit_px\":null"));
    assert!(!json.contains(":NaN") && !json.contains(":inf"));
    assert_valid_json(&json);

    for value in [f32::INFINITY, f32::NEG_INFINITY] {
        let item = Diagnostic::new(
            DiagCode::UnintentionalTextClip,
            "",
            SourceSite::synthetic("x", 1, 1),
            "x",
        )
        .with_fact(crate::DiagnosticFact::new(
            DiagCode::UnintentionalTextClip,
            1,
            kpui_types::Revision::INITIAL,
            kpui_types::ScopeId::INVALID,
            kpui_types::NodeId::INVALID,
            SourceSite::synthetic("x", 1, 1),
            FactDetail::TextClip {
                kind: TextClipKind::AdvanceOverflow,
                overflow_px: value,
            },
        ));
        let encoded = item.to_compact_json();
        assert!(encoded.contains("\"overflow_px\":null"));
        assert_valid_json(&encoded);
    }

    let secret = Diagnostic::new(
        DiagCode::IncrementalDivergence,
        "root/password-field",
        SourceSite::synthetic("secret.rs", 2, 4),
        "secret text value",
    )
    .with_sensitive(true)
    .with_cause(DiagnosticCause::CanonicalMismatch {
        field: "value",
        incremental: "sensitive-now".to_owned(),
        full_rebuild: "sensitive-before".to_owned(),
    });
    assert_eq!(secret.message(), "[REDACTED]");
    assert_eq!(secret.node_path(), "[REDACTED]");
    let redacted = secret.to_compact_json();
    assert!(!redacted.contains("secret text") && !redacted.contains("sensitive-now"));
    assert!(redacted.matches("[REDACTED]").count() >= 4);
    assert_valid_json(&redacted);

    let issue = FactDetail::Geometry {
        reason: GeometryIssue::DerivedEdgeOverflow,
    };
    assert_eq!(
        format!("{issue:?}"),
        "Geometry { reason: DerivedEdgeOverflow }"
    );
}

fn assert_valid_json(value: &str) {
    let bytes = value.as_bytes();
    let mut cursor = 0;
    skip_space(bytes, &mut cursor);
    assert!(parse_value(bytes, &mut cursor));
    skip_space(bytes, &mut cursor);
    assert_eq!(cursor, bytes.len());
}

fn parse_value(bytes: &[u8], cursor: &mut usize) -> bool {
    skip_space(bytes, cursor);
    match bytes.get(*cursor).copied() {
        Some(b'{') => parse_object(bytes, cursor),
        Some(b'[') => parse_array(bytes, cursor),
        Some(b'"') => parse_string(bytes, cursor),
        Some(b't') => parse_literal(bytes, cursor, b"true"),
        Some(b'f') => parse_literal(bytes, cursor, b"false"),
        Some(b'n') => parse_literal(bytes, cursor, b"null"),
        Some(b'-' | b'0'..=b'9') => parse_number(bytes, cursor),
        _ => false,
    }
}

fn parse_object(bytes: &[u8], cursor: &mut usize) -> bool {
    *cursor += 1;
    skip_space(bytes, cursor);
    if consume(bytes, cursor, b'}') {
        return true;
    }
    loop {
        if !parse_string(bytes, cursor) {
            return false;
        }
        skip_space(bytes, cursor);
        if !consume(bytes, cursor, b':') || !parse_value(bytes, cursor) {
            return false;
        }
        skip_space(bytes, cursor);
        if consume(bytes, cursor, b'}') {
            return true;
        }
        if !consume(bytes, cursor, b',') {
            return false;
        }
        skip_space(bytes, cursor);
    }
}

fn parse_array(bytes: &[u8], cursor: &mut usize) -> bool {
    *cursor += 1;
    skip_space(bytes, cursor);
    if consume(bytes, cursor, b']') {
        return true;
    }
    loop {
        if !parse_value(bytes, cursor) {
            return false;
        }
        skip_space(bytes, cursor);
        if consume(bytes, cursor, b']') {
            return true;
        }
        if !consume(bytes, cursor, b',') {
            return false;
        }
    }
}

fn parse_string(bytes: &[u8], cursor: &mut usize) -> bool {
    if !consume(bytes, cursor, b'"') {
        return false;
    }
    while let Some(byte) = bytes.get(*cursor).copied() {
        *cursor += 1;
        match byte {
            b'"' => return true,
            0..=0x1f => return false,
            b'\\' => {
                let Some(escape) = bytes.get(*cursor).copied() else {
                    return false;
                };
                *cursor += 1;
                match escape {
                    b'"' | b'\\' | b'/' | b'b' | b'f' | b'n' | b'r' | b't' => {}
                    b'u' => {
                        for _ in 0..4 {
                            let Some(digit) = bytes.get(*cursor).copied() else {
                                return false;
                            };
                            if !digit.is_ascii_hexdigit() {
                                return false;
                            }
                            *cursor += 1;
                        }
                    }
                    _ => return false,
                }
            }
            _ => {}
        }
    }
    false
}

fn parse_number(bytes: &[u8], cursor: &mut usize) -> bool {
    consume(bytes, cursor, b'-');
    if consume(bytes, cursor, b'0') {
        if bytes.get(*cursor).is_some_and(u8::is_ascii_digit) {
            return false;
        }
    } else if !consume_digits(bytes, cursor, true) {
        return false;
    }
    if consume(bytes, cursor, b'.') && !consume_digits(bytes, cursor, true) {
        return false;
    }
    if bytes
        .get(*cursor)
        .is_some_and(|byte| *byte == b'e' || *byte == b'E')
    {
        *cursor += 1;
        if bytes
            .get(*cursor)
            .is_some_and(|byte| *byte == b'+' || *byte == b'-')
        {
            *cursor += 1;
        }
        if !consume_digits(bytes, cursor, true) {
            return false;
        }
    }
    true
}

fn consume_digits(bytes: &[u8], cursor: &mut usize, at_least_one: bool) -> bool {
    let start = *cursor;
    while bytes.get(*cursor).is_some_and(u8::is_ascii_digit) {
        *cursor += 1;
    }
    !at_least_one || *cursor > start
}

fn parse_literal(bytes: &[u8], cursor: &mut usize, literal: &[u8]) -> bool {
    let end = (*cursor).saturating_add(literal.len());
    if bytes.get(*cursor..end) == Some(literal) {
        *cursor += literal.len();
        true
    } else {
        false
    }
}

fn consume(bytes: &[u8], cursor: &mut usize, expected: u8) -> bool {
    if bytes.get(*cursor) == Some(&expected) {
        *cursor += 1;
        true
    } else {
        false
    }
}

fn skip_space(bytes: &[u8], cursor: &mut usize) {
    while bytes.get(*cursor).is_some_and(u8::is_ascii_whitespace) {
        *cursor += 1;
    }
}
