// @author kongweiguang

//! Build-time (`build.rs`) offline shader compilation and debug-symbol stripping utility.
//!
//! Design constraint: this crate may appear only in rendering backends' `[build-dependencies]` and
//! must never be linked into runtime apps, avoiding the tens of `MiB` binary-size tax of bundling
//! shader compiler frontends such as `naga` into final `.exe` outputs.

/// Precompiled target shader bytecode format.
#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ShaderTarget {
    /// `Direct3D` 11 `Shader Model 5.0` offline stripped `.cso` bytecode.
    DxbcSm50,
    /// `macOS` offline precompiled `.metallib` library.
    MetalLib,
    /// Vulkan / Linux offline `SPIR-V` binary module.
    SpirV,
}
