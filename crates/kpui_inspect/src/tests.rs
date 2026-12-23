// @author kongweiguang

//! Authentication, frame bounds, redaction, revision, and loopback server regression tests.

use crate::{
    ActionOutcome, InspectClient, InspectDiscovery, InspectError, InspectRequest, InspectResponse,
    InspectServer, InspectState, PerfSnapshot, SessionToken, decode_envelope, read_frame,
    response_json, write_frame,
};
use kpui_diagnostics::semantic_dump::{
    SemanticFlags, SemanticNode, SemanticRole, SemanticSnapshot,
};
use kpui_types::{NodeId, Rect, Revision};
use std::io::Cursor;
use std::net::TcpStream;
use std::sync::{Arc, Mutex};
use std::time::Duration;

fn fixture_node() -> SemanticNode {
    SemanticNode::new(
        NodeId::from_raw((1_u64 << 32) | 7),
        NodeId::INVALID,
        0,
        SemanticRole::Password,
        "root/secret",
        Rect::from_xywh(1.0, 2.0, 30.0, 12.0),
    )
    .with_label("credential-value")
    .with_text("private-text")
    .with_value("private-value")
    .with_flags(SemanticFlags::SENSITIVE)
}

fn fixture_state(revisions: u64) -> Arc<Mutex<InspectState>> {
    let first = SemanticSnapshot::new(Revision(1), vec![fixture_node()]);
    let mut state = InspectState::new(
        first,
        kpui_diagnostics::DiagnosticReport::new(),
        PerfSnapshot {
            slots: 1,
            scopes: 1,
            frame_index: 1,
            scale_factor: 1.0,
            ..PerfSnapshot::default()
        },
    );
    for revision in 2..=revisions {
        state.push_snapshot(SemanticSnapshot::new(
            Revision(revision),
            vec![fixture_node()],
        ));
    }
    Arc::new(Mutex::new(state))
}

fn start_server(
    handler: Option<Arc<crate::InspectActionHandler>>,
) -> (InspectServer, Arc<Mutex<InspectState>>) {
    let token = SessionToken::generate();
    let state = fixture_state(1);
    let server = match InspectServer::bind_loopback(token, Arc::clone(&state), handler) {
        Ok(server) => server,
        Err(error) => panic!("loopback server failed to bind: {error}"),
    };
    (server, state)
}

/// Checks independent token draws, exact hex transport, and full-width equality behavior.
#[test]
fn token_encoding_generation_and_equality() {
    let first = SessionToken::generate();
    let second = SessionToken::generate();
    assert_eq!(first.to_hex().len(), 64);
    assert!(
        first
            .to_hex()
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
    );
    assert!(first.constant_time_eq(&first));
    assert!(!first.constant_time_eq(&second));
    assert_eq!(SessionToken::from_hex(&first.to_hex()), Some(first));
    assert!(SessionToken::from_hex("0").is_none());
    assert!(SessionToken::from_hex(&format!("{}x", second.to_hex()[..63].to_owned())).is_none());
}

/// Confirms invalid lengths fail after the four-byte header and before a payload read.
#[test]
fn frame_codec_rejects_zero_and_oversize_headers_without_payload_bytes() {
    let max = crate::MAX_INSPECT_FRAME_BYTES;
    let mut zero = Cursor::new(0_u32.to_le_bytes());
    assert_eq!(
        read_frame(&mut zero),
        Err(InspectError::FrameTooLarge { len: 0, max })
    );
    let mut oversized = Cursor::new((max + 1).to_le_bytes());
    assert_eq!(
        read_frame(&mut oversized),
        Err(InspectError::FrameTooLarge { len: max + 1, max })
    );
    let mut encoded = Vec::new();
    assert!(write_frame(&mut encoded, b"hello").is_ok());
    assert_eq!(read_frame(&mut Cursor::new(encoded)), Ok(b"hello".to_vec()));
}

/// Verifies that malformed and incorrect first-frame credentials are rejected immediately.
#[test]
fn loopback_rejects_missing_and_wrong_tokens() -> Result<(), Box<dyn std::error::Error>> {
    let (server, _) = start_server(None);
    let wrong = InspectClient::connect(server.addr(), &SessionToken::generate());
    assert!(matches!(wrong, Err(InspectError::Unauthorized)));

    let mut stream = TcpStream::connect(server.addr())?;
    stream.set_read_timeout(Some(Duration::from_secs(2)))?;
    write_frame(&mut stream, b"{}")?;
    let payload = read_frame(&mut stream)?;
    let source = std::str::from_utf8(&payload)?;
    assert!(matches!(
        decode_envelope(source),
        Err(InspectError::Unauthorized)
    ));
    Ok(())
}

/// Verifies snapshot, find, explain, and compact JSON never expose flagged node fields.
#[test]
fn sensitive_fields_are_redacted_on_all_node_surfaces() -> Result<(), Box<dyn std::error::Error>> {
    let (server, _) = start_server(None);
    let mut client = InspectClient::connect(server.addr(), server.token())
        .map_err(|error| format!("client connect failed: {error}"))?;
    let snapshot = client
        .snapshot()
        .map_err(|error| format!("snapshot failed: {error}"))?;
    assert!(snapshot.snapshot.contains("[REDACTED]"));
    assert!(
        !snapshot.snapshot.contains("private-text")
            && !snapshot.snapshot.contains("credential-value")
    );
    let encoded = response_json(&InspectResponse::Snapshot(snapshot));
    assert!(!encoded.contains("private-text") && !encoded.contains("credential-value"));
    let found = client.find("redacted", Some("password".to_owned()), Some(4))?;
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].text(), Some("[REDACTED]"));
    assert_eq!(found[0].value(), Some("[REDACTED]"));
    assert_eq!(found[0].label(), Some("[REDACTED]"));
    let explanation = client.explain(found[0].id().raw())?;
    assert_eq!(explanation.node.value(), Some("[REDACTED]"));
    Ok(())
}

/// Ensures stale action revisions return the canonical KUI019 code and full history resets.
#[test]
fn stale_action_and_expired_revision_return_structured_codes()
-> Result<(), Box<dyn std::error::Error>> {
    let (server, state) = start_server(None);
    {
        let mut session = state.lock().map_err(|_| "state lock poisoned")?;
        for revision in 2..=80 {
            session.push_snapshot(SemanticSnapshot::new(
                Revision(revision),
                vec![fixture_node()],
            ));
        }
    }
    let mut client = InspectClient::connect(server.addr(), server.token())?;
    let node_id = fixture_node().id().raw();
    let error = client.act(node_id, "click", Some(79)).err();
    assert!(
        matches!(
            &error,
            Some(InspectError::StaleRevision {
                expected: 79,
                current: 80
            })
        ),
        "unexpected stale error: {error:?}"
    );
    assert_eq!(error.and_then(|item| item.diag_code()), Some("KUI019"));
    let diff = client.diff(5)?;
    assert!(diff.full_reset_required.is_some());
    assert_eq!(
        diff.full_reset_required.map(|reset| reset.current_rev),
        Some(80)
    );
    Ok(())
}

/// Keeps the 32-client queue boundary observable as a typed `QueueFull` response.
#[test]
fn loopback_caps_pending_client_commands() -> Result<(), Box<dyn std::error::Error>> {
    let (server, _) = start_server(None);
    let mut clients = Vec::new();
    for _ in 0..crate::MAX_PENDING_COMMANDS {
        clients.push(InspectClient::connect(server.addr(), server.token())?);
    }
    let mut extra = TcpStream::connect(server.addr())?;
    extra.set_read_timeout(Some(Duration::from_secs(2)))?;
    let response = read_frame(&mut extra)?;
    let source = std::str::from_utf8(&response)?;
    assert!(
        matches!(decode_envelope(source), Err(InspectError::QueueFull)),
        "unexpected queue response: {source}"
    );
    drop(clients);
    Ok(())
}

/// Exercises discovery JSON and typed request construction through one authenticated client.
#[test]
fn discovery_line_and_live_operation_dispatch() -> Result<(), Box<dyn std::error::Error>> {
    let (server, _) = start_server(Some(Arc::new(|_, _| Ok(ActionOutcome::accepted("done")))));
    let discovery = InspectDiscovery {
        addr: server.addr(),
        token: server.token().clone(),
    };
    assert_eq!(
        InspectDiscovery::from_json_line(&discovery.to_json_line()),
        Some(discovery.clone())
    );
    let mut client = InspectClient::connect(discovery.addr, &discovery.token)?;
    let result = client.request(InspectRequest::perf())?;
    assert!(matches!(result, InspectResponse::Perf(_)));
    let snapshot = client.snapshot()?;
    let nodes = client.find("", None, Some(1))?;
    let action = client.act(nodes[0].id().raw(), "click", Some(snapshot.revision))?;
    assert!(action.accepted);
    Ok(())
}
