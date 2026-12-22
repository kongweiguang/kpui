<!-- @author kongweiguang -->
# Contributing to KPUI

KPUI is an open-source, ultra-high-performance, ultra-compact, Agent-First native UI framework in Rust. Every pull request—whether authored by a human systems engineer or an AI Coding Agent—is held to strict architectural, safety, and binary-size standards.

## 1. Architecture & Documentation

- **Architecture Overview**: [ARCHITECTURE.md](./ARCHITECTURE.md)
- **User & Developer Guides (`kpui-docs`)**: <https://github.com/kongweiguang/kpui-docs>

## 2. Core Engineering Rules

- **Open-Closed Principle (OCP)**: Never add widget-specific branches into `kpui_kernel`, `kpui_layout`, or `kpui_scene`. Implement open extension contracts (`LayoutAlgorithm`, `ComponentDriver`, `CanvasPainter`, `RenderPass`, `ExternalSurface`, `TextBackend`, `PlatformHost`).
- **Zero Dependency Bloat**: Core crates must never depend on `wgpu`, `naga`, `winit`, `tokio`, `serde`, `taffy`, `stylo`, or bundled `icu_*` dictionaries. Every new dependency requires an explicit binary-size audit.
- **Monomorphic Data-Oriented Core**: Keep UI node emission lifetime-free (`'a`-free), monomorphic, and closure-free per row. Preserve exact ABI sizes (`Slot == 32B`, `LayoutBox == 32B`, `ActionBinding == 16B`, `PropBinding == 16B`).
- **Seam Evolution & SemVer Safety**: Cross-seam config/option/snapshot structs must use private fields + `with_*` value builders + plain/`is_*`/`has_*` getters; growing enums and token records must carry `#[non_exhaustive]`; internal helper traits must use the `sealed::Sealed` pattern.
- **Safety & Reliability**: Workspace-wide `#![deny(unsafe_code)]` applies to all non-FFI crates. Where FFI/SIMD requires `unsafe`, every block must carry a `// SAFETY:` proof and `unsafe_op_in_unsafe_fn` is forbidden. Never use `.unwrap()`, `.expect()`, `todo!()`, or `dbg!()` in library production paths.
- **File Size & Documentation**: Keep `.rs` source files `<= 500` lines. Document design rationale, constraints, and trade-offs on public and core functions rather than restating function names.

## 3. Required Pre-PR Verification Gates

```bash
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
cargo doc --workspace --no-deps
cargo run -p kpui_bench -- --self-test
```
