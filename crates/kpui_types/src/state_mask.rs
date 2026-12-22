// @author kongweiguang

/// 引擎原生交互伪类位掩码（2 Bytes）。
/// 设计约束：高频鼠标滑过（`:hover`）与按下（`:active`）直接通过本掩码在 `StyleTable` 查表刷绘制层，
/// 彻底省去触发应用 Reducer 或重跑组件 `SlotWriter` 的开销。
#[repr(transparent)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct StateMask(pub u16);

impl StateMask {
    pub const NONE: Self = Self(0);
    pub const HOVER: Self = Self(1 << 0);
    pub const ACTIVE: Self = Self(1 << 1);
    pub const FOCUSED: Self = Self(1 << 2);
    pub const FOCUS_VISIBLE: Self = Self(1 << 3);
    pub const SELECTED: Self = Self(1 << 4);
    pub const CHECKED: Self = Self(1 << 5);
    pub const DISABLED: Self = Self(1 << 6);
    pub const EXPANDED: Self = Self(1 << 7);

    #[inline]
    pub const fn contains(self, flag: Self) -> bool {
        (self.0 & flag.0) == flag.0
    }

    #[inline]
    pub const fn with(self, flag: Self, enabled: bool) -> Self {
        if enabled {
            Self(self.0 | flag.0)
        } else {
            Self(self.0 & !flag.0)
        }
    }
}
