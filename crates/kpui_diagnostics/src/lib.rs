// @author kongweiguang

//! AI Agent 原生因果几何诊断引擎（`KUI001`–`KUI015`）与极省 Token 的 `@rev` 扁平语义快照导出器。

/// 十五项标准静态与运行期 UI 诊断码（标 `#[non_exhaustive]` 供未来扩展新规则）。
#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum DiagCode {
    /// `KUI001`: 同一父节点下出现重复兄弟 `NodeKey`。
    DuplicateSiblingKey,
    /// `KUI002`: 出现 `NaN`、`Inf` 或负尺寸几何包围盒。
    NonFiniteGeometry,
    /// `KUI003`: 非滚动容器发生非预期越界溢出。
    UnexpectedOverflow,
    /// `KUI004`: 未开启省略号的文本被父容器意外裁切。
    UnintentionalTextClip,
    /// `KUI005`: 交互控件经裁剪后有效点击面积为 0。
    EmptyInteractiveHitbox,
    /// `KUI006`: 同层兄弟交互热区存在歧义重叠。
    OverlappingHitboxes,
    /// `KUI007`: 可点击目标有效尺寸低于最小人体工学/自动化阈值。
    UndersizedHitTarget,
    /// `KUI008`: 交互控件缺失可读文本与无障碍名称。
    MissingAccessibleName,
    /// `KUI009`: 可获焦控件无法通过键盘导航到达。
    UnreachableFocusTarget,
    /// `KUI010`: 访问了已回收失效的代际句柄。
    StaleGenerationalHandle,
    /// `KUI011`: 布局求解出现循环依赖或未能收敛。
    LayoutConvergenceFailure,
    /// `KUI012`: 空闲窗口残留持续帧唤醒请求。
    IdleWakeupLeak,
    /// `KUI013`: 单次局部变更引发过大的 `Scope` 重建。
    ExcessiveScopeRebuild,
    /// `KUI014`: 虚拟化集合触发了超出视口预算的扫描。
    UnboundedVirtualScan,
    /// `KUI015`: 增量渲染状态与全量重建 `FullRebuild` 存在偏差。
    IncrementalDivergence,
}

impl DiagCode {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::DuplicateSiblingKey => "KUI001",
            Self::NonFiniteGeometry => "KUI002",
            Self::UnexpectedOverflow => "KUI003",
            Self::UnintentionalTextClip => "KUI004",
            Self::EmptyInteractiveHitbox => "KUI005",
            Self::OverlappingHitboxes => "KUI006",
            Self::UndersizedHitTarget => "KUI007",
            Self::MissingAccessibleName => "KUI008",
            Self::UnreachableFocusTarget => "KUI009",
            Self::StaleGenerationalHandle => "KUI010",
            Self::LayoutConvergenceFailure => "KUI011",
            Self::IdleWakeupLeak => "KUI012",
            Self::ExcessiveScopeRebuild => "KUI013",
            Self::UnboundedVirtualScan => "KUI014",
            Self::IncrementalDivergence => "KUI015",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Severity {
    Error,
    Warning,
    PerfWarning,
}

/// 节点在 Rust 源码中的声明位置（通过 `#[track_caller]` 零宏成本捕获，供 Agent 直接定位修复行）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SourceSite {
    pub file: &'static str,
    pub line: u32,
}

impl SourceSite {
    #[track_caller]
    #[must_use]
    pub const fn capture() -> Self {
        let loc = core::panic::Location::caller();
        Self {
            file: loc.file(),
            line: loc.line(),
        }
    }
}

/// 携带父链罪魁约束的因果诊断条目。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Diagnostic {
    pub code: DiagCode,
    pub severity: Severity,
    pub node_path: String,
    pub site: SourceSite,
    pub message: String,
    pub causal_parent_constraint: Option<String>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn source_site_captures_caller_location_and_stable_code() {
        let site = SourceSite::capture();
        assert!(site.file.contains("kpui_diagnostics"));
        assert!(site.line > 0);
        assert_eq!(DiagCode::IncrementalDivergence.as_str(), "KUI015");
    }
}
