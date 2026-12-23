// @author kongweiguang

//! MCP tool registry, input schemas, and typed routing into `kpui_inspect`.

use crate::json::Value;
use kpui_inspect::InspectRequest;

/// Returns JSON Schema declarations for all supported live inspection operations.
pub(crate) fn tools_list_result() -> String {
    const TOOLS: [&str; 7] = [
        r#"{"name":"ui_snapshot","description":"Return the current redacted semantic tree.","inputSchema":{"type":"object","properties":{},"additionalProperties":false}}"#,
        r#"{"name":"ui_diff","description":"Return a semantic delta or a full reset when the revision expired.","inputSchema":{"type":"object","properties":{"since":{"type":"integer","minimum":0}},"required":["since"],"additionalProperties":false}}"#,
        r#"{"name":"ui_find","description":"Search redacted semantic nodes by text and optional role.","inputSchema":{"type":"object","properties":{"query":{"type":"string"},"role":{"type":"string"},"limit":{"type":"integer","minimum":0}},"required":["query"],"additionalProperties":false}}"#,
        r#"{"name":"ui_act","description":"Dispatch an action to a live semantic node with optional revision protection.","inputSchema":{"type":"object","properties":{"node_id":{"type":"integer","minimum":0},"action":{"type":"string"},"expected_revision":{"type":"integer","minimum":0}},"required":["node_id","action"],"additionalProperties":false}}"#,
        r#"{"name":"ui_lint","description":"Return current structured KPUI diagnostics.","inputSchema":{"type":"object","properties":{},"additionalProperties":false}}"#,
        r#"{"name":"ui_explain","description":"Explain one live node and its related diagnostics.","inputSchema":{"type":"object","properties":{"node_id":{"type":"integer","minimum":0}},"required":["node_id"],"additionalProperties":false}}"#,
        r#"{"name":"ui_perf","description":"Return live frame and retained semantic history counters.","inputSchema":{"type":"object","properties":{},"additionalProperties":false}}"#,
    ];
    format!("{{\"tools\":[{}]}}", TOOLS.join(","))
}

/// Converts one MCP tool call into the matching typed inspect request.
pub(crate) fn make_request(
    name: &str,
    arguments: Option<&Value>,
) -> Result<InspectRequest, String> {
    let args = arguments.unwrap_or(&Value::Null);
    match name {
        "ui_snapshot" => Ok(InspectRequest::snapshot()),
        "ui_diff" => Ok(InspectRequest::diff(required_u64(args, "since")?)),
        "ui_find" => Ok(InspectRequest::find(
            required_string(args, "query")?,
            optional_string(args, "role")?,
            optional_usize(args, "limit")?,
        )),
        "ui_act" => Ok(InspectRequest::act(
            required_u64(args, "node_id")?,
            required_string(args, "action")?,
            optional_u64(args, "expected_revision")?,
        )),
        "ui_lint" => Ok(InspectRequest::lint()),
        "ui_explain" => Ok(InspectRequest::explain(required_u64(args, "node_id")?)),
        "ui_perf" => Ok(InspectRequest::perf()),
        other => Err(format!("unknown KPUI tool {other}")),
    }
}

fn required_string(value: &Value, key: &str) -> Result<String, String> {
    value
        .get(key)
        .and_then(Value::string)
        .map(str::to_owned)
        .ok_or_else(|| format!("argument {key} must be a string"))
}

fn optional_string(value: &Value, key: &str) -> Result<Option<String>, String> {
    match value.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(item)) => Ok(Some(item.clone())),
        _ => Err(format!("argument {key} must be a string or null")),
    }
}

fn required_u64(value: &Value, key: &str) -> Result<u64, String> {
    value
        .get(key)
        .and_then(Value::unsigned)
        .ok_or_else(|| format!("argument {key} must be an unsigned integer"))
}

fn optional_u64(value: &Value, key: &str) -> Result<Option<u64>, String> {
    match value.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::Number(_)) => required_u64(value, key).map(Some),
        _ => Err(format!(
            "argument {key} must be an unsigned integer or null"
        )),
    }
}

fn optional_usize(value: &Value, key: &str) -> Result<Option<usize>, String> {
    match value.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::Number(_)) => value
            .get(key)
            .and_then(Value::unsigned)
            .and_then(|number| usize::try_from(number).ok())
            .map(Some)
            .ok_or_else(|| format!("argument {key} is outside the supported range")),
        _ => Err(format!(
            "argument {key} must be an unsigned integer or null"
        )),
    }
}
