<!-- @author kongweiguang -->
# KPUI

**Ultra-high-performance, ultra-compact (`<= 2.5 MB`), Agent-First native UI framework in Rust.**

**面向 AI Agent 时代的新一代超高性能、极小体积（`<= 2.5 MB`）、强扩展 Rust 原生桌面 UI 框架。**

[![License](https://img.shields.io/badge/license-Apache--2.0-blue.svg)](./LICENSE)
[![Docs](https://img.shields.io/badge/docs-kpui--docs-6366f1.svg)](https://kongweiguang.github.io/kpui-docs/)

---

## Core Architectural Pillars

- **Proportional Incremental Work ($W_{\text{update}} \propto \Delta_{\text{visual}}$)**: Scoped `64 KiB` paged slot tables (`SlotPagePool`), 32-byte pure-integer `Slot` records, `kpui_style` flyweight style catalogs, `LayoutDeps(u16)` geometric firewalls, and retained `RenderChunk`s ensure localized interactions never walk the whole UI tree.
- **Zero Syntactic-Sugar Tax (Agent-First)**: Monomorphic emission (`SlotWriter`), zero `'a` lifetime viruses, zero deep generic return types, zero per-row captured `Box<dyn Fn>` closures, and phase-guarded transactional reducers (`PhaseGuard`) eliminate borrow-checker tangles and runtime `RefCell` panics.
- **Tiny Binaries & Minimal Footprint**: Zero `wgpu`, zero `naga`, zero `winit`, zero `tokio`, zero `serde`, and zero bundled multi-MB `icu4x` dictionaries in core. Direct native backends (`Direct3D 11 + DirectComposition` with build-time AOT `.cso` shaders, `DirectWrite`, plus an opt-in `64x64` L1-Tile SIMD CPU rasterizer) target stripped desktop executables `<= 2.5 MB` and 10,000-node framework heap `<= 3.0 MB`.
- **Open-Closed Extensibility (SOLID)**: Sealed kernel internals paired with eight open extension families (`ComponentDriver`, `LayoutAlgorithm`, `TextBackend`, `CanvasPainter`, `RenderPass`, `ExternalSurface`, `PlatformHost` + `PlatformPopupHost`, and `PluginTransport` backed by host-owned 40-byte `SpecChunk v1` wire validation).
- **Deterministic Agent Verification**: Headless `kpui_test` contracts with manual logical clocks, `Incremental == FullRebuild` differential invariants (`KUI015`), source-attributed causal geometric linting (`KUI001`–`KUI025`), and an external zero-bloat `kpui_mcp` sidecar.

## Workspace Package Inventory

The workspace consists of **24 library crates + 2 CLI tools + 1 example** (`27` Cargo packages total):

- **Foundation & Style (2)**: `kpui_types`, `kpui_style`
- **Kernel, Layout, Text & Scene (6)**: `kpui_kernel`, `kpui_layout`, `kpui_text`, `kpui_text_portable`, `kpui_text_windows`, `kpui_scene`
- **Platform & Rendering (6)**: `kpui_platform`, `kpui_platform_windows`, `kpui_render`, `kpui_shader_build`, `kpui_hal_d3d11`, `kpui_renderer_cpu`
- **Headless Base, Theme Kit, Extensions & Facade (4)**: `kpui_base`, `kpui_kit`, `kpui_ext`, `kpui`
- **Zero-Feature Optional Widget Families (3)**: `kpui_dock`, `kpui_data`, `kpui_canvas`
- **Verification & Inspection Libraries (3)**: `kpui_diagnostics`, `kpui_inspect`, `kpui_test`
- **Standalone CLI Tools (2)**: `kpui_bench`, `kpui_mcp`
- **Example Applications (1)**: `hello_counter`

## Dependency Usage (Pre-`crates.io`)

While `kpui` is in pre-release development (`publish = false`, MSRV **Rust 1.95** / Edition 2024), depend on `kpui` via Git or a local workspace path:

```toml
[dependencies]
# Option A: Git dependency
kpui = { git = "https://github.com/kongweiguang/kpui", package = "kpui" }

# Option B: Sibling checkout path dependency
# kpui = { path = "../kpui/crates/kpui" }
```

## Implementation Status & Milestones

| Subsystem | Implemented Baseline Contracts (Current `main`) | Planned Engine Work Packages (Upcoming Milestones) |
|---|---|---|
| **Types & Style (`kpui_types`, `kpui_style`)** | Non-zero `RowKey` bijective `SplitMix64` `NodeKey` derivation, ABA-safe generational `ScopeId`/`NodeId`/`RouteId`/`SignalId`, shared-edge fractional-DPI `ScaleFactor` snapping, `Affine2D`, premultiplied `sRGB` `Color`, content-hashed `StyleTable`, `Palette`, `VariantSet`, and `DirtyFlags` diff classifier | Runtime theme hot-reload scheduler & VS Code JSONC token importer |
| **Kernel (`kpui_kernel`)** | 32-byte POD `Slot`, 16-byte `ActionBinding` & `PropBinding`, checked `PhaseGuard` transition graph with callback-depth tracking, `ScopePayloadBank` dynamic UTF-8 arena, transactional `SlotWriter`, `ReconcileKey`, and typed `ComponentDriver` / `Registry` | Full `64 KiB` paged `SlotPagePool` allocator, incremental sibling reconciler, and multi-store snapshot runtime |
| **Layout & Text (`kpui_layout`, `kpui_text*`)** | `LayoutBox(32B)`, `LayoutMemo(16B)`, `BlockSummary(16B)` validation, `LayoutAlgorithm`, `RowSource`, immutable `ParagraphLayout` with `\n` hard-break splitting, overhang-aware `ink_bounds`, and UTF-16 range/clamp validation | 5-pass water-filling flex/stack solver, `B+Tree` dynamic virtual list, native `DirectWrite` COM shaping, `HarfRust`+`Skrifa` pinned fonts, and full CJK IME session |
| **Scene, Render & Platform (`kpui_scene`, `kpui_render`, `kpui_platform*`)** | Overflow-safe non-overlapping `DamageRect` merger, logical `RetainedGlyph` + 32B `GlyphInstance`, `RenderOp`, lease-checked `GpuResourceLedger`, operational `RenderBackend`/`CanvasPainter`/`RenderPass`/`ExternalSurface`, independent X/Y `SurfaceExtent` hysteresis, `CoalescedWaker`, and `PlatformHost` / `PlatformPopupHost` | `BoundsTree` batch planner, AOT `.cso` `D3D11` + `DirectComposition` swapchain, `WARP` occlusion fast-path, `64x64` SIMD CPU rasterizer, and `Win32` window/popup pump |
| **Base, Kit, Families, Plugins & Verification** | Split framework/app `KeyContextFlags` & `KeyContextPredicate`, encapsulated `ThemeTokens`, `FlatTreeEntry`, 40-byte LE `SpecChunkHeader` wire validator & `PluginTransport`, `KUI001`–`KUI025` structured `Diagnostic` JSON formatter, `TestConfig`/`Budget`, and `kpui_bench` (`--self-test`, `--check-policy`, `--verify-markdown`, `--binary`) | Unstyled focus/overlay/keymap controllers, desktop widget suite, `DockTree`, `TestHost` 500-step `KUI015` differential replay, and live `kpui_mcp` IPC server |

## Documentation & Learning

- **Official Documentation Site (`kpui-docs`)**: <https://kongweiguang.github.io/kpui-docs/>
- **Architecture Overview**: [ARCHITECTURE.md](./ARCHITECTURE.md)
- **Contributing & Coding Standards**: [CONTRIBUTING.md](./CONTRIBUTING.md)
- **Changelog**: [CHANGELOG.md](./CHANGELOG.md)

## Quick Verification

```bash
cargo fmt --all -- --check
cargo clippy --workspace --all-targets --all-features -- -D warnings
cargo test --workspace --all-features
cargo run -p kpui_bench -- --self-test --check-policy
cargo run -p hello_counter
```

## License

Licensed under the [Apache License, Version 2.0](./LICENSE).
