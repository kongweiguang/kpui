// @author kongweiguang

//! Shared opaque generational handle encoding and the stable logical glyph identifier.

use core::num::{NonZeroU32, NonZeroU64};

/// Defines the common 64-bit handle layout: a low 32-bit slot index and a high 32-bit generation.
///
/// A nonzero index with generation zero remains undefined, so raw malformed handles cannot pass sentinel checks.
macro_rules! define_generational_id {
    ($name:ident, $description:literal $(, $valid_method:ident)?) => {
        #[doc = concat!("Generational handle for ", $description, " (8 bytes).")]
        #[repr(transparent)]
        #[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
        pub struct $name(u64);

        impl $name {
            /// Undefined empty handle sentinel.
            pub const INVALID: Self = Self(0);

            /// Packs a slot index and a nonzero generation into the opaque handle.
            #[inline]
            #[must_use]
            pub const fn new(index: u32, generation: NonZeroU32) -> Self {
                Self(((generation.get() as u64) << 32) | (index as u64))
            }

            /// Constructs a handle from its packed representation without claiming arena liveness.
            #[inline]
            #[must_use]
            pub const fn from_raw(raw: u64) -> Self {
                Self(raw)
            }

            /// Returns whether the packed handle contains a nonzero generation.
            #[inline]
            #[must_use]
            pub const fn is_defined(self) -> bool {
                (self.0 >> 32) != 0
            }

            $(
                /// Alias for `is_defined`; arena liveness still requires an owner check.
                #[inline]
                #[must_use]
                pub const fn $valid_method(self) -> bool {
                    self.is_defined()
                }
            )?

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

            /// Returns the packed 64-bit representation.
            #[inline]
            #[must_use]
            pub const fn raw(self) -> u64 {
                self.0
            }
        }
    };
}

define_generational_id!(ScopeId, "a mounted component scope", is_valid);
define_generational_id!(NodeId, "a retained render node", is_valid);
define_generational_id!(RouteId, "an event action route");
define_generational_id!(SignalId, "a presentation signal source");
define_generational_id!(WindowId, "a platform window");
define_generational_id!(PopupId, "a platform popup");
define_generational_id!(SurfaceId, "a render surface");

/// Stable logical glyph cache identifier, independent of physical atlas pages.
#[repr(transparent)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct GlyphCacheId(u64);

impl GlyphCacheId {
    /// Empty glyph cache sentinel.
    pub const INVALID: Self = Self(0);

    /// Constructs a defined identifier, rejecting the reserved zero sentinel.
    #[inline]
    #[must_use]
    pub const fn new(raw: u64) -> Option<Self> {
        if raw == 0 { None } else { Some(Self(raw)) }
    }

    /// Constructs an identifier from an already validated nonzero value.
    #[inline]
    #[must_use]
    pub const fn from_nonzero(value: NonZeroU64) -> Self {
        Self(value.get())
    }

    /// Returns whether this glyph identifier is not the empty sentinel.
    #[inline]
    #[must_use]
    pub const fn is_defined(self) -> bool {
        self.0 != 0
    }

    /// Returns the underlying logical glyph identifier.
    #[inline]
    #[must_use]
    pub const fn raw(self) -> u64 {
        self.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Confirms raw handles with zero generation bits remain undefined.
    #[test]
    fn low_raw_indices_without_generation_are_undefined_for_all_handles() {
        assert_eq!(ScopeId::from_raw(1).generation(), 0);
        assert!(!ScopeId::from_raw(1).is_defined());
        assert_eq!(NodeId::from_raw(1).generation(), 0);
        assert!(!NodeId::from_raw(1).is_defined());
        assert_eq!(RouteId::from_raw(1).generation(), 0);
        assert!(!RouteId::from_raw(1).is_defined());
        assert_eq!(SignalId::from_raw(1).generation(), 0);
        assert!(!SignalId::from_raw(1).is_defined());
        assert_eq!(WindowId::from_raw(1).generation(), 0);
        assert!(!WindowId::from_raw(1).is_defined());
        assert_eq!(PopupId::from_raw(1).generation(), 0);
        assert!(!PopupId::from_raw(1).is_defined());
        assert_eq!(SurfaceId::from_raw(1).generation(), 0);
        assert!(!SurfaceId::from_raw(1).is_defined());
    }

    /// Checks runtime handle packing for the four core arena types.
    #[test]
    fn core_runtime_handles_pack_index_and_generation() {
        let generation = NonZeroU32::new(7).unwrap();
        macro_rules! assert_runtime_handle {
            ($handle:ty) => {{
                let handle = <$handle>::new(42, generation);
                assert!(handle.is_defined());
                assert_eq!(handle.index(), 42);
                assert_eq!(handle.generation(), 7);
                assert_ne!(handle.raw(), 0);
            }};
        }
        assert_runtime_handle!(ScopeId);
        assert_runtime_handle!(NodeId);
        assert_runtime_handle!(RouteId);
        assert_runtime_handle!(SignalId);
        assert!(ScopeId::new(42, generation).is_valid());
        assert!(NodeId::new(42, generation).is_valid());
    }

    /// Checks window, popup, and surface index-generation packing.
    #[test]
    fn platform_handles_pack_and_unpack_index_and_generation() {
        let generation = NonZeroU32::new(0x9abc_def0).unwrap();
        macro_rules! assert_platform_handle {
            ($handle:ty) => {{
                let handle = <$handle>::new(0x1234_5678, generation);
                assert_eq!(handle.index(), 0x1234_5678);
                assert_eq!(handle.generation(), 0x9abc_def0);
                assert!(handle.is_defined());
            }};
        }
        assert_platform_handle!(WindowId);
        assert_platform_handle!(PopupId);
        assert_platform_handle!(SurfaceId);
    }

    /// Checks nonzero glyph identifier construction and raw access.
    #[test]
    fn glyph_cache_ids_reject_zero_and_preserve_nonzero_values() {
        assert!(GlyphCacheId::new(0).is_none());
        let glyph = GlyphCacheId::new(42).unwrap();
        assert!(glyph.is_defined());
        assert_eq!(glyph.raw(), 42);
        assert_eq!(
            GlyphCacheId::from_nonzero(NonZeroU64::new(42).unwrap()),
            glyph
        );
    }
}
