<!-- @author kongweiguang -->
# KPUI Architecture Overview

KPUI is engineered around a single first-principles invariant: **the end-to-end CPU and GPU cost of a localized UI update must be strictly proportional to its true visual and semantic delta, never total tree size**, while shipping native desktop binaries **under 2.5 MB** and giving AI Coding Agents **deterministic, zero-screenshot causal verification**.

## Layered Dependency Inversion

```text
  Downstream Applications (e.g. Kode Editor Workbench) & Untrusted Plugins (SpecChunk v1)
                                           │
        ┌──────────────────────────────────┼──────────────────────────────────┐
        ▼                                  ▼                                  ▼
   [kpui_kit]                  [families: kpui_dock /              [kpui_ext]
   Design Tokens,               kpui_data / kpui_canvas]           Plugin Validator &
   StyleTable Flyweights        (Zero-feature optional crates)     Capability Sandbox
        │                                  │                                  │
        └──────────────────────────────────┼──────────────────────────────────┘
                                           ▼
                                     [kpui_base]
                Unstyled Headless Behaviors (Focus, Overlays, Keymaps, DnD)
                                           │
        ┌──────────────────┬───────────────┼───────────────┬──────────────────┐
        ▼                  ▼               ▼               ▼                  ▼
  [kpui_kernel]     [kpui_layout]    [kpui_text]     [kpui_scene]     [kpui_diagnostics]
  SlotPagePool,     5-Pass Solver,   ParagraphLayout RenderChunks,    KUI001-KUI015
  PhaseGuard,       LayoutDeps,      SSOT, 6-Tier    SoA BoundsTree,  Causal Linter &
  Reducers & Topics 61KB VirtualIdx  Cache, CJK IME  Damage Merger    @rev Semantic Diff
        │                  │               │               │                  │
        └──────────────────┴───────────────┼───────────────┴──────────────────┘
                                           ▼
                   [kpui_render / kpui_platform] (Abstract Contracts)
                                           ▲
        ┌──────────────────────────────────┼──────────────────────────────────┐
        │                                  │                                  │
[kpui_platform_windows]            [kpui_hal_d3d11]                [kpui_renderer_cpu]
Win32 + DirectComposition,         Native D3D11 + AOT .cso,        64x64 L1-Tile SIMD
256px Step Swapchain, Popups       WARP Occlusion Fast-Path        Software Rasterizer
```

## Open Extension Contracts (SOLID / Open-Closed Principle)

External crates extend KPUI exclusively through open trait seams without modifying kernel code:

1. `ComponentDriver` (`kpui_kernel`) — Mounts complex stateful widgets (e.g. code editors, terminals) with isolated local state and typed lifecycle transactions.
2. `LayoutAlgorithm` (`kpui_layout`) — Registers custom constraint solvers (e.g. 2D grids, graph layouts) with automatic `LayoutDeps` tracking.
3. `TextBackend` (`kpui_text`) — Plugs OS-native typography (`DirectWrite`, `CoreText`) or deterministic CI shapers (`HarfRust` + `Skrifa`) behind a shared `ParagraphMetrics` contract.
4. `CanvasPainter` (`kpui_render`) — Retains 2D vector paths in content space for zero-tessellation panning and zooming.
5. `RenderPass` & `ExternalSurface` (`kpui_render`) — Integrates custom AOT GPU shader passes, video frames, shared textures, or child compositor surfaces.
6. `PlatformHost` & `PlatformPopupHost` (`kpui_platform`) — Bridges the single logical UI tree onto native OS windowing and beyond-window popup surfaces.
7. `PluginValidator` (`kpui_ext`) — Enforces nine structural and capability invariants on untrusted `SpecChunk v1` streams.
