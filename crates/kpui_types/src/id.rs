// @author kongweiguang

//! Opaque generational handles, deterministic identity keys, and compact resource identifiers.

use core::mem::{align_of, size_of};

mod handles;
mod keys;

pub use handles::*;
pub use keys::{LocalNodeKey, NodeKey, RowKey, mix64};

/// Computes the next non-zero generation number when recycling a slot.
///
/// Returning `None` at `u32::MAX` permanently retires the physical slot so stale handles can never be revived by wraparound.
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

/// Monotonically increasing state and resource version stamp (8 bytes).
#[repr(transparent)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Revision(pub u64);

impl Revision {
    /// Uninitialized zero revision sentinel.
    pub const ZERO: Self = Self(0);
    /// First committed valid revision.
    pub const INITIAL: Self = Self(1);

    /// Saturates to the next revision to preserve monotonic ordering.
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

/// Full-width handle into the retained scene transform table.
#[repr(transparent)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct TransformId(pub u32);

impl TransformId {
    /// Reserved slot for the identity transform (index `0`).
    pub const IDENTITY: Self = Self(0);
}

/// Full-width handle into the retained scene clip table.
#[repr(transparent)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct ClipId(pub u32);

impl ClipId {
    /// Reserved slot for no clipping constraint (index `0`).
    pub const NONE: Self = Self(0);
}

/// Compact handle for a canonical `StyleTable` entry.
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

/// Data-oriented state subscription topic handle.
#[repr(transparent)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct TopicId(pub u32);

impl TopicId {
    /// Coarse-grained full-invalidation topic triggered by undeclared state mutations.
    pub const ALL: Self = Self(0);
}

/// Handle into the static icon, texture, or built-in font asset table.
#[repr(transparent)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct AssetId(pub u32);

const _: () = {
    assert!(size_of::<ScopeId>() == 8);
    assert!(align_of::<ScopeId>() == 8);
    assert!(size_of::<NodeId>() == 8);
    assert!(align_of::<NodeId>() == 8);
    assert!(size_of::<RouteId>() == 8);
    assert!(align_of::<RouteId>() == 8);
    assert!(size_of::<SignalId>() == 8);
    assert!(align_of::<SignalId>() == 8);
    assert!(size_of::<WindowId>() == 8);
    assert!(align_of::<WindowId>() == 8);
    assert!(size_of::<PopupId>() == 8);
    assert!(align_of::<PopupId>() == 8);
    assert!(size_of::<SurfaceId>() == 8);
    assert!(align_of::<SurfaceId>() == 8);
    assert!(size_of::<NodeKey>() == 8);
    assert!(align_of::<NodeKey>() == 8);
    assert!(size_of::<RowKey>() == 8);
    assert!(align_of::<RowKey>() == 8);
    assert!(size_of::<LocalNodeKey>() == 16);
    assert!(align_of::<LocalNodeKey>() == 8);
    assert!(size_of::<Revision>() == 8);
    assert!(align_of::<Revision>() == 8);
    assert!(size_of::<GlyphCacheId>() == 8);
    assert!(align_of::<GlyphCacheId>() == 8);
    assert!(size_of::<TransformId>() == 4);
    assert!(align_of::<TransformId>() == 4);
    assert!(size_of::<ClipId>() == 4);
    assert!(align_of::<ClipId>() == 4);
    assert!(size_of::<StyleId>() == 4);
    assert!(align_of::<StyleId>() == 4);
    assert!(size_of::<ActionId>() == 4);
    assert!(align_of::<ActionId>() == 4);
    assert!(size_of::<TopicId>() == 4);
    assert!(align_of::<TopicId>() == 4);
    assert!(size_of::<AssetId>() == 4);
    assert!(align_of::<AssetId>() == 4);
};

#[cfg(test)]
mod tests {
    use super::*;

    /// Checks generation advancement and permanent retirement at the upper bound.
    #[test]
    fn next_generation_never_wraps_and_starts_nonzero() {
        assert_eq!(next_generation(0), Some(1));
        assert_eq!(next_generation(1), Some(2));
        assert_eq!(next_generation(u32::MAX - 1), Some(u32::MAX));
        assert_eq!(next_generation(u32::MAX), None);
    }
}
