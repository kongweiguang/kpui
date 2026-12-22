// @author kongweiguang

//! Collision-free non-zero row key `RowKey`, deterministic bijective `NodeKey`, and `SplitMix64` permutation core.

use core::num::NonZeroU64;

/// 64-bit invertible `SplitMix64` bijective permutation.
///
/// Invariant: each shift-xor step is an invertible triangular linear map over `GF(2)`, each odd multiplication has a unique inverse mod `2^64`,
/// and `mix64(0) == 0`, so `1..=u64::MAX` maps strictly one-to-one onto `1..=u64::MAX` with zero collisions.
#[inline]
#[must_use]
pub const fn mix64(mut z: u64) -> u64 {
    z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    z ^ (z >> 31)
}

/// Non-zero persistent business row primary key (8 bytes).
///
/// Design constraint: backed by `NonZeroU64` to rule out the `0` null sentinel; bind it to a stable entity ID (e.g., file ID or Git hunk ID),
/// never a transient screen index in a sortable list, so `NodeKey::from_row` remains a lossless bijection.
#[repr(transparent)]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct RowKey(NonZeroU64);

impl RowKey {
    /// Validates and constructs a non-zero business row key; returns `None` for `0` to reject invalid empty keys.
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

    /// Returns the non-zero business key value (guaranteed `>= 1`).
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

/// Stable local logical node key under a parent within a scope (8 bytes).
///
/// Uses deterministic 64-bit `FNV-1a` and invertible `SplitMix64` instead of randomized stdlib hashing,
/// guaranteeing 100% consistency across runs, cross-platform replays, and `const` evaluation.
#[repr(transparent)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct NodeKey(pub u64);

impl NodeKey {
    /// Invalid empty node key sentinel.
    pub const INVALID: Self = Self(0);
    const FNV_OFFSET: u64 = 0xcbf2_9ce4_8422_2325;
    const FNV_PRIME: u64 = 0x0100_0000_01b3;
    const ROW_NAMESPACE_TAG: u64 = 0x9e37_79b9_7f4a_7c15;

    /// Returns whether this node key is non-zero.
    #[inline]
    #[must_use]
    pub const fn is_defined(self) -> bool {
        self.0 != 0
    }

    /// Derives a stable key from a fixed semantic name at compile time or runtime with zero hash-table overhead.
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

    /// Losslessly derives a virtual row container's stable node key from a persistent `RowKey`.
    ///
    /// Proof: `row.value() != 0` and `mix64` is a 64-bit bijection with `mix64(0) == 0`, so `permuted != 0`.
    /// Applying XOR with namespace tag `T = ROW_NAMESPACE_TAG` yields `0` only when `permuted == T`;
    /// remapping that single point to `T` (since `permuted != 0` implies `permuted ^ T != T`) guarantees zero collisions and non-zero output across all `2^64 - 1` `RowKey` values.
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

    /// Deterministically mixes a sub-index into the parent key via `SplitMix64` for fixed sub-parts inside composite widgets.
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

    #[test]
    fn golden_hex_identity_vectors_lock_mix64_from_str_from_row_and_child() {
        assert_eq!(mix64(0), 0x0000_0000_0000_0000);
        assert_eq!(mix64(1), 0x5692_161d_100b_05e5);
        assert_eq!(mix64(0x9e37_79b9_7f4a_7c15), 0xe220_a839_7b1d_cdaf);

        assert_eq!(NodeKey::from_str("").0, 0xcbf2_9ce4_8422_2325);
        let save_btn = NodeKey::from_str("workbench/save_btn");
        assert_eq!(save_btn.0, 0xe469_3727_0fdf_0941);
        assert_eq!(NodeKey::from_str("counter/root").0, 0xc271_9412_7f8b_fad4);

        let row_1 = RowKey::new(1).unwrap();
        let row_42 = RowKey::new(42).unwrap();
        assert_eq!(NodeKey::from_row(row_1).0, 0xc8a5_6fa4_6f41_79f0);
        assert_eq!(NodeKey::from_row(row_42).0, 0x396e_939e_ab38_0a37);

        assert_eq!(save_btn.child(0).0, 0xbbc8_1899_eb57_d6c3);
        assert_eq!(save_btn.child(1).0, 0x88bb_ccbb_4dc8_8f16);
    }
}
