// @author kongweiguang

//! Typed response JSON projection and safe decoding for the inspect protocol.

use super::{
    DiagnosticSummary, DiffResponse, ExplainResponse, FullResetSummary, InspectError,
    InspectResponse, SnapshotResponse,
};
use crate::json::{self, JsonValue};
use crate::session::{ActionOutcome, PerfSnapshot};
use kpui_diagnostics::semantic_dump::{SemanticFlags, SemanticNode, SemanticRole};
use kpui_types::{NodeId, Rect};

/// Encodes a successful typed operation response in the shared wire envelope.
pub fn encode_success(response: &InspectResponse) -> String {
    format!("{{\"ok\":true,\"result\":{}}}", response_json(response))
}

/// Encodes a structured error and includes KUI019 for stale revisions.
pub fn encode_error(error: &InspectError) -> String {
    let (kind, detail) = match error {
        InspectError::Unauthorized => ("Unauthorized", String::new()),
        InspectError::FrameTooLarge { len, max } => {
            ("FrameTooLarge", format!("\"len\":{len},\"max\":{max}"))
        }
        InspectError::QueueFull => ("QueueFull", String::new()),
        InspectError::StaleRevision { expected, current } => (
            "StaleRevision",
            format!("\"expected\":{expected},\"current\":{current}"),
        ),
        InspectError::UnknownNode(id) => ("UnknownNode", format!("\"node_id\":{id}")),
        InspectError::Timeout => ("Timeout", String::new()),
        InspectError::Io(message) => ("Io", format!("\"message\":{}", json::quote(message))),
        InspectError::ProtocolError(message) => (
            "ProtocolError",
            format!("\"message\":{}", json::quote(message)),
        ),
        InspectError::Unsupported(message) => (
            "Unsupported",
            format!("\"message\":{}", json::quote(message)),
        ),
    };
    let code = error
        .diag_code()
        .map_or_else(|| "null".to_owned(), json::quote);
    format!(
        "{{\"ok\":false,\"error\":{{\"kind\":{},\"code\":{code},\"detail\":{{{detail}}}}}}}",
        json::quote(kind)
    )
}

/// Decodes an operation result or one structured error envelope.
pub fn decode_envelope(source: &str) -> Result<InspectResponse, InspectError> {
    let value = json::parse(source).map_err(InspectError::ProtocolError)?;
    if value.get("ok").and_then(JsonValue::as_bool) != Some(true) {
        return Err(decode_error(&value)?);
    }
    decode_response(
        value
            .get("result")
            .ok_or_else(|| InspectError::ProtocolError("missing result".to_owned()))?,
    )
}

/// Converts an operation response to deterministic JSON for MCP content and client tooling.
pub fn response_json(response: &InspectResponse) -> String {
    match response {
        InspectResponse::Snapshot(value) => format!(
            "{{\"op\":\"ui_snapshot\",\"revision\":{},\"snapshot\":{}}}",
            value.revision,
            json::quote(&value.snapshot)
        ),
        InspectResponse::Diff(value) => diff_json(value),
        InspectResponse::Find(nodes) => {
            format!("{{\"op\":\"ui_find\",\"nodes\":{}}}", nodes_json(nodes))
        }
        InspectResponse::Act(value) => action_json(value),
        InspectResponse::Lint(report) => format!("{{\"op\":\"ui_lint\",\"report\":{report}}}"),
        InspectResponse::Explain(value) => format!(
            "{{\"op\":\"ui_explain\",\"node\":{},\"related_diagnostics\":{}}}",
            node_json(&value.node),
            summaries_json(&value.related_diagnostics)
        ),
        InspectResponse::Perf(value) => perf_json(value),
    }
}

fn diff_json(value: &DiffResponse) -> String {
    let reset = value.full_reset_required.as_ref().map_or_else(|| "null".to_owned(), |entry| {
        format!("{{\"requested_rev\":{},\"oldest_retained_rev\":{},\"current_rev\":{},\"full_snapshot\":{}}}", entry.requested_rev, entry.oldest_retained_rev, entry.current_rev, json::quote(&entry.full_snapshot))
    });
    format!(
        "{{\"op\":\"ui_diff\",\"from_revision\":{},\"to_revision\":{},\"diff\":{},\"full_reset_required\":{},\"reset\":{reset}}}",
        value.from_revision,
        value.to_revision,
        value
            .diff
            .as_ref()
            .map_or_else(|| "null".to_owned(), |text| json::quote(text)),
        value.full_reset_required.is_some()
    )
}

fn action_json(value: &ActionOutcome) -> String {
    format!(
        "{{\"op\":\"ui_act\",\"accepted\":{},\"message\":{},\"revision\":{}}}",
        value.accepted,
        json::quote(&value.message),
        value.revision
    )
}

fn perf_json(value: &PerfSnapshot) -> String {
    format!(
        "{{\"op\":\"ui_perf\",\"slots\":{},\"scopes\":{},\"frame_index\":{},\"snapshot_latency_us\":{},\"retained_revisions\":{},\"quads\":{},\"scale_factor\":{}}}",
        value.slots,
        value.scopes,
        value.frame_index,
        value.snapshot_latency_us,
        value.retained_revisions,
        value.quads,
        finite_float(value.scale_factor)
    )
}

fn decode_response(value: &JsonValue) -> Result<InspectResponse, InspectError> {
    match required_string(value, "op")? {
        "ui_snapshot" => Ok(InspectResponse::Snapshot(SnapshotResponse {
            revision: required_u64(value, "revision")?,
            snapshot: required_string(value, "snapshot")?.to_owned(),
        })),
        "ui_diff" => Ok(InspectResponse::Diff(parse_diff(value)?)),
        "ui_find" => Ok(InspectResponse::Find(parse_nodes(value.get("nodes"))?)),
        "ui_act" => Ok(InspectResponse::Act(ActionOutcome {
            accepted: required_bool(value, "accepted")?,
            message: required_string(value, "message")?.to_owned(),
            revision: required_u64(value, "revision")?,
        })),
        "ui_lint" => Ok(InspectResponse::Lint(
            value
                .get("report")
                .map_or_else(|| "[]".to_owned(), stringify_value),
        )),
        "ui_explain" => Ok(InspectResponse::Explain(ExplainResponse {
            node: parse_node(
                value
                    .get("node")
                    .ok_or_else(|| InspectError::ProtocolError("missing node".to_owned()))?,
            )?,
            related_diagnostics: parse_summaries(value.get("related_diagnostics"))?,
        })),
        "ui_perf" => Ok(InspectResponse::Perf(PerfSnapshot {
            slots: required_usize(value, "slots")?,
            scopes: required_usize(value, "scopes")?,
            frame_index: required_u64(value, "frame_index")?,
            snapshot_latency_us: required_u64(value, "snapshot_latency_us")?,
            retained_revisions: required_usize(value, "retained_revisions")?,
            quads: required_usize(value, "quads")?,
            scale_factor: required_f32(value, "scale_factor")?,
        })),
        other => Err(InspectError::ProtocolError(format!(
            "unknown response operation {other}"
        ))),
    }
}

fn parse_diff(value: &JsonValue) -> Result<DiffResponse, InspectError> {
    let reset = match value.get("reset") {
        Some(JsonValue::Object(_)) => {
            let entry = value
                .get("reset")
                .ok_or_else(|| InspectError::ProtocolError("reset object is missing".to_owned()))?;
            Some(FullResetSummary {
                requested_rev: required_u64(entry, "requested_rev")?,
                oldest_retained_rev: required_u64(entry, "oldest_retained_rev")?,
                current_rev: required_u64(entry, "current_rev")?,
                full_snapshot: required_string(entry, "full_snapshot")?.to_owned(),
            })
        }
        _ => None,
    };
    Ok(DiffResponse {
        from_revision: required_u64(value, "from_revision")?,
        to_revision: required_u64(value, "to_revision")?,
        diff: optional_string(value, "diff")?,
        full_reset_required: reset,
    })
}

fn parse_nodes(value: Option<&JsonValue>) -> Result<Vec<SemanticNode>, InspectError> {
    let entries = value
        .and_then(JsonValue::as_array)
        .ok_or_else(|| InspectError::ProtocolError("nodes must be an array".to_owned()))?;
    entries.iter().map(parse_node).collect()
}

fn parse_node(value: &JsonValue) -> Result<SemanticNode, InspectError> {
    let rect = value
        .get("rect")
        .ok_or_else(|| InspectError::ProtocolError("node rect is missing".to_owned()))?;
    let role = parse_role(required_string(value, "role")?);
    let index = required_u64(value, "index")?
        .try_into()
        .map_err(|_| InspectError::ProtocolError("node index exceeds u32".to_owned()))?;
    let mut node = SemanticNode::new(
        NodeId::from_raw(required_u64(value, "id")?),
        NodeId::from_raw(optional_u64(value, "parent")?.unwrap_or(0)),
        index,
        role,
        required_string(value, "path")?,
        Rect::from_xywh(
            required_f32(rect, "x")?,
            required_f32(rect, "y")?,
            required_f32(rect, "width")?,
            required_f32(rect, "height")?,
        ),
    );
    if let Some(label) = optional_string(value, "label")? {
        node = node.with_label(label);
    }
    if let Some(text) = optional_string(value, "text")? {
        node = node.with_text(text);
    }
    if let Some(item) = optional_string(value, "value")? {
        node = node.with_value(item);
    }
    if optional_bool(value, "sensitive")?.unwrap_or(false) || role == SemanticRole::Password {
        node = node.with_flags(SemanticFlags::SENSITIVE);
    }
    Ok(node
        .focused(optional_bool(value, "focused")?.unwrap_or(false))
        .enabled(optional_bool(value, "enabled")?.unwrap_or(true)))
}

fn parse_summaries(value: Option<&JsonValue>) -> Result<Vec<DiagnosticSummary>, InspectError> {
    let entries = value.and_then(JsonValue::as_array).ok_or_else(|| {
        InspectError::ProtocolError("related_diagnostics must be an array".to_owned())
    })?;
    entries
        .iter()
        .map(|entry| {
            Ok(DiagnosticSummary {
                code: required_string(entry, "code")?.to_owned(),
                severity: required_string(entry, "severity")?.to_owned(),
                message: required_string(entry, "message")?.to_owned(),
            })
        })
        .collect()
}

fn decode_error(value: &JsonValue) -> Result<InspectError, InspectError> {
    let error = value
        .get("error")
        .ok_or_else(|| InspectError::ProtocolError("missing error envelope".to_owned()))?;
    let detail = error.get("detail").unwrap_or(&JsonValue::Null);
    match required_string(error, "kind")? {
        "Unauthorized" => Ok(InspectError::Unauthorized),
        "FrameTooLarge" => Ok(InspectError::FrameTooLarge {
            len: required_u64(detail, "len")?
                .try_into()
                .map_err(|_| InspectError::ProtocolError("frame length exceeds u32".to_owned()))?,
            max: required_u64(detail, "max")?
                .try_into()
                .map_err(|_| InspectError::ProtocolError("frame maximum exceeds u32".to_owned()))?,
        }),
        "QueueFull" => Ok(InspectError::QueueFull),
        "StaleRevision" => Ok(InspectError::StaleRevision {
            expected: required_u64(detail, "expected")?,
            current: required_u64(detail, "current")?,
        }),
        "UnknownNode" => Ok(InspectError::UnknownNode(required_u64(detail, "node_id")?)),
        "Timeout" => Ok(InspectError::Timeout),
        "Io" => Ok(InspectError::Io(
            required_string(detail, "message")?.to_owned(),
        )),
        "ProtocolError" => Ok(InspectError::ProtocolError(
            required_string(detail, "message")?.to_owned(),
        )),
        "Unsupported" => Ok(InspectError::Unsupported(
            required_string(detail, "message")?.to_owned(),
        )),
        other => Err(InspectError::ProtocolError(format!(
            "unknown error kind {other}"
        ))),
    }
}

fn node_json(node: &SemanticNode) -> String {
    let sensitive = node.is_sensitive();
    let text = optional_node_string(node.text(), sensitive);
    let label = optional_node_string(node.label(), sensitive);
    let value = optional_node_string(node.value(), sensitive);
    let rect = node.rect();
    format!(
        "{{\"id\":{},\"parent\":{},\"index\":{},\"role\":{},\"path\":{},\"rect\":{{\"x\":{},\"y\":{},\"width\":{},\"height\":{}}},\"label\":{label},\"text\":{text},\"value\":{value},\"sensitive\":{sensitive},\"focused\":false,\"enabled\":true}}",
        node.id().raw(),
        node.parent().raw(),
        node.index(),
        json::quote(node.role().as_str()),
        json::quote(node.path()),
        finite_float(rect.origin.x.0),
        finite_float(rect.origin.y.0),
        finite_float(rect.size.width.0),
        finite_float(rect.size.height.0)
    )
}

fn optional_node_string(value: Option<&str>, sensitive: bool) -> String {
    value.map_or_else(
        || "null".to_owned(),
        |item| json::quote(if sensitive { "[REDACTED]" } else { item }),
    )
}

fn nodes_json(nodes: &[SemanticNode]) -> String {
    format!(
        "[{}]",
        nodes.iter().map(node_json).collect::<Vec<_>>().join(",")
    )
}

fn summaries_json(summaries: &[DiagnosticSummary]) -> String {
    format!(
        "[{}]",
        summaries
            .iter()
            .map(|item| format!(
                "{{\"code\":{},\"severity\":{},\"message\":{}}}",
                json::quote(&item.code),
                json::quote(&item.severity),
                json::quote(&item.message)
            ))
            .collect::<Vec<_>>()
            .join(",")
    )
}

fn stringify_value(value: &JsonValue) -> String {
    match value {
        JsonValue::Null => "null".to_owned(),
        JsonValue::Bool(item) => item.to_string(),
        JsonValue::Number(item) => item.clone(),
        JsonValue::String(item) => json::quote(item),
        JsonValue::Array(items) => format!(
            "[{}]",
            items
                .iter()
                .map(stringify_value)
                .collect::<Vec<_>>()
                .join(",")
        ),
        JsonValue::Object(fields) => format!(
            "{{{}}}",
            fields
                .iter()
                .map(|(key, item)| format!("{}:{}", json::quote(key), stringify_value(item)))
                .collect::<Vec<_>>()
                .join(",")
        ),
    }
}

fn parse_role(value: &str) -> SemanticRole {
    match value {
        "region" => SemanticRole::Region,
        "toolbar" => SemanticRole::Toolbar,
        "button" => SemanticRole::Button,
        "text" => SemanticRole::Text,
        "textbox" => SemanticRole::Textbox,
        "password" => SemanticRole::Password,
        "link" => SemanticRole::Link,
        "decoration" => SemanticRole::Decoration,
        _ => SemanticRole::Generic,
    }
}

fn required_string<'a>(value: &'a JsonValue, key: &str) -> Result<&'a str, InspectError> {
    value
        .get(key)
        .and_then(JsonValue::as_str)
        .ok_or_else(|| InspectError::ProtocolError(format!("field {key} must be a string")))
}

fn optional_string(value: &JsonValue, key: &str) -> Result<Option<String>, InspectError> {
    match value.get(key) {
        None | Some(JsonValue::Null) => Ok(None),
        Some(JsonValue::String(item)) => Ok(Some(item.clone())),
        _ => Err(InspectError::ProtocolError(format!(
            "field {key} must be a string or null"
        ))),
    }
}

fn required_u64(value: &JsonValue, key: &str) -> Result<u64, InspectError> {
    value.get(key).and_then(JsonValue::as_u64).ok_or_else(|| {
        InspectError::ProtocolError(format!("field {key} must be an unsigned integer"))
    })
}

fn optional_u64(value: &JsonValue, key: &str) -> Result<Option<u64>, InspectError> {
    match value.get(key) {
        None | Some(JsonValue::Null) => Ok(None),
        Some(JsonValue::Number(_)) => required_u64(value, key).map(Some),
        _ => Err(InspectError::ProtocolError(format!(
            "field {key} must be an unsigned integer or null"
        ))),
    }
}

fn required_usize(value: &JsonValue, key: &str) -> Result<usize, InspectError> {
    value.get(key).and_then(JsonValue::as_usize).ok_or_else(|| {
        InspectError::ProtocolError(format!("field {key} must be an unsigned integer"))
    })
}

fn optional_bool(value: &JsonValue, key: &str) -> Result<Option<bool>, InspectError> {
    match value.get(key) {
        None | Some(JsonValue::Null) => Ok(None),
        Some(JsonValue::Bool(item)) => Ok(Some(*item)),
        _ => Err(InspectError::ProtocolError(format!(
            "field {key} must be a boolean or null"
        ))),
    }
}

fn required_bool(value: &JsonValue, key: &str) -> Result<bool, InspectError> {
    optional_bool(value, key)?
        .ok_or_else(|| InspectError::ProtocolError(format!("field {key} must be a boolean")))
}

fn required_f32(value: &JsonValue, key: &str) -> Result<f32, InspectError> {
    let parsed = match value.get(key) {
        Some(JsonValue::Number(text)) => text.parse::<f32>().ok(),
        _ => None,
    };
    parsed
        .filter(|number| number.is_finite())
        .ok_or_else(|| InspectError::ProtocolError(format!("field {key} must be a finite number")))
}

fn finite_float(value: f32) -> String {
    if value.is_finite() {
        value.to_string()
    } else {
        "null".to_owned()
    }
}
