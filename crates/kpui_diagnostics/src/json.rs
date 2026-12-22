// @author kongweiguang

//! Deterministic, zero-`serde` `RFC 8259` single-line compact JSON diagnostic serializer.

use crate::{Diagnostic, DiagnosticCause};
use core::fmt::Write as _;

impl Diagnostic {
    /// Exports deterministic, zero-`serde` `RFC 8259` single-line compact JSON (escapes Windows backslashes and control characters).
    #[must_use]
    pub fn to_compact_json(&self) -> String {
        let mut out = String::with_capacity(256);
        out.push_str("{\"schema_version\":1,\"code\":\"");
        out.push_str(self.code().as_str());
        out.push_str("\",\"severity\":\"");
        out.push_str(self.severity().as_str());
        let _ = write!(
            out,
            "\",\"frame\":{},\"revision\":{},\"node_path\":",
            self.frame(),
            self.revision().0
        );
        push_json_str(&mut out, self.node_path());
        out.push_str(",\"source\":{\"file\":");
        push_json_str(&mut out, self.site().file);
        let _ = write!(
            out,
            ",\"line\":{},\"column\":{}}},\"message\":",
            self.site().line,
            self.site().column
        );
        push_json_str(&mut out, self.message());
        out.push_str(",\"causes\":[");
        for (idx, cause) in self.causes().iter().enumerate() {
            if idx > 0 {
                out.push(',');
            }
            push_cause_json(&mut out, cause);
        }
        out.push_str("]}");
        out
    }
}

fn push_json_str(out: &mut String, s: &str) {
    out.push('"');
    for ch in s.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => {
                let _ = write!(out, "\\u{:04x}", c as u32);
            }
            c => out.push(c),
        }
    }
    out.push('"');
}

fn push_cause_json(out: &mut String, cause: &DiagnosticCause) {
    match cause {
        DiagnosticCause::FixedAxisConstraint {
            ancestor_path,
            axis,
            limit_px,
            site,
        } => {
            out.push_str("{\"kind\":\"fixed_axis_constraint\",\"ancestor_path\":");
            push_json_str(out, ancestor_path);
            let _ = write!(
                out,
                ",\"axis\":\"{axis}\",\"limit_px\":{limit_px},\"line\":{}}}",
                site.line
            );
        }
        DiagnosticCause::ConflictingSibling {
            first_site,
            key_raw,
        } => {
            let _ = write!(
                out,
                "{{\"kind\":\"conflicting_sibling\",\"key\":\"{key_raw:#x}\",\"first_line\":{}}}",
                first_site.line
            );
        }
        DiagnosticCause::StaleHandle {
            kind,
            index,
            expected_generation,
            observed_generation,
        } => {
            let _ = write!(
                out,
                "{{\"kind\":\"stale_handle\",\"handle\":\"{kind}\",\"index\":{index},\"expected_gen\":{expected_generation},\"observed_gen\":{observed_generation}}}"
            );
        }
        DiagnosticCause::BroadScopeInvalidation { emitted_slots } => {
            let _ = write!(
                out,
                "{{\"kind\":\"broad_scope_invalidation\",\"emitted_slots\":{emitted_slots}}}"
            );
        }
        DiagnosticCause::CanonicalMismatch {
            field,
            incremental,
            full_rebuild,
        } => {
            let _ = write!(
                out,
                "{{\"kind\":\"canonical_mismatch\",\"field\":\"{field}\",\"incremental\":"
            );
            push_json_str(out, incremental);
            out.push_str(",\"full_rebuild\":");
            push_json_str(out, full_rebuild);
            out.push('}');
        }
    }
}
