// @author kongweiguang

//! 完全无品牌视觉偏见的四大交互行为底座（语义原子、焦点与浮层退栈、锚点碰撞定位、和弦快捷键）。

/// 快捷键上下文条件位掩码（O(1) 位与匹配当前焦点所在子系统，替代昂贵的字符串表达式求值）。
#[repr(transparent)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct KeyContextFlags(pub u64);

impl KeyContextFlags {
    pub const GLOBAL: Self = Self(0);
    pub const TEXT_INPUT_FOCUSED: Self = Self(1 << 0);
    pub const OVERLAY_OPEN: Self = Self(1 << 1);
    pub const MODAL_TRAPPED: Self = Self(1 << 2);

    #[must_use]
    pub const fn satisfies(self, required: Self) -> bool {
        (self.0 & required.0) == required.0
    }
}
