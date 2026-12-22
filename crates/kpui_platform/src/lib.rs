// @author kongweiguang

//! 跨平台窗口、256px 步进过分配表面尺寸计算、零唤醒空闲契约与跨窗气泡宿主桥接层。

use kpui_types::{Point, Px, Rect, Size};

/// 跨边界窗口启动配置（遵循 Seam Builder 模式：私有字段 + `with_*` 按值构建 + `is_*` 读取，杜绝新增字段破坏下游）。
#[derive(Clone, Debug, PartialEq)]
pub struct WindowConfig {
    title: String,
    initial_size: Size<Px>,
    resizable: bool,
    custom_titlebar: bool,
}

impl WindowConfig {
    #[must_use]
    pub fn new(title: impl Into<String>, initial_size: Size<Px>) -> Self {
        Self {
            title: title.into(),
            initial_size,
            resizable: true,
            custom_titlebar: true,
        }
    }

    #[must_use]
    pub const fn with_resizable(mut self, resizable: bool) -> Self {
        self.resizable = resizable;
        self
    }

    #[must_use]
    pub const fn with_custom_titlebar(mut self, custom_titlebar: bool) -> Self {
        self.custom_titlebar = custom_titlebar;
        self
    }

    #[must_use]
    pub fn title(&self) -> &str {
        &self.title
    }

    #[must_use]
    pub const fn initial_size(&self) -> Size<Px> {
        self.initial_size
    }

    #[must_use]
    pub const fn is_resizable(&self) -> bool {
        self.resizable
    }

    #[must_use]
    pub const fn has_custom_titlebar(&self) -> bool {
        self.custom_titlebar
    }
}

/// 步进过分配交换链尺寸管理器（解决 4K 拖拽窗口边缘频繁触发 `ResizeBuffers` 导致的 20ms 卡顿与黑边）。
/// 设计约束：扩容按 `STEP_PX = 256` 向上取整，缩容引入 `2 * STEP_PX` 滞回区间防止临界点来回抖动重分配。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SurfaceExtent {
    logical_width: u32,
    logical_height: u32,
    allocated_width: u32,
    allocated_height: u32,
}

impl SurfaceExtent {
    pub const STEP_PX: u32 = 256;

    #[must_use]
    pub fn new(width: u32, height: u32) -> Self {
        let lw = width.max(1);
        let lh = height.max(1);
        Self {
            logical_width: lw,
            logical_height: lh,
            allocated_width: lw.div_ceil(Self::STEP_PX) * Self::STEP_PX,
            allocated_height: lh.div_ceil(Self::STEP_PX) * Self::STEP_PX,
        }
    }

    /// 更新目标物理像素尺寸；仅在越过已分配上限或低于滞回下限时返回 `true`（指示需要真正重建底层缓冲）。
    pub fn resize(&mut self, width: u32, height: u32) -> bool {
        let lw = width.max(1);
        let lh = height.max(1);
        self.logical_width = lw;
        self.logical_height = lh;

        let need_w = lw > self.allocated_width || lw + (Self::STEP_PX * 2) < self.allocated_width;
        let need_h = lh > self.allocated_height || lh + (Self::STEP_PX * 2) < self.allocated_height;

        if need_w || need_h {
            self.allocated_width = lw.div_ceil(Self::STEP_PX) * Self::STEP_PX;
            self.allocated_height = lh.div_ceil(Self::STEP_PX) * Self::STEP_PX;
            true
        } else {
            false
        }
    }

    #[must_use]
    pub const fn logical_px(&self) -> (u32, u32) {
        (self.logical_width, self.logical_height)
    }

    #[must_use]
    pub const fn allocated_px(&self) -> (u32, u32) {
        (self.allocated_width, self.allocated_height)
    }
}

/// 归一化跨平台输入与生命周期事件（标 `#[non_exhaustive]` 保证未来扩展触控板手势不破坏匹配方）。
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq)]
pub enum PlatformEvent {
    Resized { size: Size<Px>, scale_factor: f32 },
    PointerMoved { position: Point<Px> },
    OutsidePress,
    CloseRequested,
}

/// 单逻辑树跨出主窗口边界的气泡表面宿主桥接契约（Bridge Pattern）。
pub trait PlatformPopupHost: core::fmt::Debug {
    fn available_screen_room(&self, anchor_in_window: Point<Px>) -> Option<Rect<Px>>;
    fn hide_popup(&mut self, popup_id: u64);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn surface_extent_hysteresis_prevents_resize_thrashing() {
        let mut ext = SurfaceExtent::new(1020, 760);
        assert_eq!(ext.allocated_px(), (1024, 768));
        // Growing past 1024 allocates once to 1280
        assert!(ext.resize(1028, 760));
        assert_eq!(ext.allocated_px(), (1280, 768));
        // Shrinking slightly back to 1022 stays within hysteresis -> zero reallocation!
        assert!(!ext.resize(1022, 760));
        assert_eq!(ext.allocated_px(), (1280, 768));
    }
}
