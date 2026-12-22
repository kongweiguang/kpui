// @author kongweiguang

//! Fixed-size integer-only 32-byte `Slot`, `SlotFlags`, 16-byte `ActionBinding`/`PropBinding`, and internal chunk handle ABI.

use kpui_types::{NodeKey, RouteId, SignalId, StyleId};

/// Number of 32-byte `Slot` records per regular `64 KiB` page (`2,048 * 32 == 65,536`).
pub const REGULAR_PAGE_SLOTS: usize = 2048;

/// Maximum slots allowed per `ScopeId` (`u16::MAX == 65,535`, accommodating oversize 4,096-node plugin panels).
pub const MAX_SLOTS_PER_SCOPE: usize = u16::MAX as usize;

/// Declarative node primitive kind (encoded in `Slot.kind: u16`).
#[non_exhaustive]
#[repr(u16)]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum SlotKind {
    /// Layout and style container node.
    Container = 0,
    /// Text paragraph leaf node (`payload` indexes the scope-local `ScopePayloadBank`).
    Text = 1,
    /// Vector or atlas icon leaf node.
    Icon = 2,
    /// Lightweight embedded sub-scope mount point.
    SubScope = 3,
    /// Million-row sparse virtual list viewport node.
    VirtualList = 4,
    /// Retained-path 2D vector canvas node.
    Canvas = 5,
    /// External texture, video frame, or native child surface composition node.
    ExternalSurface = 6,
    /// Strongly typed stateful `ComponentDriver` mount slot.
    Component = 7,
}

impl SlotKind {
    /// Decodes a raw `u16` from `Slot.kind` into a `SlotKind`.
    #[inline]
    #[must_use]
    pub const fn from_raw(raw: u16) -> Option<Self> {
        match raw {
            0 => Some(Self::Container),
            1 => Some(Self::Text),
            2 => Some(Self::Icon),
            3 => Some(Self::SubScope),
            4 => Some(Self::VirtualList),
            5 => Some(Self::Canvas),
            6 => Some(Self::ExternalSurface),
            7 => Some(Self::Component),
            _ => None,
        }
    }
}

/// Orthogonal node attribute bit flags encoded in `Slot.flags: u16`.
///
/// Rationale: physically separates the `ROW_KEYED` namespace produced by `SlotWriter::begin_row` from static
/// `NodeKey::from_str` keys so an arbitrary 64-bit FNV string hash can never falsely collide with a bijective `RowKey`
/// under the same parent (fixes `A02`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct SlotFlags;

impl SlotFlags {
    /// No special flags set.
    pub const NONE: u16 = 0;
    /// Slot key originates from the `RowKey` namespace (physically isolated from static string/sub-index keys).
    pub const ROW_KEYED: u16 = 1 << 0;
    /// Off-viewport overscan buffer row in a virtual list (exempts empty clip hitboxes from `KUI005`).
    pub const OVERSCAN: u16 = 1 << 1;
}

/// Declarative UI slot (strictly 32 bytes, integer-only with zero padding or float fields).
///
/// Constraint: fits exactly one slot per half `64B` cache line; pure integers avoid float `NaN`/`-0.0` and uninitialized
/// padding bytes breaking chunk equality checks, with zero `Drop` overhead.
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
    /// `u32` sentinel indicating no child, no sibling, or no action binding.
    pub const NONE_INDEX: u32 = u32::MAX;

    /// Constructs a default leaf or empty container slot with `first_child`, `next_sibling`, and `binding` set to `NONE_INDEX`.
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
            flags: SlotFlags::NONE,
        }
    }
}

/// Kernel-internal physical storage handle for a slot chunk (16 bytes, matches spec `01` §4.1 size classes).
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

    /// Classifies an emitted slot count into an internal handle: `0` -> `0xFF`, `1..=2048` -> classes `0..=9` (`4..=2048`), `2049..=65535` -> class `10`.
    #[must_use]
    pub(crate) const fn for_staged_len(len: u16) -> Self {
        if len == 0 {
            Self::EMPTY
        } else if (len as usize) <= REGULAR_PAGE_SLOTS {
            let rounded = if len <= 4 {
                4u16
            } else {
                len.next_power_of_two()
            };
            let class = (rounded.trailing_zeros() - 2) as u8;
            Self {
                pool_index: 0,
                pool_generation: 1,
                offset: 0,
                len,
                cap_class: class,
                storage_kind: Self::STORAGE_REGULAR_PAGE,
                reserved: 0,
            }
        } else {
            Self {
                pool_index: 0,
                pool_generation: 1,
                offset: 0,
                len,
                cap_class: Self::CAP_CLASS_OVERSIZE,
                storage_kind: Self::STORAGE_OVERSIZE_BLOCK,
                reserved: 0,
            }
        }
    }
}

/// Closure-free event action binding record (strictly 16 bytes).
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ActionBinding {
    pub route: RouteId,
    pub payload: u64,
}

impl ActionBinding {
    /// Constructs a pure-data action descriptor bound to a generational route and 64-bit payload.
    #[inline]
    #[must_use]
    pub const fn new(route: RouteId, payload: u64) -> Self {
        Self { route, payload }
    }
}

/// High-frequency presentation-layer signal pass-through binding record (strictly 16 bytes).
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PropBinding {
    pub signal: SignalId,
    pub target_slot: u32,
    pub prop_kind: u16,
    pub flags: u16,
}

impl PropBinding {
    /// Constructs a presentation property binding guarded by a generational signal ID.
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
    assert!(size_of::<ActionBinding>() == 16);
    assert!(size_of::<PropBinding>() == 16);
};
