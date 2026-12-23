// @author kongweiguang

//! Line-oriented JSON-RPC 2.0 server for MCP initialization and tool calls.

use crate::json::{self, Value};
use crate::tools::{make_request, tools_list_result};
use kpui_inspect::InspectClient;
use std::io::{BufRead, Write};

const DEFAULT_PROTOCOL_VERSION: &str = "2024-11-05";

/// Handles one JSON-RPC message, returning `None` for MCP notifications.
pub(crate) fn handle_message(client: &mut InspectClient, source: &str) -> Option<String> {
    let message = match json::parse(source) {
        Ok(Value::Object(fields)) => Value::Object(fields),
        Ok(_) => return Some(rpc_error("null", -32600, "request must be an object")),
        Err(message) => return Some(rpc_error("null", -32700, &message)),
    };
    let method = match message.get("method").and_then(Value::string) {
        Some(method) => method,
        None => return Some(rpc_error("null", -32600, "missing method")),
    };
    let id = message.get("id").map(json::stringify);
    if method == "notifications/initialized" {
        return None;
    }
    let id = id?;
    match method {
        "initialize" => Some(initialize(&message, &id)),
        "tools/list" => Some(format!(
            "{{\"jsonrpc\":\"2.0\",\"id\":{id},\"result\":{}}}",
            tools_list_result()
        )),
        "tools/call" => Some(call_tool(client, &message, &id)),
        _ => Some(rpc_error(&id, -32601, "method not found")),
    }
}

/// Serves one MCP JSON-RPC message per input line and flushes each response.
pub(crate) fn serve_stdio<R: BufRead, W: Write>(
    client: &mut InspectClient,
    input: R,
    mut output: W,
) -> std::io::Result<()> {
    for line in input.lines() {
        let line = line?;
        if let Some(response) = handle_message(client, &line) {
            writeln!(output, "{response}")?;
            output.flush()?;
        }
    }
    Ok(())
}

fn initialize(message: &Value, id: &str) -> String {
    let version = message
        .get("params")
        .and_then(|params| params.get("protocolVersion"))
        .and_then(Value::string)
        .unwrap_or(DEFAULT_PROTOCOL_VERSION);
    format!(
        "{{\"jsonrpc\":\"2.0\",\"id\":{id},\"result\":{{\"protocolVersion\":{},\"capabilities\":{{\"tools\":{{}}}},\"serverInfo\":{{\"name\":\"kpui_mcp\",\"version\":\"0.1.0\"}}}}}}",
        json::quote(version)
    )
}

fn call_tool(client: &mut InspectClient, message: &Value, id: &str) -> String {
    let params = message.get("params").unwrap_or(&Value::Null);
    let name = match params.get("name").and_then(Value::string) {
        Some(name) => name,
        None => return tool_error(id, "tool name must be a string", None),
    };
    let request = match make_request(name, params.get("arguments")) {
        Ok(request) => request,
        Err(error) => return tool_error(id, &error, None),
    };
    match client.call_json(request) {
        Ok(text) => format!(
            "{{\"jsonrpc\":\"2.0\",\"id\":{id},\"result\":{{\"content\":[{{\"type\":\"text\",\"text\":{}}}],\"isError\":false}}}}",
            json::quote(&text)
        ),
        Err(error) => tool_error(id, &error.to_string(), error.diag_code()),
    }
}

fn tool_error(id: &str, message: &str, code: Option<&str>) -> String {
    let detail = code.map_or_else(|| message.to_owned(), |code| format!("{code}: {message}"));
    format!(
        "{{\"jsonrpc\":\"2.0\",\"id\":{id},\"result\":{{\"content\":[{{\"type\":\"text\",\"text\":{}}}],\"isError\":true}}}}",
        json::quote(&detail)
    )
}

fn rpc_error(id: &str, code: i32, message: &str) -> String {
    format!(
        "{{\"jsonrpc\":\"2.0\",\"id\":{id},\"error\":{{\"code\":{code},\"message\":{}}}}}",
        json::quote(message)
    )
}
