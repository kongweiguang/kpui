<!-- @author kongweiguang -->
# KPUI

**Ultra-high-performance, ultra-compact (`<= 2.5 MB`), Agent-First native UI framework in Rust.**

**面向 AI Agent 时代的新一代超高性能、极小体积（`<= 2.5 MB`）、强扩展 Rust 原生桌面 UI 框架。**

[![License](https://img.shields.io/badge/license-MIT%2FApache--2.0-blue.svg)](./LICENSE-MIT)
[![Docs](https://img.shields.io/badge/docs-kpui--docs-6366f1.svg)](https://kongweiguang.github.io/kpui-docs/)

---

## Core Architectural Pillars

- **Proportional Incremental Work ($W_{\text{update}} \propto \Delta_{\text{visual}}$)**: Scoped `64 KiB` paged slot tables (`SlotPagePool`), 32-byte pure-integer `Slot` records, `LayoutDeps(u16)` geometric firewalls, and retained `RenderChunk`s ensure localized interactions never walk the whole UI tree.
- **Zero Syntactic-Sugar Tax (Agent-First)**: Monomorphic emission (`SlotWriter`), zero `'a` lifetime viruses, zero deep generic return types, zero per-row captured `Box<dyn Fn>` closures, and phase-guarded transactional reducers (`PhaseGuard`) eliminate borrow-checker tangles and runtime `RefCell` panics.
- **Tiny Binaries & Minimal Footprint**: Zero `wgpu`, zero `naga`, zero `winit`, zero `tokio`, zero `serde`, and zero bundled multi-MB `icu4x` dictionaries in core. Direct native backends (`Direct3D 11 + DirectComposition` with build-time AOT `.cso` shaders, `DirectWrite`, plus an opt-in `64x64` L1-Tile SIMD CPU rasterizer) keep stripped desktop executables `<= 2.5 MB` and 10,000-node framework heap `<= 3.0 MB`.
- **Open-Closed Extensibility (SOLID)**: Sealed kernel internals paired with eight open extension contracts (`LayoutAlgorithm`, `ComponentDriver`, `CanvasPainter`, `RenderPass`, `ExternalSurface`, `TextBackend`, `PlatformHost`, and 9-gate validated `SpecChunk` plugins).
- **Deterministic Agent Verification**: Built-in `TestHost` with manual logical clocks, `Incremental == FullRebuild` differential verification (`KUI015`), source-attributed causal geometric linting (`KUI001–KUI014` catching unexpected text clipping or zero-area hitboxes without screenshots), and an external zero-bloat `kpui_mcp` sidecar.

## Documentation & Learning

- **Official Documentation Site (`kpui-docs`)**: <https://kongweiguang.github.io/kpui-docs/>
- **Architecture Overview**: [ARCHITECTURE.md](./ARCHITECTURE.md)
- **Contributing & Coding Standards**: [CONTRIBUTING.md](./CONTRIBUTING.md)

## Quick Verification

```bash
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
cargo run --example hello_counter
```

## License

Dual-licensed under [MIT](./LICENSE-MIT) or [Apache-2.0](./LICENSE-APACHE) at your option.
