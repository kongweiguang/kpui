// @author kongweiguang

//! KPUI 五阶段约束布局引擎与 61 KiB 稀疏分块百万行虚拟化底座。
//!
//! 详细架构规格见 `docs/02-LAYOUT-AND-VIRTUALIZATION.md`。

use kpui_types::Px;

/// 节点几何依赖防火墙掩码（2 Bytes）。
/// 设计约束：记录父节点在布局求解期间实际读取了子节点的哪些几何量；
/// 子节点局部重排后只要被订阅的外部几何量未发生变化，向上脏传播原地终止。
#[repr(transparent)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct LayoutDeps(pub u16);

impl LayoutDeps {
    pub const NONE: Self = Self(0);
    pub const CHILD_WIDTH: Self = Self(1 << 0);
    pub const CHILD_HEIGHT: Self = Self(1 << 1);
    pub const CHILD_BASELINE: Self = Self(1 << 2);
    pub const CHILD_INTRINSIC_MIN: Self = Self(1 << 3);
    pub const PARENT_AVAIL_WIDTH: Self = Self(1 << 4);
    pub const PARENT_AVAIL_HEIGHT: Self = Self(1 << 5);
    pub const FONT_METRICS: Self = Self(1 << 6);
    pub const SCROLL_EXTENT: Self = Self(1 << 7);
}

/// 持久化节点布局结果记录（严格 32 Bytes，半缓存行对齐）。
#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct LayoutBox {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
    pub baseline: f32,
    pub clip: u32,
    pub transform: u32,
    pub dependencies: LayoutDeps,
    pub flags: u16,
}

/// 轴向尺寸约束词汇（吸取 C `Clay` 零分配单调求解设计）。
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Sizing {
    Fixed(Px),
    Fit { min: Px, max: Px },
    Grow { weight: f32, min: Px, max: Px },
    Percent(f32),
}

/// 百万行变高虚拟列表稀疏块摘要（每块覆盖 256 行，严格 16 Bytes）。
/// 设计约束：1,000,000 行仅需 3,907 个块摘要（约 61 KiB），未访问块保持 `override_page == u32::MAX` 零额外分配。
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct BlockSummary {
    pub total_height: f64,
    pub row_count: u16,
    pub measured_count: u16,
    pub override_page: u32,
}

impl BlockSummary {
    pub const ROWS_PER_BLOCK: usize = 256;
    pub const NO_OVERRIDES: u32 = u32::MAX;

    /// 创建全部采用估算行高的初始稀疏块摘要，避免后台全表测量。
    #[inline]
    pub const fn unmeasured(row_count: u16, estimated_row_height: f64) -> Self {
        Self {
            total_height: (row_count as f64) * estimated_row_height,
            row_count,
            measured_count: 0,
            override_page: Self::NO_OVERRIDES,
        }
    }
}

const _: () = {
    assert!(size_of::<LayoutBox>() == 32);
    assert!(size_of::<BlockSummary>() == 16);
};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn million_row_sparse_index_fits_within_62_kib() {
        let blocks_needed = 1_000_000usize.div_ceil(BlockSummary::ROWS_PER_BLOCK);
        let bytes = blocks_needed * size_of::<BlockSummary>();
        assert_eq!(blocks_needed, 3907);
        assert!(bytes <= 63 * 1024);
    }
}
