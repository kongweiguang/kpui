// @author kongweiguang

//! MCP JSON parser and live loopback protocol tests.

use crate::json::{self, Value};
use crate::mcp::handle_message;
use kpui_inspect::{
    ActionOutcome, InspectClient, InspectServer, InspectState, NodeId, PerfSnapshot, Rect,
    Revision, SemanticFlags, SemanticNode, SemanticRole, SemanticSnapshot, SessionToken,
};
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

type LiveEndpoint = (InspectServer, Arc<Mutex<InspectState>>);

fn live_endpoint() -> Result<LiveEndpoint, Box<dyn std::error::Error>> {
    let node = SemanticNode::new(
        NodeId::from_raw((1_u64 << 32) | 4),
        NodeId::INVALID,
        0,
        SemanticRole::Button,
        "root/button",
        Rect::from_xywh(0.0, 0.0, 20.0, 20.0),
    )
    .with_label("Increment");
    let sensitive = SemanticNode::new(
        NodeId::from_raw((1_u64 << 32) | 5),
        NodeId::INVALID,
        1,
        SemanticRole::Textbox,
        "root/password",
        Rect::from_xywh(0.0, 24.0, 40.0, 20.0),
    )
    .with_value("mcp-secret")
    .with_flags(SemanticFlags::SENSITIVE);
    let state = Arc::new(Mutex::new(InspectState::new(
        SemanticSnapshot::new(Revision(1), vec![node, sensitive]),
        kpui_diagnostics::DiagnosticReport::new(),
        PerfSnapshot::new(2, 1, 1, 0, 2, 1.0),
    )));
    let token = SessionToken::generate();
    let handler: Arc<kpui_inspect::InspectActionHandler> =
        Arc::new(|_, _| Ok(ActionOutcome::accepted("dispatched")));
    let server = InspectServer::bind_loopback(token, Arc::clone(&state), Some(handler))?;
    Ok((server, state))
}

fn tool_message(id: u64, name: &str, arguments: &str) -> String {
    format!(
        "{{\"jsonrpc\":\"2.0\",\"id\":{id},\"method\":\"tools/call\",\"params\":{{\"name\":{},\"arguments\":{arguments}}}}}",
        json::quote(name)
    )
}

/// Round-trips quotes, slashes, controls, BMP text, and a surrogate-pair Unicode scalar.
#[test]
fn json_parser_and_formatter_round_trip_full_string_escapes() {
    let source = r#"{"text":"quote=\" slash=\\ line=\n return=\r tab=\t unicode=\u4e2d rocket=\ud83d\ude80","items":[1,true,null]}"#;
    let parsed = match json::parse(source) {
        Ok(value) => value,
        Err(error) => panic!("JSON parse failed: {error}"),
    };
    let round_trip = json::stringify(&parsed);
    let reparsed = match json::parse(&round_trip) {
        Ok(value) => value,
        Err(error) => panic!("JSON reparse failed: {error}"),
    };
    assert_eq!(parsed, reparsed);
    assert_eq!(
        parsed.get("text").and_then(Value::string),
        Some("quote=\" slash=\\ line=\n return=\r tab=\t unicode=中 rocket=🚀")
    );
}

/// Checks MCP initialization metadata and all seven tool declarations.
#[test]
fn initialize_and_tools_list_publish_the_complete_contract()
-> Result<(), Box<dyn std::error::Error>> {
    let (server, _) = live_endpoint()?;
    let mut client = InspectClient::connect(server.addr(), server.token())?;
    let initialized = handle_message(&mut client, r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-03-26"}}"#).ok_or("initialize response missing")?;
    assert!(initialized.contains("\"protocolVersion\":\"2025-03-26\""));
    assert!(initialized.contains("\"name\":\"kpui_mcp\""));
    let listed = handle_message(
        &mut client,
        r#"{"jsonrpc":"2.0","id":2,"method":"tools/list"}"#,
    )
    .ok_or("tools/list response missing")?;
    let value = json::parse(&listed)?;
    let tools = value.get("result").and_then(|result| result.get("tools"));
    assert!(matches!(tools, Some(Value::Array(entries)) if entries.len() == 7));
    for name in [
        "ui_snapshot",
        "ui_diff",
        "ui_find",
        "ui_act",
        "ui_lint",
        "ui_explain",
        "ui_perf",
    ] {
        assert!(listed.contains(&format!("\"name\":\"{name}\"")));
    }
    assert!(
        handle_message(
            &mut client,
            r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#
        )
        .is_none()
    );
    Ok(())
}

/// Routes each MCP tool through a live authenticated inspect server.
#[test]
fn tools_call_dispatches_all_seven_live_operations() -> Result<(), Box<dyn std::error::Error>> {
    let (server, _) = live_endpoint()?;
    let mut client = InspectClient::connect(server.addr(), server.token())?;
    let calls = [
        tool_message(1, "ui_snapshot", "{}"),
        tool_message(2, "ui_diff", "{\"since\":1}"),
        tool_message(3, "ui_find", "{\"query\":\"increment\",\"limit\":2}"),
        tool_message(
            4,
            "ui_act",
            "{\"node_id\":4294967300,\"action\":\"click\",\"expected_revision\":1}",
        ),
        tool_message(5, "ui_lint", "{}"),
        tool_message(6, "ui_explain", "{\"node_id\":4294967300}"),
        tool_message(7, "ui_perf", "{}"),
    ];
    for (index, call) in calls.iter().enumerate() {
        let response = handle_message(&mut client, call).ok_or("tool call response missing")?;
        assert!(
            response.contains("\"isError\":false"),
            "tool index {index}: {response}"
        );
        assert!(response.contains("\"type\":\"text\""));
    }
    Ok(())
}

/// Exercises a real loopback snapshot at the 10,000-node target within the 1 MiB frame cap.
#[test]
fn live_ten_thousand_node_snapshot_diff_and_perf_fit_the_transport()
-> Result<(), Box<dyn std::error::Error>> {
    let mut nodes = Vec::with_capacity(10_000);
    for index in 1..=10_000_u64 {
        let secret = index == 10_000;
        let role = if secret {
            SemanticRole::Password
        } else {
            SemanticRole::Generic
        };
        let mut node = SemanticNode::new(
            NodeId::from_raw((1_u64 << 32) | index),
            NodeId::INVALID,
            u32::try_from(index - 1)?,
            role,
            if secret {
                "root/secret_marker".to_owned()
            } else {
                format!("root/node_{index}")
            },
            Rect::from_xywh(0.0, index as f32, 24.0, 1.0),
        );
        if secret {
            node = node
                .with_text("ten-thousand-private-value")
                .with_value("ten-thousand-private-value")
                .with_flags(SemanticFlags::SENSITIVE);
        }
        nodes.push(node);
    }
    let second_revision = nodes.clone();
    let state = Arc::new(Mutex::new(InspectState::new(
        SemanticSnapshot::new(Revision(1), nodes),
        kpui_diagnostics::DiagnosticReport::new(),
        PerfSnapshot::new(10_000, 250, 1, 0, 10_000, 1.25),
    )));
    let server = InspectServer::bind_loopback(SessionToken::generate(), Arc::clone(&state), None)?;
    let mut client = InspectClient::connect(server.addr(), server.token())?;
    let snapshot = client.snapshot()?;
    assert!(snapshot.snapshot.starts_with("@1"));
    assert!(snapshot.snapshot.len() < kpui_inspect::MAX_INSPECT_FRAME_BYTES as usize);
    assert!(snapshot.snapshot.contains("[REDACTED]"));
    assert!(!snapshot.snapshot.contains("ten-thousand-private-value"));
    let secret = client.find("secret_marker", Some("password".to_owned()), Some(1))?;
    assert_eq!(secret.len(), 1);
    assert_eq!(secret[0].value(), Some("[REDACTED]"));

    let mut next = second_revision;
    next[0] = SemanticNode::new(
        next[0].id(),
        NodeId::INVALID,
        0,
        SemanticRole::Generic,
        "root/node_changed",
        Rect::from_xywh(0.0, 1.0, 24.0, 1.0),
    );
    state
        .lock()
        .map_err(|_| "inspect state mutex was poisoned")?
        .push_snapshot(SemanticSnapshot::new(Revision(2), next));
    let diff = client.diff(1)?;
    assert_eq!(
        diff.diff
            .as_deref()
            .map(|text| text.split('\n').next().unwrap_or_default()),
        Some("@1->2")
    );
    let perf = client.perf()?;
    assert_eq!((perf.slots, perf.scopes), (10_000, 250));
    Ok(())
}

/// Preserves KUI019 when optimistic action validation rejects a stale revision.
#[test]
fn tools_call_propagates_stale_revision_code() -> Result<(), Box<dyn std::error::Error>> {
    let (server, _) = live_endpoint()?;
    let mut client = InspectClient::connect(server.addr(), server.token())?;
    let response = handle_message(
        &mut client,
        &tool_message(
            8,
            "ui_act",
            "{\"node_id\":4294967300,\"action\":\"click\",\"expected_revision\":0}",
        ),
    )
    .ok_or("tool call response missing")?;
    assert!(response.contains("\"isError\":true"));
    assert!(response.contains("KUI019"));
    Ok(())
}

/// Verifies the stdio loop emits one line for requests and none for notifications.
#[test]
fn stdio_loop_is_line_delimited_and_flushable() -> Result<(), Box<dyn std::error::Error>> {
    let (server, _) = live_endpoint()?;
    let mut client = InspectClient::connect(server.addr(), server.token())?;
    let input = std::io::Cursor::new(b"{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"tools/list\"}\n{\"jsonrpc\":\"2.0\",\"method\":\"notifications/initialized\"}\n".to_vec());
    let mut output = Vec::new();
    crate::mcp::serve_stdio(&mut client, input, &mut output)?;
    let lines = std::str::from_utf8(&output)?.lines().count();
    assert_eq!(lines, 1);
    let mut object = BTreeMap::new();
    object.insert("text".to_owned(), Value::String("é🚀".to_owned()));
    assert!(json::stringify(&Value::Object(object)).contains("é🚀"));
    Ok(())
}
