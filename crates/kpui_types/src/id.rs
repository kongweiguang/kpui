// @author kongweiguang

//! Quad generational handles, collision-free `RowKey` bijective node keys, and monotonic revision stamps.

mod keys;

use core::num::NonZeroU32;
pub use keys::{NodeKey, RowKey, mix64};

/// Packs a 32-bit slot index and non-zero 32-bit generation into a 64-bit handle so `0` acts as the null sentinel
/// while rejecting dangling accesses to recycled slots in O(1) time (diagnostic `KUI010`).
#[inline]
const fn pack_generational(index: u32, generation: NonZeroU32) -> u64 {
    ((generation.get() as u64) << 32) | (index as u64)
}

/// Computes the next non-zero generation number when recycling a slot.
///
/// Rationale (prevents ABA resurrection): wrapping from `u32::MAX` back to `1` would let stale handles collide with newly allocated objects;
/// returning `None` at `u32::MAX` permanently retires the physical slot so a fresh index is allocated instead.
#[inline]
#[must_use]
pub const fn next_generation(current: u32) -> Option<u32> {
    if current == u32::MAX {
        None
    } else if current == 0 {
        Some(1)
    } else {
        Some(current + 1)
    }
}

/// Generational handle for a mounted component scope (8 bytes).
#[repr(transparent)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct ScopeId(u64);

impl ScopeId {
    /// Undefined empty scope sentinel.
    pub const INVALID: Self = Self(0);

    /// Constructs a scope handle from a slot index and non-zero generation, avoiding raw pointers or infectious `Rc` refcounting.
    #[inline]
    #[must_use]
    pub const fn new(index: u32, generation: NonZeroU32) -> Self {
        Self(pack_generational(index, generation))
    }

    /// Returns whether the handle is a non-zero sentinel; true liveness still requires checking generation equality in the owning Arena.
    #[inline]
    #[must_use]
    pub const fn is_defined(self) -> bool {
        self.0 != 0
    }

    /// Alias for `is_defined`: checks only the non-zero sentinel.
    #[inline]
    #[must_use]
    pub const fn is_valid(self) -> bool {
        self.is_defined()
    }

    /// Extracts the lower 32-bit physical slot index.
    #[inline]
    #[must_use]
    pub const fn index(self) -> u32 {
        self.0 as u32
    }

    /// Extracts the upper 32-bit generation number (`0` for the null sentinel).
    #[inline]
    #[must_use]
    pub const fn generation(self) -> u32 {
        (self.0 >> 32) as u32
    }

    /// Returns the full 64-bit packed representation for compact serialization or closure-free action payloads.
    #[inline]
    #[must_use]
    pub const fn raw(self) -> u64 {
        self.0
    }
}

/// Generational handle for a live render node storage slot (8 bytes).
#[repr(transparent)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct NodeId(u64);

impl NodeId {
    /// Undefined empty node sentinel.
    pub const INVALID: Self = Self(0);

    /// Constructs a generation-guarded node handle so stale events cannot hit a newly reused slot.
    #[inline]
    #[must_use]
    pub const fn new(index: u32, generation: NonZeroU32) -> Self {
        Self(pack_generational(index, generation))
    }

    /// Returns whether the handle is a non-zero sentinel; true liveness is checked against the node Arena generation.
    #[inline]
    #[must_use]
    pub const fn is_defined(self) -> bool {
        self.0 != 0
    }

    /// Alias for `is_defined`: checks only the non-zero sentinel.
    #[inline]
    #[must_use]
    pub const fn is_valid(self) -> bool {
        self.is_defined()
    }

    /// Extracts the lower 32-bit physical slot index.
    #[inline]
    #[must_use]
    pub const fn index(self) -> u32 {
        self.0 as u32
    }

    /// Extracts the upper 32-bit generation number.
    #[inline]
    #[must_use]
    pub const fn generation(self) -> u32 {
        (self.0 >> 32) as u32
    }

    /// Returns the full 64-bit packed representation.
    #[inline]
    #[must_use]
    pub const fn raw(self) -> u64 {
        self.0
    }
}

/// Generational handle for an event action route (8 bytes).
///
/// Rationale: encodes both the route slot index and receiver generation inside the 16-byte `ActionBinding`,
/// closing the old vulnerability where storing only `owner_generation` without `owner_index` permitted cross-component mis-dispatch.
#[repr(transparent)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct RouteId(u64);

impl RouteId {
    /// Unbound empty route sentinel.
    pub const INVALID: Self = Self(0);

    /// Constructs a generation-guarded action route handle from a table index and non-zero generation.
    #[inline]
    #[must_use]
    pub const fn new(index: u32, generation: NonZeroU32) -> Self {
        Self(pack_generational(index, generation))
    }

    /// Returns whether the route handle is non-zero.
    #[inline]
    #[must_use]
    pub const fn is_defined(self) -> bool {
        self.0 != 0
    }

    /// Extracts the 32-bit route table index.
    #[inline]
    #[must_use]
    pub const fn index(self) -> u32 {
        self.0 as u32
    }

    /// Extracts the 32-bit generation number.
    #[inline]
    #[must_use]
    pub const fn generation(self) -> u32 {
        (self.0 >> 32) as u32
    }

    /// Returns the full 64-bit packed representation.
    #[inline]
    #[must_use]
    pub const fn raw(self) -> u64 {
        self.0
    }
}

/// Generational handle for a high-frequency presentation signal source (8 bytes).
///
/// Rationale: direct `PropBinding` animations bypass the regular `Emit` phase, so the signal handle must carry a 32-bit generation
/// to prevent stale bindings from overwriting a newly recycled signal slot after unmount.
#[repr(transparent)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct SignalId(u64);

impl SignalId {
    /// Unbound empty signal sentinel.
    pub const INVALID: Self = Self(0);

    /// Constructs a generation-guarded presentation signal handle.
    #[inline]
    #[must_use]
    pub const fn new(index: u32, generation: NonZeroU32) -> Self {
        Self(pack_generational(index, generation))
    }

    /// Returns whether the signal handle is non-zero.
    #[inline]
    #[must_use]
    pub const fn is_defined(self) -> bool {
        self.0 != 0
    }

    /// Extracts the 32-bit signal table index.
    #[inline]
    #[must_use]
    pub const fn index(self) -> u32 {
        self.0 as u32
    }

    /// Extracts the 32-bit generation number.
    #[inline]
    #[must_use]
    pub const fn generation(self) -> u32 {
        (self.0 >> 32) as u32
    }

    /// Returns the full 64-bit packed representation.
    #[inline]
    #[must_use]
    pub const fn raw(self) -> u64 {
        self.0
    }
}

/// Monotonically increasing state and resource version stamp (8 bytes) for cache invalidation, cross-thread snapshot publishing, and plugin delta continuity checks.
#[repr(transparent)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Revision(pub u64);

impl Revision {
    /// Uninitialized zero revision sentinel.
    pub const ZERO: Self = Self(0);
    /// First committed valid revision.
    pub const INITIAL: Self = Self(1);

    /// Saturates to the next revision, preventing `u64` wraparound from breaking monotonic ordering.
    #[inline]
    #[must_use]
    pub const fn next(self) -> Self {
        Self(self.0.saturating_add(1))
    }

    /// Returns the underlying 64-bit unsigned revision number.
    #[inline]
    #[must_use]
    pub const fn get(self) -> u64 {
        self.0
    }
}

/// Full-width 32-bit handle into the retained scene transform table (eliminating 16-bit packing truncation risk).
#[repr(transparent)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct TransformId(pub u32);

impl TransformId {
    /// Reserved slot for the identity transform (index `0`).
    pub const IDENTITY: Self = Self(0);
}

/// Full-width 32-bit handle into the retained scene clip table (eliminating 14-bit packing truncation that causes cross-subtree clip leakage).
#[repr(transparent)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct ClipId(pub u32);

impl ClipId {
    /// Reserved slot for no clipping constraint (index `0`).
    pub const NONE: Self = Self(0);
}

/// Stable logical glyph cache identifier (8 bytes), decoupled from physical atlas UV pages to survive atlas eviction and repacking.
#[repr(transparent)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct GlyphCacheId(pub u64);

impl GlyphCacheId {
    /// Empty glyph cache sentinel.
    pub const INVALID: Self = Self(0);
}

/// Compact 32-bit flyweight `StyleTable` handle (stored inside each 32-byte `Slot`).
#[repr(transparent)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct StyleId(pub u32);

impl StyleId {
    /// Default style slot reserved at index `0` in every `StyleTable` instance.
    pub const DEFAULT: Self = Self(0);
}

/// Fine-grained action descriptor handle.
#[repr(transparent)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct ActionId(pub u32);

/// Data-oriented state subscription topic handle (replaces closure observer lists).
#[repr(transparent)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct TopicId(pub u32);

impl TopicId {
    /// Coarse-grained full-invalidation topic triggered when a reducer mutates state without declaring narrow topics.
    pub const ALL: Self = Self(0);
}

/// Handle into the static icon, texture, or built-in font asset table.
#[repr(transparent)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct AssetId(pub u32);

const _: () = {
    assert!(size_of::<ScopeId>() == 8);
    assert!(size_of::<NodeId>() == 8);
    assert!(size_of::<RouteId>() == 8);
    assert!(size_of::<SignalId>() == 8);
    assert!(size_of::<NodeKey>() == 8);
    assert!(size_of::<RowKey>() == 8);
    assert!(size_of::<Revision>() == 8);
    assert!(size_of::<GlyphCacheId>() == 8);
    assert!(size_of::<TransformId>() == 4);
    assert!(size_of::<ClipId>() == 4);
};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn generational_ids_preserve_index_generation_and_retire_at_u32_max() {
        let g = NonZeroU32::new(7).unwrap();
        let scope = ScopeId::new(42, g);
        let route = RouteId::new(9, g);
        let signal = SignalId::new(15, g);
        assert!(scope.is_defined());
        assert_eq!(scope.index(), 42);
        assert_eq!(scope.generation(), 7);
        assert!(route.is_defined());
        assert_eq!(route.index(), 9);
        assert!(signal.is_defined());
        assert_eq!(signal.index(), 15);
        assert!(!ScopeId::INVALID.is_defined());
        assert!(!RouteId::INVALID.is_defined());
        assert!(!SignalId::INVALID.is_defined());

        assert_eq!(next_generation(0), Some(1));
        assert_eq!(next_generation(1), Some(2));
        assert_eq!(next_generation(u32::MAX - 1), Some(u32::MAX));
        assert_eq!(next_generation(u32::MAX), None);
    }

    #[test]
    fn row_key_rejects_zero_and_from_row_never_collides_audit_counterexample() {
        assert!(RowKey::new(0).is_none());
        let r1 = RowKey::new(0x9e37_79b9_7f4a_7c15).unwrap();
        let r2 = RowKey::new(0x9e37_79b9_7f4a_7c14).unwrap();
        let k1 = NodeKey::from_row(r1);
        let k2 = NodeKey::from_row(r2);
        assert_ne!(k1, k2);
        assert!(k1.is_defined());
        assert!(k2.is_defined());
    }

    #[test]
    fn node_key_const_hash_and_child_derivation_are_deterministic() {
        const SAVE_BTN: NodeKey = NodeKey::from_str("workbench/save_btn");
        assert_eq!(SAVE_BTN, NodeKey::from_str("workbench/save_btn"));
        assert_ne!(SAVE_BTN, NodeKey::from_str("workbench/close_btn"));
        assert!(SAVE_BTN.is_defined());
        assert_ne!(SAVE_BTN.child(0), SAVE_BTN.child(1));
    }
}
