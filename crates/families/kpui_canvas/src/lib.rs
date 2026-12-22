// @author kongweiguang

//! 保留内容坐标系几何路径的 2D 矢量画布组件族（平移缩放仅更新视口变换矩阵，零路径重复三角化）。

/// 驻留矢量路径资源句柄。
#[repr(transparent)]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct RetainedPathId(pub u32);
