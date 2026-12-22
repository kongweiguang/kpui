// @author kongweiguang

//! KPUI 统一排版契约（`TextBackend` 开放策略接口）与中文 IME 文本边界层。

use kpui_types::{Px, Rect, Size};

/// 显式双轨排版配置：生产桌面走系统零字典原生引擎，无头 CI 验证走固定可移植引擎。
#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TextProfile {
    Native,
    PinnedPortable,
}

/// 不可变段落排版度量（所有测量、绘制、光标命中、IME 候选窗与 `KUI004` 裁切诊断共享的唯一事实源）。
#[derive(Clone, Debug, PartialEq)]
pub struct ParagraphMetrics {
    advance_bounds: Size<Px>,
    ink_bounds: Rect<Px>,
    first_baseline: Px,
    last_baseline: Px,
    line_count: u32,
    truncated: bool,
}

impl ParagraphMetrics {
    /// 构造统一的段落度量快照，强制调用方同时明确 `advance_bounds`（排位用）与 `ink_bounds`（脏区用）。
    #[must_use]
    pub const fn new(
        advance_bounds: Size<Px>,
        ink_bounds: Rect<Px>,
        first_baseline: Px,
        last_baseline: Px,
        line_count: u32,
    ) -> Self {
        Self {
            advance_bounds,
            ink_bounds,
            first_baseline,
            last_baseline,
            line_count,
            truncated: false,
        }
    }

    #[must_use]
    pub const fn with_truncated(mut self, truncated: bool) -> Self {
        self.truncated = truncated;
        self
    }

    #[must_use]
    pub const fn advance_bounds(&self) -> Size<Px> {
        self.advance_bounds
    }

    #[must_use]
    pub const fn ink_bounds(&self) -> Rect<Px> {
        self.ink_bounds
    }

    #[must_use]
    pub const fn first_baseline(&self) -> Px {
        self.first_baseline
    }

    #[must_use]
    pub const fn last_baseline(&self) -> Px {
        self.last_baseline
    }

    #[must_use]
    pub const fn line_count(&self) -> u32 {
        self.line_count
    }

    #[must_use]
    pub const fn is_truncated(&self) -> bool {
        self.truncated
    }
}

/// 开放排版策略契约（Open-Closed Strategy Seam）：解耦上层布局引擎与具体平台字体服务。
pub trait TextBackend: core::fmt::Debug {
    fn profile(&self) -> TextProfile;
    fn measure_paragraph(
        &self,
        text: &str,
        font_size: Px,
        max_width: Option<Px>,
    ) -> ParagraphMetrics;
}

/// 将 OS 输入法传入的 UTF-16 码元偏移安全转换为合法的 UTF-8 字节边界。
/// 设计约束：外部输入法在异常组合态下可能传入落在高低代理对中间的偏移，
/// 本函数自动将其吸附至当前标量起点，彻底杜绝 `&str[idx]` 引发运行时 UTF-8 边界 Panic。
#[must_use]
pub fn utf16_offset_to_utf8_clamped(text: &str, target_utf16: usize) -> usize {
    let mut u16_acc = 0usize;
    for (byte_idx, ch) in text.char_indices() {
        if u16_acc >= target_utf16 {
            return byte_idx;
        }
        let step = ch.len_utf16();
        if u16_acc + step > target_utf16 {
            return byte_idx;
        }
        u16_acc += step;
    }
    text.len()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn utf16_to_utf8_clamps_surrogate_midpoint_without_panicking() {
        let s = "中🚀文";
        assert_eq!(utf16_offset_to_utf8_clamped(s, 0), 0);
        assert_eq!(utf16_offset_to_utf8_clamped(s, 1), 3);
        assert_eq!(utf16_offset_to_utf8_clamped(s, 2), 3);
        assert_eq!(utf16_offset_to_utf8_clamped(s, 3), 7);
        assert_eq!(utf16_offset_to_utf8_clamped(s, 99), s.len());
    }
}
