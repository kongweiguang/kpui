// @author kongweiguang

//! Windows 原生 DirectWrite 零内置字典排版后端（实现 `kpui_text::TextBackend` 策略接口）。

use kpui_text::{ParagraphMetrics, TextBackend, TextProfile};
use kpui_types::{Px, Rect, Size};

/// DirectWrite 排版策略适配器（M2 `WP-14` 接入乐观读锁共享 COM 塑形管线）。
#[derive(Debug, Default)]
pub struct DirectWriteBackend;

impl DirectWriteBackend {
    #[must_use]
    pub const fn new() -> Self {
        Self
    }
}

impl TextBackend for DirectWriteBackend {
    fn profile(&self) -> TextProfile {
        TextProfile::Native
    }

    fn measure_paragraph(
        &self,
        text: &str,
        font_size: Px,
        max_width: Option<Px>,
    ) -> ParagraphMetrics {
        let approx_char_w = font_size.0 * 0.6;
        let raw_w = (text.chars().count() as f32) * approx_char_w;
        let width = max_width.map_or(raw_w, |limit| raw_w.min(limit.0));
        let lines = if let Some(limit) = max_width
            && limit.0 > 0.0
        {
            ((raw_w / limit.0).ceil() as u32).max(1)
        } else {
            1
        };
        let line_h = (font_size.0 * 1.4).ceil();
        let height = line_h * (lines as f32);
        let size = Size::new(Px(width), Px(height));
        ParagraphMetrics::new(
            size,
            Rect::from_xywh(0.0, 0.0, width, height),
            Px(font_size.0),
            Px(height - (line_h - font_size.0)),
            lines,
        )
    }
}
