// @author kongweiguang

//! Deterministic schema v1 JSON serializer with one RFC 8259 escaping path.

use core::fmt::Write as _;

use crate::{Diagnostic, DiagnosticCause, FactDetail, GeometryIssue};

impl Diagnostic {
    /// Emits deterministic schema v1 JSON without `serde` and with finite numeric tokens only.
    #[must_use]
    pub fn to_compact_json(&self) -> String {
        let mut out = String::with_capacity(384);
        out.push_str("{\"schema_version\":1,\"code\":");
        push_json_str(&mut out, self.code().as_str());
        out.push_str(",\"severity\":");
        push_json_str(&mut out, self.severity().as_str());
        let _ = write!(
            out,
            ",\"frame\":{},\"revision\":{},\"phase\":",
            self.frame(),
            self.revision().0
        );
        push_json_str(&mut out, self.phase().as_str());
        out.push_str(",\"node\":{\"path\":");
        push_json_str(
            &mut out,
            if self.is_sensitive() {
                "[REDACTED]"
            } else {
                self.node_path()
            },
        );
        out.push_str(",\"scope\":");
        push_handle(&mut out, self.scope().raw());
        out.push_str(",\"id\":");
        push_handle(&mut out, self.node().raw());
        out.push_str("},\"source\":");
        push_site(&mut out, self.site());
        out.push_str(",\"message\":");
        push_json_str(
            &mut out,
            if self.is_sensitive() {
                "[REDACTED]"
            } else {
                self.message()
            },
        );
        out.push_str(",\"facts\":");
        match self.fact() {
            Some(fact) => push_fact(&mut out, fact.detail),
            None => out.push_str("null"),
        }
        out.push_str(",\"causes\":[");
        for (index, cause) in self.causes().iter().enumerate() {
            if index != 0 {
                out.push(',');
            }
            push_cause(&mut out, cause, self.is_sensitive());
        }
        out.push_str("],\"causes_truncated\":");
        out.push_str(if self.causes_truncated() {
            "true"
        } else {
            "false"
        });
        out.push_str(",\"replay\":");
        if let Some(replay) = self.replay() {
            let _ = write!(out, "{{\"seed\":{},\"step\":{}}}", replay.seed, replay.step);
        } else {
            out.push_str("null");
        }
        out.push('}');
        out
    }
}

impl crate::DiagnosticReport {
    /// Emits a deterministic JSON array in diagnostic insertion order.
    #[must_use]
    pub fn to_compact_json(&self) -> String {
        let mut out = String::from("[");
        for (index, diagnostic) in self.diagnostics().iter().enumerate() {
            if index != 0 {
                out.push(',');
            }
            out.push_str(&diagnostic.to_compact_json());
        }
        out.push(']');
        out
    }
}

fn push_json_str(out: &mut String, value: &str) {
    out.push('"');
    for character in value.chars() {
        match character {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\u{0008}' => out.push_str("\\b"),
            '\u{000c}' => out.push_str("\\f"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            control if (control as u32) < 0x20 => {
                let _ = write!(out, "\\u{:04x}", control as u32);
            }
            ordinary => out.push(ordinary),
        }
    }
    out.push('"');
}

fn push_float(out: &mut String, value: f32) {
    if value.is_finite() {
        let _ = write!(out, "{value}");
    } else {
        out.push_str("null");
    }
}

fn push_handle(out: &mut String, raw: u64) {
    if raw == 0 {
        out.push_str("null");
    } else {
        let handle = format!("{}@{}", raw as u32, raw >> 32);
        push_json_str(out, &handle);
    }
}

fn push_site(out: &mut String, site: kpui_types::SourceSite) {
    out.push_str("{\"file\":");
    push_json_str(out, site.file);
    let _ = write!(out, ",\"line\":{},\"column\":{}}}", site.line, site.column);
}

fn push_kind_object(out: &mut String, kind: &str) {
    out.push_str("{\"kind\":");
    push_json_str(out, kind);
}

fn push_fact(out: &mut String, detail: FactDetail) {
    match detail {
        FactDetail::None => {
            push_kind_object(out, "none");
            out.push('}');
        }
        FactDetail::Geometry { reason } => push_geometry_fact(out, reason),
        FactDetail::Overflow { axis, overflow_px } => push_overflow_fact(out, axis, overflow_px),
        FactDetail::TextClip { kind, overflow_px } => push_text_clip_fact(out, kind, overflow_px),
        FactDetail::HitArea {
            width_px,
            height_px,
        } => push_hit_area_fact(out, width_px, height_px),
        FactDetail::Overlap {
            other,
            area_px2,
            capped,
        } => push_overlap_fact(out, other, area_px2, capped),
        FactDetail::HitTarget {
            width_px,
            height_px,
            minimum_px,
        } => push_hit_target_fact(out, width_px, height_px, minimum_px),
        FactDetail::DuplicateSibling {
            parent,
            local_key,
            first_site,
            duplicate_site,
        } => push_duplicate_fact(out, parent, local_key, first_site, duplicate_site),
    }
}

fn push_geometry_fact(out: &mut String, reason: GeometryIssue) {
    push_kind_object(out, "geometry");
    out.push_str(",\"reason\":");
    push_json_str(out, geometry_issue_name(reason));
    out.push('}');
}

fn push_overflow_fact(out: &mut String, axis: crate::Axis, overflow_px: f32) {
    push_kind_object(out, "overflow");
    out.push_str(",\"axis\":");
    push_json_str(out, axis.as_str());
    out.push_str(",\"overflow_px\":");
    push_float(out, overflow_px);
    out.push('}');
}

fn push_text_clip_fact(out: &mut String, kind: crate::TextClipKind, overflow_px: f32) {
    push_kind_object(out, "text_clip");
    out.push_str(",\"clip_kind\":");
    push_json_str(
        out,
        match kind {
            crate::TextClipKind::AdvanceOverflow => "advance_overflow",
            crate::TextClipKind::UnexpectedInkClip => "unexpected_ink_clip",
        },
    );
    out.push_str(",\"overflow_px\":");
    push_float(out, overflow_px);
    out.push('}');
}

fn push_hit_area_fact(out: &mut String, width_px: f32, height_px: f32) {
    push_kind_object(out, "hit_area");
    out.push_str(",\"width_px\":");
    push_float(out, width_px);
    out.push_str(",\"height_px\":");
    push_float(out, height_px);
    out.push('}');
}

fn push_overlap_fact(out: &mut String, other: kpui_types::NodeId, area_px2: f32, capped: bool) {
    push_kind_object(out, "overlap");
    out.push_str(",\"other\":");
    push_handle(out, other.raw());
    out.push_str(",\"area_px2\":");
    push_float(out, area_px2);
    out.push_str(if capped {
        ",\"capped\":true}"
    } else {
        ",\"capped\":false}"
    });
}

fn push_hit_target_fact(out: &mut String, width_px: f32, height_px: f32, minimum_px: f32) {
    push_kind_object(out, "hit_target");
    out.push_str(",\"width_px\":");
    push_float(out, width_px);
    out.push_str(",\"height_px\":");
    push_float(out, height_px);
    out.push_str(",\"minimum_px\":");
    push_float(out, minimum_px);
    out.push('}');
}

fn push_duplicate_fact(
    out: &mut String,
    parent: kpui_types::NodeId,
    local_key: kpui_types::LocalNodeKey,
    first_site: kpui_types::SourceSite,
    duplicate_site: kpui_types::SourceSite,
) {
    push_kind_object(out, "duplicate_sibling");
    out.push_str(",\"parent\":");
    push_handle(out, parent.raw());
    out.push_str(",\"namespace\":");
    let prefix = if local_key.is_row_keyed { "row" } else { "key" };
    push_json_str(out, &format!("{prefix}:{:x}", local_key.key.0));
    out.push_str(",\"first_source\":");
    push_site(out, first_site);
    out.push_str(",\"duplicate_source\":");
    push_site(out, duplicate_site);
    out.push('}');
}

fn geometry_issue_name(issue: GeometryIssue) -> &'static str {
    match issue {
        GeometryIssue::NonFinite => "non_finite",
        GeometryIssue::NegativeSize => "negative_size",
        GeometryIssue::DerivedEdgeOverflow => "derived_edge_overflow",
        GeometryIssue::InvalidTransform => "invalid_transform",
        GeometryIssue::OutsideLayoutDomain => "outside_layout_domain",
    }
}

fn push_cause(out: &mut String, cause: &DiagnosticCause, redact: bool) {
    match cause {
        DiagnosticCause::None => out.push_str("null"),
        DiagnosticCause::FixedAxisConstraint {
            ancestor_path,
            axis,
            limit_px,
            site,
        } => push_fixed_axis_cause(out, ancestor_path, axis, *limit_px, *site, redact),
        DiagnosticCause::ConflictingSibling {
            first_site,
            key_raw,
        } => push_conflicting_cause(out, *first_site, *key_raw),
        DiagnosticCause::DuplicateSibling(duplicate) => push_duplicate_cause(out, duplicate),
        DiagnosticCause::StaleHandle {
            kind,
            index,
            expected_generation,
            observed_generation,
        } => push_stale_handle_cause(
            out,
            kind,
            *index,
            *expected_generation,
            *observed_generation,
        ),
        DiagnosticCause::BroadScopeInvalidation { emitted_slots } => {
            push_scope_invalidation_cause(out, *emitted_slots);
        }
        DiagnosticCause::CanonicalMismatch {
            field,
            incremental,
            full_rebuild,
        } => push_mismatch_cause(out, field, incremental, full_rebuild, redact),
        DiagnosticCause::Message(message) => push_message_cause(out, message, redact),
    }
}

fn push_fixed_axis_cause(
    out: &mut String,
    ancestor_path: &str,
    axis: &str,
    limit_px: f32,
    site: kpui_types::SourceSite,
    redact: bool,
) {
    push_kind_object(out, "fixed_axis_constraint");
    out.push_str(",\"ancestor_path\":");
    push_json_str(out, if redact { "[REDACTED]" } else { ancestor_path });
    out.push_str(",\"axis\":");
    push_json_str(out, axis);
    out.push_str(",\"limit_px\":");
    push_float(out, limit_px);
    out.push_str(",\"source\":");
    push_site(out, site);
    out.push('}');
}

fn push_conflicting_cause(out: &mut String, site: kpui_types::SourceSite, key_raw: u64) {
    push_kind_object(out, "conflicting_sibling");
    out.push_str(",\"key\":");
    push_json_str(out, &format!("{key_raw:x}"));
    out.push_str(",\"first_source\":");
    push_site(out, site);
    out.push('}');
}

fn push_duplicate_cause(out: &mut String, duplicate: &crate::DuplicateSibling) {
    push_kind_object(out, "duplicate_sibling");
    out.push_str(",\"parent\":");
    push_handle(out, duplicate.parent.raw());
    out.push_str(",\"namespace\":");
    push_json_str(out, &duplicate.to_string());
    out.push_str(",\"first_source\":");
    push_site(out, duplicate.first_site);
    out.push_str(",\"duplicate_source\":");
    push_site(out, duplicate.duplicate_site);
    out.push_str(",\"rollback\":");
    push_json_str(out, rollback_name(duplicate.rollback));
    out.push('}');
}

fn rollback_name(rollback: crate::RollbackOutcome) -> &'static str {
    match rollback {
        crate::RollbackOutcome::RolledBackToCommitted => "rolled_back_to_committed",
        crate::RollbackOutcome::RetryPending => "retry_pending",
        crate::RollbackOutcome::RollbackFailed => "rollback_failed",
    }
}

fn push_stale_handle_cause(out: &mut String, kind: &str, index: u32, expected: u32, observed: u32) {
    push_kind_object(out, "stale_handle");
    out.push_str(",\"handle\":");
    push_json_str(out, kind);
    let _ = write!(
        out,
        ",\"index\":{index},\"expected_generation\":{expected},\"observed_generation\":{observed}}}"
    );
}

fn push_scope_invalidation_cause(out: &mut String, emitted_slots: u32) {
    push_kind_object(out, "broad_scope_invalidation");
    let _ = write!(out, ",\"emitted_slots\":{emitted_slots}}}");
}

fn push_mismatch_cause(
    out: &mut String,
    field: &str,
    incremental: &str,
    full_rebuild: &str,
    redact: bool,
) {
    push_kind_object(out, "canonical_mismatch");
    out.push_str(",\"field\":");
    push_json_str(out, field);
    out.push_str(",\"incremental\":");
    push_json_str(out, if redact { "[REDACTED]" } else { incremental });
    out.push_str(",\"full_rebuild\":");
    push_json_str(out, if redact { "[REDACTED]" } else { full_rebuild });
    out.push('}');
}

fn push_message_cause(out: &mut String, message: &str, redact: bool) {
    push_kind_object(out, "message");
    out.push_str(",\"message\":");
    push_json_str(out, if redact { "[REDACTED]" } else { message });
    out.push('}');
}

#[cfg(test)]
mod tests;
