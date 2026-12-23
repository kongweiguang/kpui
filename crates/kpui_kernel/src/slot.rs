// @author kongweiguang

//! Fixed-size integer-only slot ABI, registry-owned bound actions, and internal binding records.

use crate::payload::EmitError;
use core::mem::{align_of, size_of};
use core::num::NonZeroU64;
use kpui_types::{NodeKey, RouteId, SignalId, StyleId};

/// Number of 32-byte slots in a regular 64 KiB page.
pub const REGULAR_PAGE_SLOTS: usize = 2_048;

/// Maximum number of slots in one scope.
pub const MAX_SLOTS_PER_SCOPE: usize = u16::MAX as usize;

/// Unique owner identity attached to externally carried actions.
pub type RegistryId = NonZeroU64;

/// Declarative node primitive kind encoded in `Slot.kind`.
#[non_exhaustive]
#[repr(u16)]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum SlotKind {
    /// Layout and style container node.
    Container = 0,
    /// Text paragraph leaf node.
    Text = 1,
    /// Vector or atlas icon leaf node.
    Icon = 2,
    /// Raster image leaf node.
    Image = 3,
    /// Retained path canvas node.
    Canvas = 4,
    /// Custom rendering pass node.
    CustomPass = 5,
    /// Imported external surface node.
    ExternalSurface = 6,
    /// Stateful component mount node.
    Component = 7,
}

impl SlotKind {
    /// Decodes a raw ABI discriminant.
    #[inline]
    #[must_use]
    pub const fn from_raw(raw: u16) -> Option<Self> {
        match raw {
            0 => Some(Self::Container),
            1 => Some(Self::Text),
            2 => Some(Self::Icon),
            3 => Some(Self::Image),
            4 => Some(Self::Canvas),
            5 => Some(Self::CustomPass),
            6 => Some(Self::ExternalSurface),
            7 => Some(Self::Component),
            _ => None,
        }
    }
}

/// Orthogonal node attribute bits encoded in `Slot.flags`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct SlotFlags;

impl SlotFlags {
    /// No special flags.
    pub const NONE: u16 = 0;
    /// Key belongs to the persistent row namespace.
    pub const ROW_KEYED: u16 = 1 << 0;
    /// Slot has one or more property bindings.
    pub const HAS_PROP_BINDING: u16 = 1 << 1;
    /// Slot may receive keyboard focus.
    pub const FOCUSABLE: u16 = 1 << 2;
    /// Slot is an off-viewport overscan row.
    pub const OVERSCAN: u16 = 1 << 3;
    /// Slot may own an explicit child-scope mount.
    pub const HAS_MOUNT: u16 = 1 << 4;
}

/// Integer-only retained node record with a frozen 32-byte C layout.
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
    /// Sentinel for an absent child, sibling, or action binding.
    pub const NONE_INDEX: u32 = u32::MAX;

    /// Creates a leaf or empty container slot.
    #[inline]
    #[must_use]
    pub const fn new(key: NodeKey, kind: SlotKind, style: StyleId) -> Self {
        Self {
            key,
            style,
            payload: 0,
            first_child: Self::NONE_INDEX,
            next_sibling: Self::NONE_INDEX,
            binding: Self::NONE_INDEX,
            kind: kind as u16,
            flags: if matches!(kind, SlotKind::Container | SlotKind::Component) {
                SlotFlags::HAS_MOUNT
            } else {
                SlotFlags::NONE
            },
        }
    }
}

/// Internal physical storage handle for one slot chunk.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct ChunkHandle {
    pub(crate) pool_index: u32,
    pub(crate) pool_generation: u32,
    pub(crate) offset: u16,
    pub(crate) len: u16,
    pub(crate) cap_class: u8,
    pub(crate) storage_kind: u8,
    pub(crate) reserved: u16,
}

impl ChunkHandle {
    pub(crate) const CAP_CLASS_OVERSIZE: u8 = 10;
    pub(crate) const CAP_CLASS_EMPTY: u8 = 0xFF;
    pub(crate) const STORAGE_EMPTY: u8 = 0;
    pub(crate) const STORAGE_REGULAR_PAGE: u8 = 1;
    pub(crate) const STORAGE_OVERSIZE_BLOCK: u8 = 2;

    pub(crate) const EMPTY: Self = Self {
        pool_index: u32::MAX,
        pool_generation: 0,
        offset: 0,
        len: 0,
        cap_class: Self::CAP_CLASS_EMPTY,
        storage_kind: Self::STORAGE_EMPTY,
        reserved: 0,
    };
}

impl Default for ChunkHandle {
    fn default() -> Self {
        Self::EMPTY
    }
}

/// Registry-bound action token that cannot be lowered without an owner check.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BoundAction {
    registry_id: RegistryId,
    route: RouteId,
    payload: u64,
}

impl BoundAction {
    /// Creates a token for the registry that owns its route.
    pub(crate) const fn new(registry_id: RegistryId, route: RouteId, payload: u64) -> Self {
        Self {
            registry_id,
            route,
            payload,
        }
    }

    /// Lowers the token to its internal ABI record after verifying its owner.
    pub(crate) fn lower_for(self, expected: RegistryId) -> Result<ActionBinding, EmitError> {
        if self.registry_id != expected {
            return Err(EmitError::ForeignRegistryRoute {
                expected: Some(expected),
                actual: self.registry_id,
                site: kpui_types::SourceSite::synthetic("slot", 0, 0),
            });
        }
        Ok(ActionBinding {
            route: self.route,
            payload: self.payload,
        })
    }

    /// Returns the owning registry identifier.
    #[inline]
    #[must_use]
    pub const fn registry_id(&self) -> RegistryId {
        self.registry_id
    }

    /// Returns the generational route identifier.
    #[inline]
    #[must_use]
    pub const fn route(&self) -> RouteId {
        self.route
    }

    /// Returns the packed route payload.
    #[inline]
    #[must_use]
    pub const fn payload(&self) -> u64 {
        self.payload
    }
}

/// Closure-free event binding stored only after `BoundAction` ownership validation.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct ActionBinding {
    pub(crate) route: RouteId,
    pub(crate) payload: u64,
}

/// Number of bytes in an internal action binding record.
pub const ACTION_BINDING_BYTES: usize = size_of::<ActionBinding>();

/// High-frequency signal-to-slot presentation binding.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PropBinding {
    pub signal: SignalId,
    pub target_slot: u32,
    pub prop_kind: u16,
    pub flags: u16,
}

impl PropBinding {
    /// Constructs a presentation property binding.
    #[inline]
    #[must_use]
    pub const fn new(signal: SignalId, target_slot: u32, prop_kind: u16, flags: u16) -> Self {
        Self {
            signal,
            target_slot,
            prop_kind,
            flags,
        }
    }
}

const _: () = {
    assert!(size_of::<Slot>() == 32);
    assert!(align_of::<Slot>() == 8);
    assert!(size_of::<ChunkHandle>() == 16);
    assert!(ACTION_BINDING_BYTES == 16);
    assert!(align_of::<ActionBinding>() == 8);
    assert!(size_of::<PropBinding>() == 16);
};
