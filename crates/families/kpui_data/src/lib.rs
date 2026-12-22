// @author kongweiguang

//! 百万节点扁平投影虚拟树（`VirtualTree`）与高性能固定列数据表格组件族。

use kpui_types::{AssetId, RowKey};

/// 树节点扁平可见行投影（避免为折叠目录创建未挂载 UI 节点）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FlatTreeEntry {
    pub key: RowKey,
    pub icon: AssetId,
    pub depth: u16,
    pub expanded: bool,
    pub has_children: bool,
}
