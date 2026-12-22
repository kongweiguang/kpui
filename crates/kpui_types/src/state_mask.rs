// @author kongweiguang

//! Interaction pseudo-class bitmask, centralized invalidation lattice `DirtyFlags`, and zero-macro source anchor `SourceSite`.

/// Engine-native interaction pseudo-class bitmask (2 bytes).
///
/// Design constraint: high-frequency `:hover` and `:active` transitions update paint via idempotent `StateMask::with` and `StyleTable` lookup
/// (never non-idempotent XOR toggles), avoiding app reducers or re-running `SlotWriter`.
#[repr(transparent)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct StateMask(pub u16);

impl StateMask {
    /// No active interaction pseudo-classes.
    pub const NONE: Self = Self(0);
    /// Pointer hover state.
    pub const HOVER: Self = Self(1 << 0);
    /// Compatibility alias for `HOVER`.
    pub const HOVERED: Self = Self::HOVER;
    /// Pointer or keyboard pressed/active state.
    pub const ACTIVE: Self = Self(1 << 1);
    /// Logical focus owner state.
    pub const FOCUSED: Self = Self(1 << 2);
    /// Focus ring visible state triggered by keyboard navigation.
    pub const FOCUS_VISIBLE: Self = Self(1 << 3);
    /// List or tab selected state.
    pub const SELECTED: Self = Self(1 << 4);
    /// Checkbox or switch checked state.
    pub const CHECKED: Self = Self(1 << 5);
    /// Disabled non-interactive state.
    pub const DISABLED: Self = Self(1 << 6);
    /// Tree node or disclosure expanded state.
    pub const EXPANDED: Self = Self(1 << 7);

    /// Returns whether this mask contains all bits in `flag`.
    #[inline]
    #[must_use]
    pub const fn contains(self, flag: Self) -> bool {
        (self.0 & flag.0) == flag.0
    }

    /// Idempotently sets or clears `flag`, preventing desync from duplicate enter/leave events.
    #[inline]
    #[must_use]
    pub const fn with(self, flag: Self, enabled: bool) -> Self {
        if enabled {
            Self(self.0 | flag.0)
        } else {
            Self(self.0 & !flag.0)
        }
    }
}

/// Centralized cross-phase dirty invalidation lattice (4 bytes).
///
/// Rationale: state reductions, style changes, and high-frequency `PropBinding` animations all map into the same lattice
/// so crossing a composite threshold never misses spatial hit-tree, accessibility bounds, layer isolation, or old/new damage updates.
#[repr(transparent)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct DirtyFlags(pub u32);

impl DirtyFlags {
    /// No invalidated phases.
    pub const NONE: Self = Self(0);
    /// Re-run component `SlotWriter` emission and sibling reconciliation.
    pub const EMIT: Self = Self(1 << 0);
    /// Recompute intrinsic sizes and constraint measurement.
    pub const MEASURE: Self = Self(1 << 1);
    /// Recompute local and viewport placement coordinates.
    pub const PLACE: Self = Self(1 << 2);
    /// Rebuild retained paint primitives or shading parameters.
    pub const PAINT: Self = Self(1 << 3);
    /// Update world transforms and spatial hit-test indices.
    pub const SPATIAL: Self = Self(1 << 4);
    /// Update accessibility tree, IME anchors, or `@rev` semantic snapshots.
    pub const SEMANTICS: Self = Self(1 << 5);
    /// Rebuild offscreen compositing layer isolation plan (e.g., group opacity crossing `1.0`).
    pub const COMPOSITE: Self = Self(1 << 6);
    /// Merge old and new ink bounds into the frame damage tracker.
    pub const DAMAGE: Self = Self(1 << 7);
    /// Revalidate texture page residency generations or external surface handles.
    pub const RESOURCE: Self = Self(1 << 8);

    /// Returns whether no dirty bits are set.
    #[inline]
    #[must_use]
    pub const fn is_empty(self) -> bool {
        self.0 == 0
    }

    /// Returns whether all bits in `flag` are set.
    #[inline]
    #[must_use]
    pub const fn contains(self, flag: Self) -> bool {
        (self.0 & flag.0) == flag.0
    }

    /// Returns the union of two dirty flag sets.
    #[inline]
    #[must_use]
    pub const fn union(self, other: Self) -> Self {
        Self(self.0 | other.0)
    }

    /// Idempotently sets or clears `flag`.
    #[inline]
    #[must_use]
    pub const fn with(self, flag: Self, enabled: bool) -> Self {
        if enabled {
            Self(self.0 | flag.0)
        } else {
            Self(self.0 & !flag.0)
        }
    }
}

impl core::ops::BitOr for DirtyFlags {
    type Output = Self;

    #[inline]
    fn bitor(self, rhs: Self) -> Self::Output {
        self.union(rhs)
    }
}

impl core::ops::BitOrAssign for DirtyFlags {
    #[inline]
    fn bitor_assign(&mut self, rhs: Self) {
        self.0 |= rhs.0;
    }
}

impl core::ops::BitAnd for DirtyFlags {
    type Output = Self;

    #[inline]
    fn bitand(self, rhs: Self) -> Self::Output {
        Self(self.0 & rhs.0)
    }
}

/// Exact Rust source call-site anchor (file, line, column) for a declarative node.
///
/// Rationale: placed in `kpui_types` for sharing between `SlotWriter` and `kpui_diagnostics`, allowing `#[track_caller]`
/// to unwind through arbitrary helper wrappers to the author's real declaration site without proc macros.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct SourceSite {
    pub file: &'static str,
    pub line: u32,
    pub column: u32,
}

impl SourceSite {
    /// Captures the file, line, and column of the first non-`#[track_caller]` frame with zero heap allocation.
    #[track_caller]
    #[must_use]
    pub const fn capture() -> Self {
        let loc = core::panic::Location::caller();
        Self {
            file: loc.file(),
            line: loc.line(),
            column: loc.column(),
        }
    }

    /// Constructs a synthetic source location for deterministic serialization tests.
    #[inline]
    #[must_use]
    pub const fn synthetic(file: &'static str, line: u32, column: u32) -> Self {
        Self { file, line, column }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[track_caller]
    fn nested_capture() -> SourceSite {
        SourceSite::capture()
    }

    #[test]
    fn dirty_flags_and_source_site_preserve_caller_and_idempotence() {
        let flags = DirtyFlags::PAINT
            .union(DirtyFlags::DAMAGE)
            .with(DirtyFlags::COMPOSITE, true)
            .with(DirtyFlags::PAINT, false);
        assert!(!flags.contains(DirtyFlags::PAINT));
        assert!(flags.contains(DirtyFlags::DAMAGE));
        assert!(flags.contains(DirtyFlags::COMPOSITE));

        let site = nested_capture();
        assert!(site.file.contains("state_mask.rs"));
        assert!(site.line > 0);
        assert!(site.column > 0);
    }
}
