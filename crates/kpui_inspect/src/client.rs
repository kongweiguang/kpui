// @author kongweiguang

//! Authenticated synchronous client and one-line process discovery exchange.

use crate::auth::SessionToken;
use crate::json::{self, JsonValue};
use crate::protocol::{
    DiffResponse, ExplainResponse, InspectError, InspectRequest, InspectResponse, SnapshotResponse,
    decode_envelope, encode_request, read_frame, response_json, write_frame,
};
use crate::session::PerfSnapshot;
use kpui_diagnostics::semantic_dump::SemanticNode;
use std::io::Write;
use std::net::{SocketAddr, TcpStream};
use std::time::Duration;

const IO_TIMEOUT: Duration = Duration::from_secs(5);

/// Connected client that authenticates once and sends multiple framed requests.
pub struct InspectClient {
    stream: TcpStream,
}

impl std::fmt::Debug for InspectClient {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("InspectClient")
            .field("peer", &self.stream.peer_addr())
            .finish()
    }
}

impl InspectClient {
    /// Connects to a local or remote socket and completes the mandatory first-frame handshake.
    pub fn connect(addr: SocketAddr, token: &SessionToken) -> Result<Self, InspectError> {
        let mut stream = TcpStream::connect(addr).map_err(io_error)?;
        stream
            .set_read_timeout(Some(IO_TIMEOUT))
            .map_err(io_error)?;
        stream
            .set_write_timeout(Some(IO_TIMEOUT))
            .map_err(io_error)?;
        let handshake = format!("{{\"token\":{}}}", json::quote(&token.to_hex()));
        write_frame(&mut stream, handshake.as_bytes())?;
        let response = read_frame(&mut stream)?;
        let value = json::parse(
            std::str::from_utf8(&response)
                .map_err(|error| InspectError::ProtocolError(error.to_string()))?,
        )
        .map_err(InspectError::ProtocolError)?;
        if value.get("ok").and_then(JsonValue::as_bool) != Some(true) {
            return Err(decode_envelope(
                std::str::from_utf8(&response)
                    .map_err(|error| InspectError::ProtocolError(error.to_string()))?,
            )
            .err()
            .unwrap_or(InspectError::Unauthorized));
        }
        Ok(Self { stream })
    }

    /// Sends one typed request and returns its operation-specific response.
    pub fn request(&mut self, request: InspectRequest) -> Result<InspectResponse, InspectError> {
        write_frame(&mut self.stream, encode_request(&request).as_bytes())?;
        let payload = read_frame(&mut self.stream)?;
        let source = std::str::from_utf8(&payload)
            .map_err(|error| InspectError::ProtocolError(error.to_string()))?;
        decode_envelope(source)
    }

    /// Sends a raw frame byte sequence without adding a header, for malformed-frame probes.
    pub fn send_raw_frame(&mut self, bytes: &[u8]) -> Result<Vec<u8>, InspectError> {
        self.stream.write_all(bytes).map_err(io_error)?;
        read_frame(&mut self.stream)
    }

    /// Requests the current compact, redacted semantic tree.
    pub fn snapshot(&mut self) -> Result<SnapshotResponse, InspectError> {
        match self.request(InspectRequest::snapshot())? {
            InspectResponse::Snapshot(response) => Ok(response),
            _ => Err(InspectError::ProtocolError(
                "server returned the wrong response type".to_owned(),
            )),
        }
    }

    /// Requests a diff from one retained semantic revision.
    pub fn diff(&mut self, since: u64) -> Result<DiffResponse, InspectError> {
        match self.request(InspectRequest::diff(since))? {
            InspectResponse::Diff(response) => Ok(response),
            _ => Err(InspectError::ProtocolError(
                "server returned the wrong response type".to_owned(),
            )),
        }
    }

    /// Searches current redacted nodes by text, path, label, and optional role.
    pub fn find(
        &mut self,
        query: impl Into<String>,
        role: Option<String>,
        limit: Option<usize>,
    ) -> Result<Vec<SemanticNode>, InspectError> {
        match self.request(InspectRequest::find(query, role, limit))? {
            InspectResponse::Find(nodes) => Ok(nodes),
            _ => Err(InspectError::ProtocolError(
                "server returned the wrong response type".to_owned(),
            )),
        }
    }

    /// Dispatches one action with optional optimistic revision validation.
    pub fn act(
        &mut self,
        node_id: u64,
        action: impl Into<String>,
        expected_revision: Option<u64>,
    ) -> Result<crate::ActionOutcome, InspectError> {
        match self.request(InspectRequest::act(node_id, action, expected_revision))? {
            InspectResponse::Act(outcome) => Ok(outcome),
            _ => Err(InspectError::ProtocolError(
                "server returned the wrong response type".to_owned(),
            )),
        }
    }

    /// Requests the current structured diagnostic report JSON.
    pub fn lint(&mut self) -> Result<String, InspectError> {
        match self.request(InspectRequest::lint())? {
            InspectResponse::Lint(report) => Ok(report),
            _ => Err(InspectError::ProtocolError(
                "server returned the wrong response type".to_owned(),
            )),
        }
    }

    /// Requests metadata and related diagnostics for a live semantic node.
    pub fn explain(&mut self, node_id: u64) -> Result<ExplainResponse, InspectError> {
        match self.request(InspectRequest::explain(node_id))? {
            InspectResponse::Explain(response) => Ok(response),
            _ => Err(InspectError::ProtocolError(
                "server returned the wrong response type".to_owned(),
            )),
        }
    }

    /// Requests current runtime performance counters.
    pub fn perf(&mut self) -> Result<PerfSnapshot, InspectError> {
        match self.request(InspectRequest::perf())? {
            InspectResponse::Perf(response) => Ok(response),
            _ => Err(InspectError::ProtocolError(
                "server returned the wrong response type".to_owned(),
            )),
        }
    }

    /// Returns the typed result JSON used as MCP text content.
    pub fn call_json(&mut self, request: InspectRequest) -> Result<String, InspectError> {
        self.request(request)
            .map(|response| response_json(&response))
    }
}

/// Discovery information written by the host and consumed by the MCP sidecar.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InspectDiscovery {
    pub addr: SocketAddr,
    pub token: SessionToken,
}

impl InspectDiscovery {
    /// Encodes one discovery record as a single JSON line without embedded line breaks.
    #[must_use]
    pub fn to_json_line(&self) -> String {
        format!(
            "{{\"addr\":{},\"token\":{}}}",
            json::quote(&self.addr.to_string()),
            json::quote(&self.token.to_hex())
        )
    }

    /// Parses one complete discovery JSON line and validates both socket and token fields.
    #[must_use]
    pub fn from_json_line(source: &str) -> Option<Self> {
        let value = json::parse(source).ok()?;
        let addr = value.get("addr")?.as_str()?.parse().ok()?;
        let token = SessionToken::from_hex(value.get("token")?.as_str()?)?;
        Some(Self { addr, token })
    }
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
