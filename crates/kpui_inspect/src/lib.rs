// @author kongweiguang

//! 仅供开发态（`feature = "inspect"`）启用的极薄本地调试端点。
//! 设计约束：把 MCP JSON Schema 与重型协议处理放到独立外部进程 `tools/kpui_mcp`，确保正式生产发行包 0 字节开销。

/// 本地调试通道协议版本号。
pub const INSPECT_WIRE_VERSION: u32 = 1;
