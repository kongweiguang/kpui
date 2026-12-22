// @author kongweiguang

//! 无头确定性测试宿主（`TestHost`）与增量工作量硬预算断言。

use kpui_text::TextProfile;
use kpui_types::{Px, Size};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ClockMode {
    Manual,
}

/// 无头测试环境配置（Seam Builder 模式：私有字段 + `with_*` 链式构建）。
#[derive(Clone, Debug, PartialEq)]
pub struct TestConfig {
    viewport: Size<Px>,
    scale_factor: f32,
    text_profile: TextProfile,
    clock_mode: ClockMode,
}

impl Default for TestConfig {
    fn default() -> Self {
        Self::new(Size::new(Px(1280.0), Px(800.0)))
    }
}

impl TestConfig {
    #[must_use]
    pub const fn new(viewport: Size<Px>) -> Self {
        Self {
            viewport,
            scale_factor: 1.0,
            text_profile: TextProfile::PinnedPortable,
            clock_mode: ClockMode::Manual,
        }
    }

    #[must_use]
    pub const fn with_scale_factor(mut self, scale_factor: f32) -> Self {
        self.scale_factor = scale_factor;
        self
    }

    #[must_use]
    pub const fn viewport(&self) -> Size<Px> {
        self.viewport
    }

    #[must_use]
    pub const fn scale_factor(&self) -> f32 {
        self.scale_factor
    }

    #[must_use]
    pub const fn text_profile(&self) -> TextProfile {
        self.text_profile
    }

    #[must_use]
    pub const fn clock_mode(&self) -> ClockMode {
        self.clock_mode
    }
}

/// 单步交互的性能与增量收敛预算红线（标 `#[non_exhaustive]` 支持后续扩展显存与 DrawCall 阈值）。
#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Budget {
    pub max_emitted_scopes: u32,
    pub max_measured_nodes: u32,
    pub max_steady_alloc_bytes: u64,
    pub max_stale_ids: u32,
}

impl Default for Budget {
    fn default() -> Self {
        Self {
            max_emitted_scopes: u32::MAX,
            max_measured_nodes: u32::MAX,
            max_steady_alloc_bytes: u64::MAX,
            max_stale_ids: 0,
        }
    }
}
