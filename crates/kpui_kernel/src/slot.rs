// @author kongweiguang

use kpui_types::{ActionId, NodeKey, StyleId};

/// 声明式节点原语枚举（编码于 `Slot.kind: u16`）。
#[repr(u16)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SlotKind {
    Container = 0,
    Text = 1,
    Icon = 2,
    SubScope = 3,
    VirtualList = 4,
    Canvas = 5,
    ExternalSurface = 6,
}

/// 声明式 UI 槽位（严格 32 Bytes，纯整型无任何 Padding 或浮点字段）。
/// 设计约束：半条 64B CPU 缓存行精确容纳 1 个槽位；纯整数表示彻底避开浮点 `NaN` / `-0.0`
/// 及未初始化结构体填充字节对块级相等判定的干扰。
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Slot {
    pub key: NodeKey,
    pub style: StyleId,
    pub payload: u32,
    pub first_child: u32,
    pub next_sibling: u32,
    pub binding: u32,
    pub kind: u16,
    pub flags: u16,
}

impl Slot {
    pub const NONE_INDEX: u32 = u32::MAX;

    /// 构造默认叶子或空容器槽位，`first_child` 与 `next_sibling` 初始化为 `NONE_INDEX` 哨兵。
    #[inline]
    pub const fn new(key: NodeKey, kind: SlotKind, style: StyleId) -> Self {
        Self {
            key,
            style,
            payload: 0,
            first_child: Self::NONE_INDEX,
            next_sibling: Self::NONE_INDEX,
            binding: Self::NONE_INDEX,
            kind: kind as u16,
            flags: 0,
        }
    }
}

/// 分页槽池块描述符（12 Bytes），定位某个 `ScopeId` 在 `64 KiB` 页池中的独立连续区间。
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ChunkHandle {
    pub page: u32,
    pub offset: u16,
    pub len: u16,
    pub cap_class: u8,
    pub flags: u8,
    pub reserved: u16,
}

impl ChunkHandle {
    pub const EMPTY: Self = Self {
        page: u32::MAX,
        offset: 0,
        len: 0,
        cap_class: 0,
        flags: 0,
        reserved: 0,
    };
}

/// 无闭包事件动作绑定（严格 16 Bytes）。
/// 设计约束：替代每节点 `Box<dyn Fn>` 堆分配；派发时比对 `owner_generation` 拦截已销毁组件的过期点击。
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ActionBinding {
    pub action: ActionId,
    pub owner_generation: u32,
    pub payload: u64,
}

/// 高频表现层信号直通绑定（严格 16 Bytes），用于 240Hz 动画/光标闪烁绕过组件树与布局重算。
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PropBinding {
    pub signal: u32,
    pub target_node: u32,
    pub generation: u32,
    pub property: u16,
    pub flags: u16,
}

const _: () = {
    assert!(size_of::<Slot>() == 32);
    assert!(align_of::<Slot>() == 8);
    assert!(size_of::<ChunkHandle>() == 12);
    assert!(size_of::<ActionBinding>() == 16);
    assert!(size_of::<PropBinding>() == 16);
};
