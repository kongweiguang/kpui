// @author kongweiguang

//! Standalone external-process MCP (Model Context Protocol) debug sidecar (zero-byte coupling to production binaries).

#![allow(clippy::print_stdout, reason = "CLI / example entry point")]

use kpui_inspect::INSPECT_WIRE_VERSION;

fn main() {
    println!(
        "{{\"service\":\"kpui_mcp\",\"wire_version\":{INSPECT_WIRE_VERSION},\"status\":\"ready\"}}"
    );
}
