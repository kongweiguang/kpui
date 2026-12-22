// @author kongweiguang

use core::num::NonZeroU32;

/// 将 32 位槽索引与非零 32 位代际打包为 64 位句柄，使得 `0` 可安全充当空句柄哨兵，
/// 同时在 O(1) 时间内拦截已卸载槽位的悬垂访问（对应诊断码 `KUI010`）。
#[inline]
const fn pack_generational(index: u32, generation: NonZeroU32) -> u64 {
    ((generation.get() as u64) << 32) | (index as u64)
}

/// 挂载组件作用域代际句柄（8 Bytes）。
#[repr(transparent)]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct ScopeId(u64);

impl ScopeId {
    pub const INVALID: Self = Self(0);

    /// 用槽位下标与非零代际构造有效作用域句柄。
    #[inline]
    pub const fn new(index: u32, generation: NonZeroU32) -> Self {
        Self(pack_generational(index, generation))
    }

    #[inline]
    pub const fn is_valid(self) -> bool {
        self.0 != 0
    }

    #[inline]
    pub const fn index(self) -> u32 {
        self.0 as u32
    }

    #[inline]
    pub const fn generation(self) -> u32 {
        (self.0 >> 32) as u32
    }
}

/// 存活渲染节点物理存储代际句柄（8 Bytes）。
#[repr(transparent)]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct NodeId(u64);

impl NodeId {
    pub const INVALID: Self = Self(0);

    /// 构造带代际保护的节点存储句柄，防止节点回收复用后旧事件误命中新节点。
    #[inline]
    pub const fn new(index: u32, generation: NonZeroU32) -> Self {
        Self(pack_generational(index, generation))
    }

    #[inline]
    pub const fn is_valid(self) -> bool {
        self.0 != 0
    }

    #[inline]
    pub const fn index(self) -> u32 {
        self.0 as u32
    }

    #[inline]
    pub const fn generation(self) -> u32 {
        (self.0 >> 32) as u32
    }
}

/// 业务模型持久行主键（8 Bytes）。
/// 设计约束：必须绑定业务实体自身稳定标识（如文件 ID、Git 行块 ID），严禁传入可排序列表的临时屏幕行号。
#[repr(transparent)]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct RowKey(pub u64);

/// 作用域内稳定逻辑节点键（8 Bytes）。
/// 采用确定性 64-bit FNV-1a 而非标准库随机种子哈希，保证跨运行、跨平台回放与编译期常量构造 100% 一致。
#[repr(transparent)]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct NodeKey(pub u64);

impl NodeKey {
    const FNV_OFFSET: u64 = 0xcbf2_9ce4_8422_2325;
    const FNV_PRIME: u64 = 0x0100_0000_01b3;

    /// 在编译期或运行期从固定语义名称生成稳定键，零运行时哈希表开销。
    pub const fn from_str(name: &str) -> Self {
        let bytes = name.as_bytes();
        let mut hash = Self::FNV_OFFSET;
        let mut i = 0;
        while i < bytes.len() {
            hash ^= bytes[i] as u64;
            hash = hash.wrapping_mul(Self::FNV_PRIME);
            i += 1;
        }
        Self(if hash == 0 { 1 } else { hash })
    }

    /// 由业务持久 `RowKey` 派生虚拟行容器的稳定节点键，确保排序/过滤时不串台。
    #[inline]
    pub const fn from_row(row: RowKey) -> Self {
        let mixed = row.0 ^ 0x9e37_79b9_7f4a_7c15;
        Self(if mixed == 0 { 1 } else { mixed })
    }

    /// 在父键基础上确定性混入子序号，用于复合控件内部固定子部件命名。
    #[inline]
    pub const fn child(self, sub_id: u64) -> Self {
        let mut h = self.0 ^ sub_id;
        h = h.wrapping_mul(Self::FNV_PRIME);
        Self(if h == 0 { 1 } else { h })
    }
}

#[repr(transparent)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct StyleId(pub u32);

#[repr(transparent)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct ActionId(pub u32);

#[repr(transparent)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct TopicId(pub u32);

#[repr(transparent)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct AssetId(pub u32);

const _: () = {
    assert!(size_of::<ScopeId>() == 8);
    assert!(size_of::<NodeId>() == 8);
    assert!(size_of::<NodeKey>() == 8);
    assert!(size_of::<RowKey>() == 8);
};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn generational_ids_preserve_index_and_generation() {
        let g = NonZeroU32::new(7).unwrap();
        let scope = ScopeId::new(42, g);
        assert!(scope.is_valid());
        assert_eq!(scope.index(), 42);
        assert_eq!(scope.generation(), 7);
        assert!(!ScopeId::INVALID.is_valid());
    }

    #[test]
    fn node_key_const_hash_is_deterministic_and_nonzero() {
        const SAVE_BTN: NodeKey = NodeKey::from_str("workbench/save_btn");
        assert_eq!(SAVE_BTN, NodeKey::from_str("workbench/save_btn"));
        assert_ne!(SAVE_BTN, NodeKey::from_str("workbench/close_btn"));
        assert_ne!(SAVE_BTN.0, 0);
    }
}
