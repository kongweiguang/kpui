// @author kongweiguang

//! Collision-free nonzero row keys, deterministic node identities, and sibling namespace keys.

use core::num::NonZeroU64;

/// 64-bit invertible `SplitMix64` bijective permutation.
///
/// Each shift-xor step is invertible over `GF(2)`, each odd multiplication is invertible modulo `2^64`,
/// and `mix64(0) == 0`, so nonzero inputs remain nonzero with zero collisions.
#[inline]
#[must_use]
pub const fn mix64(mut z: u64) -> u64 {
    z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    z ^ (z >> 31)
}

/// Nonzero persistent business row primary key (8 bytes).
///
/// Bind this to a stable entity identifier rather than a transient screen index so row identity survives sorting and insertion.
#[repr(transparent)]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct RowKey(NonZeroU64);

impl RowKey {
    /// Validates and constructs a nonzero business row key; returns `None` for `0`.
    #[inline]
    #[must_use]
    pub const fn new(raw: u64) -> Option<Self> {
        match NonZeroU64::new(raw) {
            Some(nz) => Some(Self(nz)),
            None => None,
        }
    }

    /// Zero-cost constructor from an already validated `NonZeroU64`.
    #[inline]
    #[must_use]
    pub const fn from_non_zero(nz: NonZeroU64) -> Self {
        Self(nz)
    }

    /// Compatibility alias for `from_non_zero`.
    #[inline]
    #[must_use]
    pub const fn from_nonzero(nz: NonZeroU64) -> Self {
        Self(nz)
    }

    /// Returns the nonzero business key value.
    #[inline]
    #[must_use]
    pub const fn value(self) -> u64 {
        self.0.get()
    }

    /// Extracts the inner `NonZeroU64`.
    #[inline]
    #[must_use]
    pub const fn get(self) -> NonZeroU64 {
        self.0
    }
}

/// Stable local logical node key under a parent within a scope.
///
/// The explicit row namespace bit prevents semantic names and persistent row identities from intersecting.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct LocalNodeKey {
    pub key: NodeKey,
    pub is_row_keyed: bool,
}

impl LocalNodeKey {
    /// Constructs a semantic namespace key.
    #[inline]
    #[must_use]
    pub const fn semantic(key: NodeKey) -> Self {
        Self {
            key,
            is_row_keyed: false,
        }
    }

    /// Constructs a persistent row namespace key.
    #[inline]
    #[must_use]
    pub const fn row(row: RowKey) -> Self {
        Self {
            key: NodeKey::from_row(row),
            is_row_keyed: true,
        }
    }

    /// Returns whether the underlying node key is defined.
    #[inline]
    #[must_use]
    pub const fn is_defined(self) -> bool {
        self.key.is_defined()
    }
}

/// Stable local logical node key, derived from semantic names or persistent rows.
#[repr(transparent)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct NodeKey(pub u64);

impl NodeKey {
    /// Invalid empty node key sentinel.
    pub const INVALID: Self = Self(0);
    const FNV_OFFSET: u64 = 0xcbf2_9ce4_8422_2325;
    const FNV_PRIME: u64 = 0x0100_0000_01b3;
    const ROW_NAMESPACE_TAG: u64 = 0x9e37_79b9_7f4a_7c15;

    /// Returns whether this node key is nonzero.
    #[inline]
    #[must_use]
    pub const fn is_defined(self) -> bool {
        self.0 != 0
    }

    /// Derives a stable key from a fixed semantic name using deterministic FNV-1a.
    #[must_use]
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

    /// Losslessly derives a virtual row container key from a persistent `RowKey`.
    ///
    /// `mix64` is a bijection preserving zero, and the tagged zero result is remapped to the sole omitted nonzero value.
    #[inline]
    #[must_use]
    pub const fn from_row(row: RowKey) -> Self {
        let permuted = mix64(row.value());
        let tagged = permuted ^ Self::ROW_NAMESPACE_TAG;
        Self(if tagged == 0 {
            Self::ROW_NAMESPACE_TAG
        } else {
            tagged
        })
    }

    /// Deterministically mixes a sub-index into the parent key for fixed sub-parts inside composite widgets.
    #[inline]
    #[must_use]
    pub const fn child(self, sub_id: u64) -> Self {
        let combined = self
            .0
            .wrapping_add(Self::ROW_NAMESPACE_TAG)
            .wrapping_add(mix64(sub_id));
        let mixed = mix64(combined);
        Self(if mixed == 0 { 1 } else { mixed })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Locks semantic, row, and child key hashes to the architecture vectors.
    #[test]
    fn normative_golden_vectors_lock_semantic_row_and_child_keys() {
        assert_eq!(NodeKey::from_str("").0, 0xcbf2_9ce4_8422_2325);
        assert_eq!(NodeKey::from_str("root").0, 0xa354_fd1f_f0c4_67c5);
        assert_eq!(NodeKey::from_str("label").0, 0x39f7_fcec_8fcb_623d);
        assert_eq!(NodeKey::from_str("inc_btn").0, 0xbed0_6c80_d4f9_fb50);
        assert_eq!(
            NodeKey::from_row(RowKey::new(1).unwrap()).0,
            0xc8a5_6fa4_6f41_79f0
        );
        assert_eq!(
            NodeKey::from_row(RowKey::new(2).unwrap()).0,
            0x45e5_412e_4561_689f
        );
        assert_eq!(
            NodeKey::from_row(RowKey::new(0x9e37_79b9_7f4a_7c14).unwrap()).0,
            0x7aee_08ce_642f_5035
        );
        assert_eq!(
            NodeKey::from_row(RowKey::new(0x9e37_79b9_7f4a_7c15).unwrap()).0,
            0x7c17_d180_0457_b1ba
        );
        let root = NodeKey::from_str("root");
        assert_eq!(root.child(0).0, 0xaba5_581d_dc72_31d7);
        assert_eq!(root.child(1).0, 0x1565_7aeb_3e54_6442);
    }

    /// Keeps preexisting names and permutation outputs stable.
    #[test]
    fn existing_save_button_counter_and_mix_vectors_remain_stable() {
        assert_eq!(mix64(0), 0);
        assert_eq!(mix64(1), 0x5692_161d_100b_05e5);
        assert_eq!(mix64(0x9e37_79b9_7f4a_7c15), 0xe220_a839_7b1d_cdaf);
        let save_btn = NodeKey::from_str("workbench/save_btn");
        assert_eq!(save_btn.0, 0xe469_3727_0fdf_0941);
        assert_eq!(NodeKey::from_str("counter/root").0, 0xc271_9412_7f8b_fad4);
        assert_eq!(save_btn.child(0).0, 0xbbc8_1899_eb57_d6c3);
        assert_eq!(save_btn.child(1).0, 0x88bb_ccbb_4dc8_8f16);
    }

    /// Ensures semantic and row identities remain distinct in one sibling namespace.
    #[test]
    fn local_node_key_preserves_semantic_and_row_namespaces() {
        let row = RowKey::new(42).unwrap();
        assert!(RowKey::new(0).is_none());
        let semantic = LocalNodeKey::semantic(NodeKey::from_row(row));
        let keyed_row = LocalNodeKey::row(row);
        assert_ne!(semantic, keyed_row);
        assert!(semantic.is_defined());
        assert!(keyed_row.is_defined());
        assert!(!LocalNodeKey::semantic(NodeKey::INVALID).is_defined());
        assert_eq!(RowKey::from_nonzero(row.get()), row);
        assert_eq!(RowKey::from_non_zero(row.get()), row);
    }
}
