// @author kongweiguang

//! 渲染抽象契约、显存精确记账账本 `GpuResourceLedger` 与三级开闭扩展逃生舱。

use core::sync::atomic::{AtomicU64, Ordering};
use kpui_types::{Color, Rect};

/// 显存与图形资源实时账本。
/// 设计约束：即使框架 CPU 堆压在 3 MB 以内，失控的图集或瓦片纹理仍可能偷吃数百 MB 显存；
/// 所有 GPU 缓冲与纹理分配必须先经本账本登记，供 `TestHost` 与 `kpui_mcp` 做硬上限门禁断言。
#[derive(Debug, Default)]
pub struct GpuResourceLedger {
    live_bytes: AtomicU64,
    peak_bytes: AtomicU64,
    device_generation: AtomicU64,
}

impl GpuResourceLedger {
    #[must_use]
    pub const fn new() -> Self {
        Self {
            live_bytes: AtomicU64::new(0),
            peak_bytes: AtomicU64::new(0),
            device_generation: AtomicU64::new(1),
        }
    }

    pub fn record_alloc(&self, bytes: u64) {
        let current = self.live_bytes.fetch_add(bytes, Ordering::Relaxed) + bytes;
        self.peak_bytes.fetch_max(current, Ordering::Relaxed);
    }

    pub fn record_free(&self, bytes: u64) {
        self.live_bytes.fetch_sub(bytes, Ordering::Relaxed);
    }

    /// 显卡驱动重置（Device Lost）时递增设备代际，使所有旧代际图集驻留句柄自动失效重填。
    pub fn bump_device_generation(&self) -> u64 {
        self.device_generation.fetch_add(1, Ordering::AcqRel) + 1
    }

    #[must_use]
    pub fn live_bytes(&self) -> u64 {
        self.live_bytes.load(Ordering::Relaxed)
    }

    #[must_use]
    pub fn peak_bytes(&self) -> u64 {
        self.peak_bytes.load(Ordering::Relaxed)
    }

    #[must_use]
    pub fn device_generation(&self) -> u64 {
        self.device_generation.load(Ordering::Acquire)
    }
}

/// 自定义 GPU Pass 需求声明（Seam Builder 模式封装）。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PassRequirements {
    damage_padding_px: u16,
    cacheable: bool,
}

impl Default for PassRequirements {
    fn default() -> Self {
        Self::new()
    }
}

impl PassRequirements {
    #[must_use]
    pub const fn new() -> Self {
        Self {
            damage_padding_px: 0,
            cacheable: true,
        }
    }

    #[must_use]
    pub const fn with_damage_padding_px(mut self, padding: u16) -> Self {
        self.damage_padding_px = padding;
        self
    }

    #[must_use]
    pub const fn with_cacheable(mut self, cacheable: bool) -> Self {
        self.cacheable = cacheable;
        self
    }

    #[must_use]
    pub const fn damage_padding_px(&self) -> u16 {
        self.damage_padding_px
    }

    #[must_use]
    pub const fn is_cacheable(&self) -> bool {
        self.cacheable
    }
}

/// Level-1 开放扩展点：后端无关的 2D 保留几何画布绘制器契约。
pub trait CanvasPainter: core::fmt::Debug {
    fn paint_bounds(&self) -> Rect;
    fn clear_color(&self) -> Color;
}

/// Level-2 开放扩展点：绑定构建期 AOT 预编译着色器的自定义 GPU 渲染管线契约。
pub trait RenderPass: core::fmt::Debug {
    fn requirements(&self) -> PassRequirements;
    fn on_device_lost(&mut self);
}

/// Level-3 开放扩展点：外部原生纹理/视频帧/WebView 图层合成契约。
pub trait ExternalSurface: core::fmt::Debug {
    fn content_version(&self) -> u64;
    fn is_opaque(&self) -> bool;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gpu_ledger_tracks_peak_and_clean_release() {
        let ledger = GpuResourceLedger::new();
        ledger.record_alloc(256 * 1024);
        ledger.record_alloc(1024 * 1024);
        assert_eq!(ledger.peak_bytes(), 1280 * 1024);
        ledger.record_free(1280 * 1024);
        assert_eq!(ledger.live_bytes(), 0);
        assert_eq!(ledger.bump_device_generation(), 2);
    }
}
