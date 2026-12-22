// @author kongweiguang

//! 构建期（`build.rs`）离线着色器编译与符号剥离工具。
//!
//! 设计约束：本 crate 仅允许出现在渲染后端的 `[build-dependencies]` 中，绝不允许被运行时链接，
//! 从而彻底省去在最终 `.exe` 中打包 `naga` 等数十 MB 着色器编译前端的体积税。

/// 预编译着色器目标字节码格式。
#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ShaderTarget {
    DxbcSm50,
    MetalLib,
    SpirV,
}
