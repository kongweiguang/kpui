// @author kongweiguang

//! 可序列化多面板分屏与标签页停靠组件族（无内部 Cargo Feature，按需链接）。

use kpui_types::ScopeId;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SplitAxis {
    Horizontal,
    Vertical,
}

/// 停靠面板标签描述符：仅持有目标业务面板的持久 `ScopeId`，分屏拖拽重排期间面板内部状态零重建。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DockTab {
    pub panel_scope: ScopeId,
    pub title_id: u32,
}
