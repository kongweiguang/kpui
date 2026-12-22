<!-- @author kongweiguang -->
# KPUI Architecture Overview

KPUI is engineered around a single first-principles invariant: **the end-to-end CPU and GPU cost of a localized UI update must be strictly proportional to its true visual and semantic delta, never total tree size**, while targeting native desktop binaries **under 2.5 MB** and giving AI Coding Agents **deterministic, zero-screenshot causal verification**.

## Layered Crate Dependency Graph (`Consumer ──► Dependency`)

Every arrow below points strictly downward from consumer to dependency (zero cycles):

```text
  Downstream Applications (e.g. Kode Workbench) & External Sidecars (kpui_mcp / kpui_bench)
                                           │
                                           ▼
                      [kpui] (Public Facade & Feature Gate Router)
         ┌─────────────────────────────────┼─────────────────────────────────┐
         ▼                                 ▼                                 ▼
  [families: kpui_dock /              [kpui_kit]                        [kpui_ext]
   kpui_data / kpui_canvas]     Semantic ThemeTokens &             40B SpecChunk v1 Wire
   (Zero-feature crates)        Standard Desktop Controls          Validator & Transport
         │                                 │                                 │
         └────────────────┬────────────────┤                                 │
                          ▼                │                                 │
                    [kpui_base]            │                                 │
             Headless Focus, KeyContext,   │                                 │
             Overlays & Behavior Atoms     │                                 │
                          │                │                                 │
         ┌────────────────┴────────┬───────┴─────────┬───────────────────────┤
         ▼                         ▼                 ▼                       │
  [kpui_hal_d3d11] /         [kpui_render]     [kpui_platform_windows]       │
  [kpui_renderer_cpu]        ResourceLeases,   Win32 + DirectComposition     │
  Native D3D11 (.cso)        RenderBackend &   Host & Beyond-Window Popups   │
  & 64x64 SIMD CPU           Escape Seams            │                       │
         │                         │                 │                       │
         └────────────┬────────────┘                 │                       │
                      ▼                              │                       │
                [kpui_scene]                         │                       │
          RetainedGlyphs, RenderOp,                  │                       │
          Quad/Glyph Batches & Damage                │                       │
                      │                              │                       │
                      ▼                              │                       │
                [kpui_layout]                        │                       │
          5-Pass Constraints, LayoutDeps,            │                       │
          LayoutMemo & 61 KiB BlockSummary           │                       │
         ┌────────────┼────────────┐                 │                       │
         ▼            ▼            ▼                 ▼                       ▼
  [kpui_kernel] [kpui_style]  [kpui_text]     [kpui_platform]       [kpui_diagnostics]
  Slot(32B),    StyleTable,   ParagraphLayout SurfaceExtent,        KUI001-KUI025 Causal
  PhaseGuard,   Palette,      SSOT, UTF-16 &  CoalescedWaker,       Linter & SourceSite
  SlotWriter,   VariantSet &  Native/Portable PlatformHost &        JSON Diagnostics
  Drivers       DirtyFlags    TextBackends    PlatformPopupHost              │
         │            │            │                 │                       │
         └────────────┴────────────┴────────┬────────┴───────────────────────┘
                                            ▼
                                      [kpui_types]
             Zero-Dependency Generational IDs, Bijective NodeKey/RowKey,
             Px/DevicePx/DocPx, ScaleFactor Snapping, Premul sRGB Color
```

## Eight Open Extension Families (SOLID / Open-Closed Principle)

KPUI keeps its data-oriented core closed against widget-specific branches while opening eight strongly typed extension families so external applications (such as `kode`) never need to fork framework internals:

1. **`ComponentDriver` (`kpui_kernel`)** — Mounts complex stateful widgets (e.g. code editors, terminal emulators) with isolated typed `Props`, `State`, `Msg`, and transactional `Tx` updates.
2. **`LayoutAlgorithm` (`kpui_layout`)** — Registers custom constraint solvers (e.g. 2D grids, node-graph layouts) through encapsulated `MeasureCtx` and `ArrangeCtx` capabilities with automatic `LayoutDeps` tracking.
3. **`TextBackend` (`kpui_text`)** — Plugs OS-native typography (`DirectWrite`, `CoreText`) or deterministic CI shapers (`PinnedPortableTextBackend`) behind a shared immutable `Arc<ParagraphLayout>` and `GlyphBitmap` rasterization contract.
4. **`CanvasPainter` (`kpui_render`)** — Records 2D vector geometry into `CanvasCtx` in content space with explicit `paint_bounds` coverage.
5. **`RenderPass` (`kpui_render`)** — Integrates custom build-time AOT GPU shader passes (`PassRequirements`, `PrepareCtx`, `PassEncoder`) with explicit device-loss hooks.
6. **`ExternalSurface` (`kpui_render`)** — Imports hardware-decoded video frames, shared GPU textures, or native child compositor surfaces via `ImportCtx` and `SurfaceLease`.
7. **`PlatformHost` & `PlatformPopupHost` (`kpui_platform`)** — Bridges the single logical UI tree onto OS windowing, `CoalescedWaker` event loops, and beyond-window popup surfaces (`show_popup`, `update_popup`, `hide_popup`).
8. **`PluginTransport` (`kpui_ext`)** — Connects out-of-process IPC or Wasm plugin channels, while host-owned `validate_spec_chunk` non-bypassably enforces 40-byte little-endian `SpecChunk v1` wire headers, 32-byte `SpecNodeRecordV1` rooted single-parent tree limits, `CapabilityPolicy`, and `Revision` continuity before mounting.
