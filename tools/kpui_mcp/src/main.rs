// @author kongweiguang

//! 独立外部进程 MCP (Model Context Protocol) 调试侧车（对生产二进制保持 0 字节耦合）。

use kpui_inspect::INSPECT_WIRE_VERSION;

fn main() {
    println!(
        "{{\"service\":\"kpui_mcp\",\"wire_version\":{INSPECT_WIRE_VERSION},\"status\":\"ready\"}}"
    );
}
