// @author kongweiguang

//! Bounded length-prefixed transport and typed JSON request messages.

use crate::json::{self, JsonValue};
use kpui_diagnostics::DiagCode;
use std::io::{Read, Write};

mod wire;
pub use wire::{decode_envelope, encode_error, encode_success, response_json};

use crate::MAX_INSPECT_FRAME_BYTES;

/// Stable failures returned by framing, validation, and command execution.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum InspectError {
    Unauthorized,
    FrameTooLarge { len: u32, max: u32 },
    QueueFull,
    StaleRevision { expected: u64, current: u64 },
    UnknownNode(u64),
    Timeout,
    Io(String),
    ProtocolError(String),
    Unsupported(String),
}

impl InspectError {
    /// Returns the associated diagnostic code for revision drift.
    #[must_use]
    pub const fn diag_code(&self) -> Option<&'static str> {
        match self {
            Self::StaleRevision { .. } => Some(DiagCode::MissingDependencyDeclaration.as_str()),
            _ => None,
        }
    }
}

impl std::fmt::Display for InspectError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Unauthorized => formatter.write_str("unauthorized"),
            Self::FrameTooLarge { len, max } => {
                write!(formatter, "frame length {len} is outside 1..={max}")
            }
            Self::QueueFull => formatter.write_str("pending command queue is full"),
            Self::StaleRevision { expected, current } => write!(
                formatter,
                "stale revision {expected}; current revision is {current}"
            ),
            Self::UnknownNode(id) => write!(formatter, "unknown node {id}"),
            Self::Timeout => formatter.write_str("inspect request timed out"),
            Self::Io(message) => write!(formatter, "I/O error: {message}"),
            Self::ProtocolError(message) => write!(formatter, "protocol error: {message}"),
            Self::Unsupported(message) => write!(formatter, "unsupported operation: {message}"),
        }
    }
}

impl std::error::Error for InspectError {}

/// One of the seven supported inspection operations.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum InspectOp {
    UiSnapshot,
    UiDiff {
        since: u64,
    },
    UiFind {
        query: String,
        role: Option<String>,
        limit: Option<usize>,
    },
    UiAct {
        node_id: u64,
        action: String,
        expected_revision: Option<u64>,
    },
    UiLint,
    UiExplain {
        node_id: u64,
    },
    UiPerf,
}

/// Typed command envelope for the inspection wire protocol.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InspectRequest {
    pub op: InspectOp,
}

impl InspectRequest {
    /// Creates a semantic snapshot request.
    #[must_use]
    pub const fn snapshot() -> Self {
        Self {
            op: InspectOp::UiSnapshot,
        }
    }
    /// Creates an incremental diff request from a semantic revision.
    #[must_use]
    pub const fn diff(since: u64) -> Self {
        Self {
            op: InspectOp::UiDiff { since },
        }
    }
    /// Creates a text and optional role search request.
    #[must_use]
    pub fn find(query: impl Into<String>, role: Option<String>, limit: Option<usize>) -> Self {
        Self {
            op: InspectOp::UiFind {
                query: query.into(),
                role,
                limit,
            },
        }
    }
    /// Creates an action request with optional optimistic revision validation.
    #[must_use]
    pub fn act(node_id: u64, action: impl Into<String>, expected_revision: Option<u64>) -> Self {
        Self {
            op: InspectOp::UiAct {
                node_id,
                action: action.into(),
                expected_revision,
            },
        }
    }
    /// Creates a diagnostics report request.
    #[must_use]
    pub const fn lint() -> Self {
        Self {
            op: InspectOp::UiLint,
        }
    }
    /// Creates a metadata request for one live semantic node.
    #[must_use]
    pub const fn explain(node_id: u64) -> Self {
        Self {
            op: InspectOp::UiExplain { node_id },
        }
    }
    /// Creates a performance counter request.
    #[must_use]
    pub const fn perf() -> Self {
        Self {
            op: InspectOp::UiPerf,
        }
    }
}

/// Small safe diagnostic projection returned with one explained node.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DiagnosticSummary {
    pub code: String,
    pub severity: String,
    pub message: String,
}

/// Complete semantic snapshot response with compact text and redacted nodes.
#[derive(Clone, Debug, PartialEq)]
pub struct SnapshotResponse {
    pub revision: u64,
    pub snapshot: String,
}

/// Diff response, including a structured full reset when the requested revision expired.
#[derive(Clone, Debug, PartialEq)]
pub struct DiffResponse {
    pub from_revision: u64,
    pub to_revision: u64,
    pub diff: Option<String>,
    pub full_reset_required: Option<FullResetSummary>,
}

/// Structured semantic reset metadata for clients that lost the ring window.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FullResetSummary {
    pub requested_rev: u64,
    pub oldest_retained_rev: u64,
    pub current_rev: u64,
    pub full_snapshot: String,
}

/// Metadata and matching diagnostics returned for one semantic node.
#[derive(Clone, Debug, PartialEq)]
pub struct ExplainResponse {
    pub node: kpui_diagnostics::semantic_dump::SemanticNode,
    pub related_diagnostics: Vec<DiagnosticSummary>,
}

/// Typed operation result returned by the inspect server.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub enum InspectResponse {
    Snapshot(SnapshotResponse),
    Diff(DiffResponse),
    Find(Vec<kpui_diagnostics::semantic_dump::SemanticNode>),
    Act(crate::ActionOutcome),
    Lint(String),
    Explain(ExplainResponse),
    Perf(crate::PerfSnapshot),
}

/// Writes one `[u32 little-endian length][payload]` frame after checking its size.
pub fn write_frame(writer: &mut impl Write, payload: &[u8]) -> Result<(), InspectError> {
    let len = u32::try_from(payload.len()).unwrap_or(u32::MAX);
    if len == 0 || len > MAX_INSPECT_FRAME_BYTES {
        return Err(InspectError::FrameTooLarge {
            len,
            max: MAX_INSPECT_FRAME_BYTES,
        });
    }
    writer.write_all(&len.to_le_bytes()).map_err(io_error)?;
    writer.write_all(payload).map_err(io_error)
}

/// Reads and validates a frame header before allocating its payload buffer.
pub fn read_frame(reader: &mut impl Read) -> Result<Vec<u8>, InspectError> {
    let mut header = [0_u8; 4];
    reader.read_exact(&mut header).map_err(io_error)?;
    let len = u32::from_le_bytes(header);
    if len == 0 || len > MAX_INSPECT_FRAME_BYTES {
        return Err(InspectError::FrameTooLarge {
            len,
            max: MAX_INSPECT_FRAME_BYTES,
        });
    }
    let mut payload = vec![0_u8; len as usize];
    reader.read_exact(&mut payload).map_err(io_error)?;
    Ok(payload)
}

/// Encodes one typed request as a JSON payload.
#[must_use]
pub fn encode_request(request: &InspectRequest) -> String {
    match &request.op {
        InspectOp::UiSnapshot => "{\"op\":\"ui_snapshot\"}".to_owned(),
        InspectOp::UiDiff { since } => format!("{{\"op\":\"ui_diff\",\"since\":{since}}}"),
        InspectOp::UiFind { query, role, limit } => format!(
            "{{\"op\":\"ui_find\",\"query\":{},\"role\":{},\"limit\":{}}}",
            json::quote(query),
            optional_string_json(role.as_deref()),
            optional_number_json(*limit)
        ),
        InspectOp::UiAct {
            node_id,
            action,
            expected_revision,
        } => format!(
            "{{\"op\":\"ui_act\",\"node_id\":{node_id},\"action\":{},\"expected_revision\":{}}}",
            json::quote(action),
            optional_number_json(*expected_revision)
        ),
        InspectOp::UiLint => "{\"op\":\"ui_lint\"}".to_owned(),
        InspectOp::UiExplain { node_id } => {
            format!("{{\"op\":\"ui_explain\",\"node_id\":{node_id}}}")
        }
        InspectOp::UiPerf => "{\"op\":\"ui_perf\"}".to_owned(),
    }
}

/// Decodes one complete JSON request and rejects missing or mistyped fields.
pub fn decode_request(source: &str) -> Result<InspectRequest, InspectError> {
    let value = json::parse(source).map_err(InspectError::ProtocolError)?;
    let op = required_string(&value, "op")?;
    match op {
        "ui_snapshot" => Ok(InspectRequest::snapshot()),
        "ui_diff" => Ok(InspectRequest::diff(required_u64(&value, "since")?)),
        "ui_find" => Ok(InspectRequest::find(
            required_string(&value, "query")?,
            optional_string(&value, "role")?,
            optional_usize(&value, "limit")?,
        )),
        "ui_act" => Ok(InspectRequest::act(
            required_u64(&value, "node_id")?,
            required_string(&value, "action")?,
            optional_u64(&value, "expected_revision")?,
        )),
        "ui_lint" => Ok(InspectRequest::lint()),
        "ui_explain" => Ok(InspectRequest::explain(required_u64(&value, "node_id")?)),
        "ui_perf" => Ok(InspectRequest::perf()),
        "shutdown" => Err(InspectError::Unsupported(
            "shutdown is a host stdin command".to_owned(),
        )),
        other => Err(InspectError::Unsupported(other.to_owned())),
    }
}

/// Recognizes the explicit stdin shutdown control without adding an eighth tool operation.
#[must_use]
pub fn is_shutdown_command(source: &str) -> bool {
    json::parse(source)
        .is_ok_and(|value| value.get("op").and_then(JsonValue::as_str) == Some("shutdown"))
}

fn required_string<'a>(value: &'a JsonValue, key: &str) -> Result<&'a str, InspectError> {
    value
        .get(key)
        .and_then(JsonValue::as_str)
        .ok_or_else(|| InspectError::ProtocolError(format!("field {key} must be a string")))
}

fn required_u64(value: &JsonValue, key: &str) -> Result<u64, InspectError> {
    value.get(key).and_then(JsonValue::as_u64).ok_or_else(|| {
        InspectError::ProtocolError(format!("field {key} must be an unsigned integer"))
    })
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

fn optional_u64(value: &JsonValue, key: &str) -> Result<Option<u64>, InspectError> {
    match value.get(key) {
        None | Some(JsonValue::Null) => Ok(None),
        Some(JsonValue::Number(_)) => required_u64(value, key).map(Some),
        _ => Err(InspectError::ProtocolError(format!(
            "field {key} must be an unsigned integer or null"
        ))),
    }
}

fn optional_usize(value: &JsonValue, key: &str) -> Result<Option<usize>, InspectError> {
    match value.get(key) {
        None | Some(JsonValue::Null) => Ok(None),
        Some(JsonValue::Number(_)) => value
            .get(key)
            .and_then(JsonValue::as_usize)
            .map(Some)
            .ok_or_else(|| InspectError::ProtocolError(format!("field {key} exceeds usize"))),
        _ => Err(InspectError::ProtocolError(format!(
            "field {key} must be an unsigned integer or null"
        ))),
    }
}

fn optional_string_json(value: Option<&str>) -> String {
    value.map_or_else(|| "null".to_owned(), json::quote)
}

fn optional_number_json(value: Option<impl ToString>) -> String {
    value.map_or_else(|| "null".to_owned(), |number| number.to_string())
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
