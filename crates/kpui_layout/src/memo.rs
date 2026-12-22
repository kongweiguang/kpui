// @author kongweiguang

//! Nine-channel incremental measurement firewall and its exact input/output snapshots.

use crate::Constraints;
use core::mem::{align_of, size_of};
use kpui_types::{DevicePx, Px, ScaleFactor, Size};

/// Writing direction is an observable layout output channel.
#[non_exhaustive]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum WritingDirection {
    /// Left-to-right inline progression.
    #[default]
    LeftToRight,
    /// Right-to-left inline progression.
    RightToLeft,
}

/// Per-node geometry dependency and observed-output channel mask.
#[repr(transparent)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct LayoutDeps(pub u16);

impl LayoutDeps {
    /// No observed output channels.
    pub const NONE: Self = Self(0);
    /// Resolved width output channel.
    pub const RESOLVED_WIDTH: Self = Self(1 << 0);
    /// Resolved height output channel.
    pub const RESOLVED_HEIGHT: Self = Self(1 << 1);
    /// Minimum intrinsic width output channel.
    pub const MIN_INTRINSIC_WIDTH: Self = Self(1 << 3);
    /// Maximum intrinsic width output channel.
    pub const MAX_INTRINSIC_WIDTH: Self = Self(1 << 8);
    /// First baseline output channel.
    pub const FIRST_BASELINE: Self = Self(1 << 12);
    /// Last baseline output channel.
    pub const LAST_BASELINE: Self = Self(1 << 13);
    /// Writing direction output channel.
    pub const WRITING_DIRECTION: Self = Self(1 << 14);
    /// Scrollbar visibility output channel.
    pub const SCROLLBAR_VISIBILITY: Self = Self(1 << 10);
    /// Custom algorithm result output channel.
    pub const CUSTOM_ALGO_OUTPUT: Self = Self(1 << 11);
    /// All nine parent-observable output channels.
    pub const ALL_OUTPUTS: Self = Self(
        Self::RESOLVED_WIDTH.0
            | Self::RESOLVED_HEIGHT.0
            | Self::MIN_INTRINSIC_WIDTH.0
            | Self::MAX_INTRINSIC_WIDTH.0
            | Self::FIRST_BASELINE.0
            | Self::LAST_BASELINE.0
            | Self::WRITING_DIRECTION.0
            | Self::SCROLLBAR_VISIBILITY.0
            | Self::CUSTOM_ALGO_OUTPUT.0,
    );

    /// Compatibility alias for resolved child width.
    pub const CHILD_WIDTH: Self = Self::RESOLVED_WIDTH;
    /// Compatibility alias for resolved child height.
    pub const CHILD_HEIGHT: Self = Self::RESOLVED_HEIGHT;
    /// Compatibility alias for the legacy combined baseline dependency bit.
    pub const CHILD_BASELINE: Self = Self(1 << 2);
    /// Compatibility alias for minimum intrinsic width.
    pub const CHILD_INTRINSIC_MIN: Self = Self::MIN_INTRINSIC_WIDTH;
    /// Parent available width input dependency.
    pub const PARENT_AVAIL_WIDTH: Self = Self(1 << 4);
    /// Parent available height input dependency.
    pub const PARENT_AVAIL_HEIGHT: Self = Self(1 << 5);
    /// Font metrics input dependency.
    pub const FONT_METRICS: Self = Self(1 << 6);
    /// Scroll extent input dependency.
    pub const SCROLL_EXTENT: Self = Self(1 << 7);
    /// Compatibility alias for maximum intrinsic width.
    pub const CHILD_INTRINSIC_MAX: Self = Self::MAX_INTRINSIC_WIDTH;
    /// Scale factor input dependency.
    pub const SCALE_FACTOR: Self = Self(1 << 9);
    /// Compatibility alias for custom algorithm output.
    pub const CUSTOM_ALGO: Self = Self::CUSTOM_ALGO_OUTPUT;

    /// Checks whether all bits in a dependency mask are present.
    #[inline]
    #[must_use]
    pub const fn contains(self, flag: Self) -> bool {
        (self.0 & flag.0) == flag.0
    }

    /// Combines dependency bits.
    #[inline]
    #[must_use]
    pub const fn union(self, other: Self) -> Self {
        Self(self.0 | other.0)
    }

    /// Removes bits represented by another mask.
    #[inline]
    #[must_use]
    pub const fn without(self, other: Self) -> Self {
        Self(self.0 & !other.0)
    }
}

/// Persistent per-node result record with a frozen 32-byte C layout.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct LayoutBox {
    /// Parent-local logical x coordinate.
    pub x: f32,
    /// Parent-local logical y coordinate.
    pub y: f32,
    /// Resolved logical width.
    pub width: f32,
    /// Resolved logical height.
    pub height: f32,
    /// First-line baseline relative to the node origin.
    pub baseline: f32,
    /// Clip table index.
    pub clip: u32,
    /// Transform table index.
    pub transform: u32,
    /// Inputs and outputs read by the parent measurement.
    pub dependencies: LayoutDeps,
    /// Reserved result flags.
    pub flags: u16,
}

/// Compact public ABI memo header, frozen at 16 bytes and 8-byte alignment.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct LayoutMemo {
    /// Hash of the full input snapshot, verified by exact equality in `LayoutMemoEntry`.
    pub input_fingerprint: u64,
    /// Compact output channel fingerprint.
    pub output_fingerprint: u32,
    /// Output channels observed by the parent during its last measurement.
    pub parent_observed: LayoutDeps,
    /// Reserved memo flags.
    pub flags: u16,
}

/// Complete input identity used to reject hash collisions before skipping measurement.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LayoutInput {
    constraints_bits: [u32; 4],
    style_revision: u64,
    text_revision: u64,
    scale_bits: u64,
    direction: WritingDirection,
    child_order: Vec<u64>,
    custom_algorithm_revision: u64,
}

impl LayoutInput {
    /// Captures every measurement input whose change can invalidate a node result.
    #[must_use]
    pub fn new(
        constraints: Constraints,
        style_revision: u64,
        text_revision: u64,
        scale_factor: ScaleFactor,
        direction: WritingDirection,
        child_order: &[u64],
        custom_algorithm_revision: u64,
    ) -> Self {
        let minimum = constraints.min();
        let maximum = constraints.max();
        Self {
            constraints_bits: [
                canonical_bits(minimum.width.0),
                canonical_bits(minimum.height.0),
                canonical_bits(maximum.width.0),
                canonical_bits(maximum.height.0),
            ],
            style_revision,
            text_revision,
            scale_bits: scale_factor.value().to_bits(),
            direction,
            child_order: child_order.to_vec(),
            custom_algorithm_revision,
        }
    }

    /// Hashes the entire input record in a stable order for the compact memo header.
    #[must_use]
    pub fn fingerprint(&self) -> u64 {
        let mut hash = Fnv64::new();
        for bits in self.constraints_bits {
            hash.feed_u64(u64::from(bits));
        }
        hash.feed_u64(self.style_revision);
        hash.feed_u64(self.text_revision);
        hash.feed_u64(self.scale_bits);
        hash.feed_u64(self.direction as u64);
        hash.feed_u64(self.child_order.len() as u64);
        for child in &self.child_order {
            hash.feed_u64(*child);
        }
        hash.feed_u64(self.custom_algorithm_revision);
        hash.finish()
    }
}

/// Exact, finite values for all parent-observable output channels.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LayoutOutputs {
    values: [u32; 6],
    direction: WritingDirection,
    scrollbar_visible: bool,
    custom_output: u64,
}

impl LayoutOutputs {
    /// Captures geometry, intrinsic widths, baselines, writing direction, scrollbar state, and custom output.
    pub fn new(
        resolved: Size<Px>,
        intrinsic_widths: (Px, Px),
        baselines: (Px, Px),
        direction: WritingDirection,
        scrollbar_visible: bool,
        custom_output: u64,
    ) -> Result<Self, crate::LayoutError> {
        let values = [
            resolved.width.0,
            resolved.height.0,
            intrinsic_widths.0.0,
            intrinsic_widths.1.0,
            baselines.0.0,
            baselines.1.0,
        ];
        if values.iter().any(|value| !crate::valid_extent(*value)) {
            return Err(crate::LayoutError::ConstraintViolation);
        }
        Ok(Self {
            values: values.map(canonical_bits),
            direction,
            scrollbar_visible,
            custom_output,
        })
    }

    /// Returns the channels whose exact values differ from a previous output snapshot.
    #[must_use]
    pub fn changed_channels(self, previous: Self) -> LayoutDeps {
        let mut changed = LayoutDeps::NONE;
        for (index, bit) in [
            LayoutDeps::RESOLVED_WIDTH,
            LayoutDeps::RESOLVED_HEIGHT,
            LayoutDeps::MIN_INTRINSIC_WIDTH,
            LayoutDeps::MAX_INTRINSIC_WIDTH,
            LayoutDeps::FIRST_BASELINE,
            LayoutDeps::LAST_BASELINE,
        ]
        .into_iter()
        .enumerate()
        {
            if self.values[index] != previous.values[index] {
                changed = changed.union(bit);
            }
        }
        if self.direction != previous.direction {
            changed = changed.union(LayoutDeps::WRITING_DIRECTION);
        }
        if self.scrollbar_visible != previous.scrollbar_visible {
            changed = changed.union(LayoutDeps::SCROLLBAR_VISIBILITY);
        }
        if self.custom_output != previous.custom_output {
            changed = changed.union(LayoutDeps::CUSTOM_ALGO_OUTPUT);
        }
        changed
    }

    /// Returns the resolved logical size.
    #[must_use]
    pub fn resolved_size(self) -> Size<Px> {
        Size::new(
            Px(f32::from_bits(self.values[0])),
            Px(f32::from_bits(self.values[1])),
        )
    }

    /// Returns whether the vertical scrollbar was visible.
    #[must_use]
    pub const fn scrollbar_visible(self) -> bool {
        self.scrollbar_visible
    }
}

/// Local work that remains required even when upward measure propagation stops.
#[repr(transparent)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LayoutWork(pub u8);

impl LayoutWork {
    /// Recompute child placement.
    pub const PLACE: Self = Self(1 << 0);
    /// Refresh paint output.
    pub const PAINT: Self = Self(1 << 1);
    /// Refresh spatial indexes.
    pub const SPATIAL: Self = Self(1 << 2);
    /// Refresh semantics.
    pub const SEMANTICS: Self = Self(1 << 3);
    /// Refresh damage coverage.
    pub const DAMAGE: Self = Self(1 << 4);
    /// All local non-measure consumers remain enabled after memo comparison.
    pub const LOCAL_REFRESH: Self = Self(0b1_1111);
}

/// Result of the dependency firewall comparison.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MemoDecision {
    /// True only when every output observed by the parent stayed identical.
    pub stop_measure_propagation: bool,
    /// Placement and downstream consumers always remain scheduled locally.
    pub local_work: LayoutWork,
}

/// Exact input and output sidecar that disambiguates compact hash collisions.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LayoutMemoEntry {
    memo: LayoutMemo,
    input: LayoutInput,
    output: LayoutOutputs,
}

impl LayoutMemoEntry {
    /// Builds a memo sidecar with the supplied parent-observed output channels.
    #[must_use]
    pub fn new(input: LayoutInput, output: LayoutOutputs, parent_observed: LayoutDeps) -> Self {
        let memo = LayoutMemo {
            input_fingerprint: input.fingerprint(),
            output_fingerprint: output_fingerprint(output),
            parent_observed,
            flags: 0,
        };
        Self {
            memo,
            input,
            output,
        }
    }

    /// Checks hash first and then exact full-input equality before reusing measurement.
    #[must_use]
    pub fn input_matches(&self, candidate: &LayoutInput) -> bool {
        self.memo.input_fingerprint == candidate.fingerprint() && self.input == *candidate
    }

    /// Compares every parent-observed channel and preserves all local non-measure work.
    #[must_use]
    pub fn decision(&self, current: LayoutOutputs) -> MemoDecision {
        let changed = current.changed_channels(self.output);
        MemoDecision {
            stop_measure_propagation: changed.0 & self.memo.parent_observed.0 == 0,
            local_work: LayoutWork::LOCAL_REFRESH,
        }
    }

    /// Returns the compact fixed-layout memo header.
    #[must_use]
    pub const fn header(&self) -> LayoutMemo {
        self.memo
    }
}

/// Returns a compact stable fingerprint for the exact nine-channel output snapshot.
fn output_fingerprint(output: LayoutOutputs) -> u32 {
    let mut hash = Fnv64::new();
    for value in output.values {
        hash.feed_u64(u64::from(value));
    }
    hash.feed_u64(output.direction as u64);
    hash.feed_u64(u64::from(output.scrollbar_visible));
    hash.feed_u64(output.custom_output);
    hash.finish() as u32
}

/// Canonicalizes signed zero before storing a float in exact input/output identity.
fn canonical_bits(value: f32) -> u32 {
    if value == 0.0 {
        0.0f32.to_bits()
    } else {
        value.to_bits()
    }
}

#[derive(Clone, Copy)]
struct Fnv64(u64);

impl Fnv64 {
    /// Starts the fixed internal hash used only as a fast exact-equality precheck.
    const fn new() -> Self {
        Self(0xcbf2_9ce4_8422_2325)
    }

    /// Adds one machine word to the fingerprint.
    fn feed_u64(&mut self, value: u64) {
        for byte in value.to_le_bytes() {
            self.0 ^= u64::from(byte);
            self.0 = self.0.wrapping_mul(0x0000_0100_0000_01b3);
        }
    }

    /// Returns the accumulated compact fingerprint.
    const fn finish(self) -> u64 {
        self.0
    }
}

#[cfg(test)]
mod tests;

const _: () = {
    assert!(size_of::<LayoutBox>() == 32);
    assert!(align_of::<LayoutBox>() == 4);
    assert!(size_of::<LayoutMemo>() == 16);
    assert!(align_of::<LayoutMemo>() == 8);
    assert!(size_of::<DevicePx>() == 4);
};
