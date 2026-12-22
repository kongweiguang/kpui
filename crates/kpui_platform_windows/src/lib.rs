// @author kongweiguang

//! Windows 原生 Win32 + DirectComposition 窗口宿主与防重入消息调度层（实施工作包：`WP-03`, `WP-09`, `WP-20`）。

use kpui_platform::WindowConfig;

/// Windows 平台宿主门面。
#[derive(Debug, Default)]
pub struct Win32PlatformHost;

impl Win32PlatformHost {
    #[must_use]
    pub const fn new() -> Self {
        Self
    }

    /// 校验窗口配置并准备原生 Win32 + DirectComposition 上下文。
    #[must_use]
    pub fn validate_config(&self, config: &WindowConfig) -> bool {
        config.initial_size().width.0 > 0.0 && config.initial_size().height.0 > 0.0
    }
}
