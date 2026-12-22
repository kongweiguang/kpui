// @author kongweiguang

//! Thin local debug endpoint enabled only in dev builds (`feature = "inspect"`).
//!
//! Design constraint: MCP JSON Schema and heavy protocol handling live in the external `tools/kpui_mcp` binary, keeping production builds at `0` bytes overhead.

/// Major wire protocol version for the local debug channel.
pub const INSPECT_WIRE_VERSION: u32 = 1;

/// Maximum payload size per local debug frame (`1 MiB`, preventing misbehaving clients from exhausting host memory).
pub const MAX_INSPECT_FRAME_BYTES: u32 = 1024 * 1024;
