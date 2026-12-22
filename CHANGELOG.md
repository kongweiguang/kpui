<!-- @author kongweiguang -->
# Changelog

All notable changes to **KPUI** will be documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and this project adheres to Cargo's `0.minor.patch` Semantic Versioning conventions.

## [Unreleased]

### Added
- Tier-1 zero-dependency `kpui_style` crate providing canonicalized content-hashed `StyleTable` interning, `Palette` tokens, `LayoutStyle`, `PaintStyle`, paint-only `VariantSet` state overrides, and `DirtyFlags` invalidation classification.
- Bijective `SplitMix64` `NodeKey::from_row(RowKey)` derivation with `RowKey(NonZeroU64)`, ABA-safe generational `ScopeId`, `NodeId`, `RouteId`, and `SignalId`, shared-edge fractional-DPI `ScaleFactor` snapping, `Affine2D` transforms, and premultiplied `sRGB` `Color` reference helpers in `kpui_types`.
- Enforced `PhaseGuard` state-transition graph with callback-depth deferral, `ScopePayloadBank` dynamic UTF-8 payload comparison, transactional `SlotWriter` sibling-key & balance validation, `ReconcileKey`, and typed `ComponentDriver` + `Registry` contracts in `kpui_kernel`.
- Immutable `ParagraphLayout` (`lines`, `runs`, `hit_test_point`, `caret_rect`, `selection_rects`), overhang-aware `ink_bounds`, hard `\n` line splitting, and `validate_utf16_range` in `kpui_text`, `kpui_text_portable`, and `kpui_text_windows`.
- Overflow-safe `DamageRect` merger, `RetainedGlyph`, and `RenderOp` in `kpui_scene`; lease-checked `GpuResourceLedger` and operational `RenderBackend`, `CanvasPainter`, `RenderPass`, and `ExternalSurface` contracts in `kpui_render`.
- Independent X/Y `SurfaceExtent` step hysteresis with `0x0` minimize handling, `CoalescedWaker`, `PlatformHost`, and `PlatformPopupHost` in `kpui_platform` and finite-checked `Win32PlatformHost` config validation in `kpui_platform_windows`.
- 40-byte little-endian `SpecChunkHeader` wire decoder, revision-continuity session validator, and `PluginTransport` seam in `kpui_ext`; expanded `KUI001`–`KUI025` `DiagCode`, structured `DiagnosticCause`, and compact JSON serialization in `kpui_diagnostics`.
- Real CLI policy, allocation-probe, markdown-route, and pure-Rust PE binary size gates in `kpui_bench`.
