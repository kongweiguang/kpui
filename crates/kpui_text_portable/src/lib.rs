// @author kongweiguang

//! 跨机器 100% 确定性排版后端（专供 `kpui_test::TestHost` 无头回归验证与 Linux 可移植构建使用）。

use kpui_text::{ParagraphMetrics, TextBackend, TextProfile};
use kpui_types::{Px, Rect, Size};

/// 固定度量可移植排版器，保证 Windows 开发机与 Linux CI 容器产出比特级一致的布局与折行。
#[derive(Debug, Default)]
pub struct PinnedPortableTextBackend;

impl PinnedPortableTextBackend {
    #[must_use]
    pub const fn new() -> Self {
        Self
    }
}

impl TextBackend for PinnedPortableTextBackend {
    fn profile(&self) -> TextProfile {
        TextProfile::PinnedPortable
    }

    fn measure_paragraph(
        &self,
        text: &str,
        font_size: Px,
        max_width: Option<Px>,
    ) -> ParagraphMetrics {
        let cell_w = (font_size.0 * 0.5).max(1.0);
        let units: usize = text.chars().map(|c| if c.is_ascii() { 1 } else { 2 }).sum();
        let raw_w = (units as f32) * cell_w;
        let width = max_width.map_or(raw_w, |limit| raw_w.min(limit.0));
        let lines = if let Some(limit) = max_width
            && limit.0 > 0.0
        {
            ((raw_w / limit.0).ceil() as u32).max(1)
        } else {
            1
        };
        let line_h = (font_size.0 * 1.5).round();
        let height = line_h * (lines as f32);
        ParagraphMetrics::new(
            Size::new(Px(width), Px(height)),
            Rect::from_xywh(0.0, 0.0, width, height),
            Px(font_size.0),
            Px(height - (line_h - font_size.0)),
            lines,
        )
    }
}
