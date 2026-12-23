// @author kongweiguang

//! Loopback-only listener with mandatory token handshake and bounded client concurrency.

use crate::auth::SessionToken;
use crate::json::{self, JsonValue};
use crate::protocol::{
    DiagnosticSummary, DiffResponse, ExplainResponse, FullResetSummary, InspectError, InspectOp,
    InspectRequest, InspectResponse, SnapshotResponse, encode_error, encode_success, read_frame,
    write_frame,
};
use crate::session::{ActionOutcome, InspectState};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::Duration;

/// Maximum number of active authenticated or authenticating command connections.
pub const MAX_PENDING_COMMANDS: usize = 32;
const IO_TIMEOUT: Duration = Duration::from_secs(5);

pub type InspectActionHandler =
    dyn Fn(u64, &str) -> Result<ActionOutcome, InspectError> + Send + Sync;
type ActionCallback = InspectActionHandler;

/// Bound loopback server and its cleanly stoppable accept thread.
pub struct InspectServer {
    addr: SocketAddr,
    token: SessionToken,
    stop: Arc<AtomicBool>,
    listener_thread: Option<JoinHandle<()>>,
}

impl std::fmt::Debug for InspectServer {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("InspectServer")
            .field("addr", &self.addr)
            .field("listener_running", &self.listener_thread.is_some())
            .finish_non_exhaustive()
    }
}

impl InspectServer {
    /// Binds an ephemeral `IPv4` loopback address and starts bounded request workers.
    pub fn bind_loopback(
        token: SessionToken,
        state: Arc<Mutex<InspectState>>,
        handler: Option<Arc<InspectActionHandler>>,
    ) -> Result<Self, InspectError> {
        let listener = TcpListener::bind("127.0.0.1:0").map_err(io_error)?;
        listener.set_nonblocking(true).map_err(io_error)?;
        let addr = listener.local_addr().map_err(io_error)?;
        let server_token = token.clone();
        let stop = Arc::new(AtomicBool::new(false));
        let thread_stop = Arc::clone(&stop);
        let active = Arc::new(AtomicUsize::new(0));
        let action_gate = Arc::new(Mutex::new(()));
        let listener_thread = thread::Builder::new()
            .name("kpui-inspect-listener".to_owned())
            .spawn(move || {
                accept_loop(
                    listener,
                    server_token,
                    state,
                    handler,
                    thread_stop,
                    active,
                    action_gate,
                );
            })
            .map_err(io_error)?;
        Ok(Self {
            addr,
            token,
            stop,
            listener_thread: Some(listener_thread),
        })
    }

    /// Returns the ephemeral loopback socket address.
    #[must_use]
    pub const fn addr(&self) -> SocketAddr {
        self.addr
    }

    /// Returns the session token that the first client frame must present.
    #[must_use]
    pub const fn token(&self) -> &SessionToken {
        &self.token
    }

    /// Requests listener shutdown and joins its accept thread.
    pub fn shutdown(&mut self) {
        self.stop.store(true, Ordering::Release);
        if let Some(listener) = self.listener_thread.take() {
            let _ = listener.join();
        }
    }
}

impl Drop for InspectServer {
    fn drop(&mut self) {
        self.shutdown();
    }
}

fn accept_loop(
    listener: TcpListener,
    token: SessionToken,
    state: Arc<Mutex<InspectState>>,
    handler: Option<Arc<ActionCallback>>,
    stop: Arc<AtomicBool>,
    active: Arc<AtomicUsize>,
    action_gate: Arc<Mutex<()>>,
) {
    while !stop.load(Ordering::Acquire) {
        match listener.accept() {
            Ok((mut stream, _)) => {
                if !reserve_slot(&active) {
                    let _ = configure_stream(&stream);
                    let _ = write_frame(
                        &mut stream,
                        encode_error(&InspectError::QueueFull).as_bytes(),
                    );
                    continue;
                }
                let worker_state = Arc::clone(&state);
                let worker_handler = handler.clone();
                let worker_stop = Arc::clone(&stop);
                let worker_active = Arc::clone(&active);
                let worker_gate = Arc::clone(&action_gate);
                let worker_token = token.clone();
                let spawned = thread::Builder::new()
                    .name("kpui-inspect-client".to_owned())
                    .spawn(move || {
                        serve_connection(
                            &mut stream,
                            &worker_token,
                            &worker_state,
                            worker_handler.as_deref(),
                            &worker_stop,
                            &worker_gate,
                        );
                        worker_active.fetch_sub(1, Ordering::AcqRel);
                    });
                if spawned.is_err() {
                    active.fetch_sub(1, Ordering::AcqRel);
                }
            }
            Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                thread::sleep(Duration::from_millis(10));
            }
            Err(_) => thread::sleep(Duration::from_millis(20)),
        }
    }
}

fn reserve_slot(active: &AtomicUsize) -> bool {
    let mut current = active.load(Ordering::Acquire);
    loop {
        if current >= MAX_PENDING_COMMANDS {
            return false;
        }
        match active.compare_exchange_weak(
            current,
            current + 1,
            Ordering::AcqRel,
            Ordering::Acquire,
        ) {
            Ok(_) => return true,
            Err(actual) => current = actual,
        }
    }
}

fn serve_connection(
    stream: &mut TcpStream,
    token: &SessionToken,
    state: &Arc<Mutex<InspectState>>,
    handler: Option<&ActionCallback>,
    stop: &AtomicBool,
    action_gate: &Mutex<()>,
) {
    if configure_stream(stream).is_err() {
        return;
    }
    let handshake = read_frame(stream).and_then(|payload| authenticate(&payload, token));
    if let Err(error) = handshake {
        let _ = write_frame(stream, encode_error(&error).as_bytes());
        return;
    }
    if write_frame(stream, b"{\"ok\":true,\"wire_version\":1}").is_err() {
        return;
    }
    while !stop.load(Ordering::Acquire) {
        let payload = match read_frame(stream) {
            Ok(payload) => payload,
            Err(InspectError::Timeout | InspectError::Io(_)) => break,
            Err(error) => {
                let _ = write_frame(stream, encode_error(&error).as_bytes());
                break;
            }
        };
        let result = decode_and_execute(&payload, state, handler, action_gate);
        let response = match result {
            Ok(response) => encode_success(&response),
            Err(error) => encode_error(&error),
        };
        if write_frame(stream, response.as_bytes()).is_err() {
            break;
        }
    }
}

fn authenticate(payload: &[u8], expected: &SessionToken) -> Result<(), InspectError> {
    let source = std::str::from_utf8(payload).map_err(|_| InspectError::Unauthorized)?;
    let value = json::parse(source).map_err(|_| InspectError::Unauthorized)?;
    let token = value
        .get("token")
        .and_then(JsonValue::as_str)
        .and_then(SessionToken::from_hex)
        .ok_or(InspectError::Unauthorized)?;
    if token.constant_time_eq(expected) {
        Ok(())
    } else {
        Err(InspectError::Unauthorized)
    }
}

fn decode_and_execute(
    payload: &[u8],
    state: &Arc<Mutex<InspectState>>,
    handler: Option<&ActionCallback>,
    action_gate: &Mutex<()>,
) -> Result<InspectResponse, InspectError> {
    let source = std::str::from_utf8(payload)
        .map_err(|error| InspectError::ProtocolError(error.to_string()))?;
    let request = crate::protocol::decode_request(source)?;
    execute(request, state, handler, action_gate)
}

fn execute(
    request: InspectRequest,
    state: &Arc<Mutex<InspectState>>,
    handler: Option<&ActionCallback>,
    action_gate: &Mutex<()>,
) -> Result<InspectResponse, InspectError> {
    match request.op {
        InspectOp::UiSnapshot => snapshot_response(state),
        InspectOp::UiDiff { since } => diff_response(state, since),
        InspectOp::UiFind { query, role, limit } => find_response(state, query, role, limit),
        InspectOp::UiAct {
            node_id,
            action,
            expected_revision,
        } => execute_action(
            node_id,
            action,
            expected_revision,
            state,
            handler,
            action_gate,
        ),
        InspectOp::UiLint => lint_response(state),
        InspectOp::UiExplain { node_id } => explain_response(state, node_id),
        InspectOp::UiPerf => perf_response(state),
    }
}

fn snapshot_response(state: &Mutex<InspectState>) -> Result<InspectResponse, InspectError> {
    let session = lock_state(state)?;
    let snapshot = session
        .history()
        .current()
        .ok_or_else(|| InspectError::ProtocolError("semantic history is empty".to_owned()))?;
    Ok(InspectResponse::Snapshot(SnapshotResponse {
        revision: snapshot.revision().get(),
        snapshot: snapshot.to_compact_string(),
    }))
}

fn diff_response(state: &Mutex<InspectState>, since: u64) -> Result<InspectResponse, InspectError> {
    let mut session = lock_state(state)?;
    let diff = session
        .history_mut()
        .diff_to_current(kpui_types::Revision(since));
    let response = match diff {
        Ok(diff) => DiffResponse {
            from_revision: diff.from_revision().get(),
            to_revision: diff.to_revision().get(),
            diff: Some(diff.to_compact_string()),
            full_reset_required: None,
        },
        Err(reset) => DiffResponse {
            from_revision: since,
            to_revision: reset.current_rev.get(),
            diff: None,
            full_reset_required: Some(FullResetSummary {
                requested_rev: reset.requested_rev.get(),
                oldest_retained_rev: reset.oldest_retained_rev.get(),
                current_rev: reset.current_rev.get(),
                full_snapshot: reset.full_snapshot,
            }),
        },
    };
    Ok(InspectResponse::Diff(response))
}

fn find_response(
    state: &Mutex<InspectState>,
    query: String,
    role: Option<String>,
    limit: Option<usize>,
) -> Result<InspectResponse, InspectError> {
    let session = lock_state(state)?;
    let query = query.to_lowercase();
    let role = role.map(|item| item.to_lowercase());
    let maximum = limit.unwrap_or(100).min(10_000);
    let nodes = session
        .history()
        .current()
        .into_iter()
        .flat_map(|snapshot| snapshot.nodes())
        .filter(|node| matches_find(node, &query, role.as_deref()))
        .take(maximum)
        .cloned()
        .collect();
    Ok(InspectResponse::Find(nodes))
}

fn matches_find(
    node: &kpui_diagnostics::semantic_dump::SemanticNode,
    query: &str,
    role: Option<&str>,
) -> bool {
    role.is_none_or(|wanted| node.role().as_str() == wanted)
        && (query.is_empty()
            || node.path().to_lowercase().contains(query)
            || node
                .label()
                .is_some_and(|item| item.to_lowercase().contains(query))
            || node
                .text()
                .is_some_and(|item| item.to_lowercase().contains(query))
            || node
                .value()
                .is_some_and(|item| item.to_lowercase().contains(query)))
}

fn lint_response(state: &Mutex<InspectState>) -> Result<InspectResponse, InspectError> {
    Ok(InspectResponse::Lint(
        lock_state(state)?.diagnostics().to_compact_json(),
    ))
}

fn explain_response(
    state: &Mutex<InspectState>,
    node_id: u64,
) -> Result<InspectResponse, InspectError> {
    let session = lock_state(state)?;
    let node = session
        .node(node_id)
        .cloned()
        .ok_or(InspectError::UnknownNode(node_id))?;
    let related_diagnostics = session
        .diagnostics()
        .diagnostics()
        .iter()
        .filter(|item| item.node().raw() == node_id || item.node_path() == node.path())
        .map(|item| DiagnosticSummary {
            code: item.code().as_str().to_owned(),
            severity: item.severity().as_str().to_owned(),
            message: if node.is_sensitive() || item.is_sensitive() {
                "[REDACTED]".to_owned()
            } else {
                item.message().to_owned()
            },
        })
        .collect();
    Ok(InspectResponse::Explain(ExplainResponse {
        node,
        related_diagnostics,
    }))
}

fn perf_response(state: &Mutex<InspectState>) -> Result<InspectResponse, InspectError> {
    Ok(InspectResponse::Perf(lock_state(state)?.perf().clone()))
}

fn execute_action(
    node_id: u64,
    action: String,
    expected_revision: Option<u64>,
    state: &Arc<Mutex<InspectState>>,
    handler: Option<&ActionCallback>,
    action_gate: &Mutex<()>,
) -> Result<InspectResponse, InspectError> {
    let _gate = action_gate
        .lock()
        .map_err(|_| InspectError::Io("action gate was poisoned".to_owned()))?;
    {
        let session = lock_state(state)?;
        let current = session.revision();
        if let Some(expected) = expected_revision.filter(|expected| *expected != current) {
            return Err(InspectError::StaleRevision { expected, current });
        }
        if session.node(node_id).is_none() {
            return Err(InspectError::UnknownNode(node_id));
        }
    }
    let callback = handler
        .ok_or_else(|| InspectError::Unsupported("ui_act handler is not installed".to_owned()))?;
    let mut outcome = callback(node_id, &action)?;
    outcome.revision = lock_state(state)?.revision();
    Ok(InspectResponse::Act(outcome))
}

fn lock_state(
    state: &Mutex<InspectState>,
) -> Result<std::sync::MutexGuard<'_, InspectState>, InspectError> {
    state
        .lock()
        .map_err(|_| InspectError::Io("inspect state mutex was poisoned".to_owned()))
}

fn configure_stream(stream: &TcpStream) -> Result<(), InspectError> {
    stream.set_nonblocking(false).map_err(io_error)?;
    stream
        .set_read_timeout(Some(IO_TIMEOUT))
        .map_err(io_error)?;
    stream.set_write_timeout(Some(IO_TIMEOUT)).map_err(io_error)
}

fn io_error(error: std::io::Error) -> InspectError {
    if matches!(
        error.kind(),
        std::io::ErrorKind::TimedOut | std::io::ErrorKind::WouldBlock
    ) {
        InspectError::Timeout
    } else {
        InspectError::Io(error.to_string())
    }
}
