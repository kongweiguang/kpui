// @author kongweiguang

//! 享元样式驻留表（`StyleTable`）、语义化设计令牌（`ThemeTokens`）与标准桌面视觉套件。

use kpui_types::{Color, Px, StyleId};

/// 语义化主题色彩与尺度令牌（标 `#[non_exhaustive]` 确保后续扩展新令牌时不破坏下游自定义主题）。
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq)]
pub struct ThemeTokens {
    pub background: Color,
    pub surface: Color,
    pub foreground: Color,
    pub primary: Color,
    pub border: Color,
    pub radius_md: Px,
}

impl Default for ThemeTokens {
    fn default() -> Self {
        Self::dark()
    }
}

impl ThemeTokens {
    /// 构建高对比暗色生产力默认主题。
    #[must_use]
    pub const fn dark() -> Self {
        Self {
            background: Color::from_rgba8_unpremultiplied(11, 14, 20, 255),
            surface: Color::from_rgba8_unpremultiplied(17, 21, 32, 255),
            foreground: Color::from_rgba8_unpremultiplied(230, 234, 242, 255),
            primary: Color::from_rgba8_unpremultiplied(99, 102, 241, 255),
            border: Color::from_rgba8_unpremultiplied(38, 45, 64, 255),
            radius_md: Px(6.0),
        }
    }
}

/// 不可变视觉样式描述符（驻留于 `StyleTable`，由 4 字节 `StyleId` 享元共享）。
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct VisualStyle {
    pub background: Color,
    pub border_color: Color,
    pub corner_radius: Px,
    pub border_width: Px,
}

/// 享元样式表（Flyweight Pattern）：10,000 个 UI 节点共享数十条去重后的不可变样式记录。
#[derive(Debug, Default)]
pub struct StyleTable {
    entries: Vec<VisualStyle>,
}

impl StyleTable {
    #[must_use]
    pub fn new() -> Self {
        let mut table = Self {
            entries: Vec::with_capacity(64),
        };
        let _ = table.intern(VisualStyle {
            background: Color::TRANSPARENT,
            border_color: Color::TRANSPARENT,
            corner_radius: Px(0.0),
            border_width: Px(0.0),
        });
        table
    }

    /// 驻留一条视觉样式并返回紧凑 `StyleId`；已存在相同样式时直接复用现有槽位。
    pub fn intern(&mut self, style: VisualStyle) -> StyleId {
        if let Some(pos) = self.entries.iter().position(|s| *s == style) {
            return StyleId(pos as u32);
        }
        let id = StyleId(self.entries.len() as u32);
        self.entries.push(style);
        id
    }

    #[must_use]
    pub fn resolve(&self, id: StyleId) -> Option<&VisualStyle> {
        self.entries.get(id.0 as usize)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn style_table_deduplicates_identical_flyweights() {
        let mut table = StyleTable::new();
        let card = VisualStyle {
            background: Color::BLACK,
            border_color: Color::WHITE,
            corner_radius: Px(8.0),
            border_width: Px(1.0),
        };
        let a = table.intern(card);
        let b = table.intern(card);
        assert_eq!(a, b);
    }
}
