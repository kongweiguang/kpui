// @author kongweiguang

//! Safe local inspection protocol with bounded frames, semantic redaction, and loopback auth.

#![deny(unsafe_code)]

mod auth;
mod client;
mod json;
mod protocol;
mod server;
mod session;

pub use auth::SessionToken;
pub use client::{InspectClient, InspectDiscovery};
pub use kpui_diagnostics::semantic_dump::{
    FullResetRequired, MAX_RETAINED_SEMANTIC_REVISIONS, SemanticChange, SemanticDiff,
    SemanticFlags, SemanticHistory, SemanticNode, SemanticRole, SemanticSnapshot,
};
pub use kpui_types::{NodeId, Rect, Revision};
pub use protocol::{
    DiagnosticSummary, DiffResponse, ExplainResponse, FullResetSummary, InspectError, InspectOp,
    InspectRequest, InspectResponse, SnapshotResponse, decode_envelope, decode_request,
    encode_error, encode_request, encode_success, is_shutdown_command, read_frame, response_json,
    write_frame,
};
pub use server::{InspectActionHandler, InspectServer, MAX_PENDING_COMMANDS};
pub use session::{ActionOutcome, InspectHandler, InspectState, PerfSnapshot};

/// Major wire protocol version for the local debug channel.
pub const INSPECT_WIRE_VERSION: u32 = 1;

/// Maximum payload size per local debug frame (`1 MiB`).
pub const MAX_INSPECT_FRAME_BYTES: u32 = 1024 * 1024;

#[cfg(test)]
mod tests;
