// @author kongweiguang

//! Content-addressed flyweight style interning table `StyleTable`.

use crate::canonical::{canonicalize_entry, hash_canonical_entry};
use crate::palette::Palette;
use crate::variants::{ResolvedStyle, StyleEntry};
use kpui_types::{DirtyFlags, Revision, StateMask, StyleId};
use std::collections::HashMap;

pub use crate::canonical::StyleError;

/// Content-hashed flyweight style catalog (Flyweight Pattern).
///
/// Design invariants:
/// 1. Both `StyleTable::new()` and `StyleTable::default()` pre-register `StyleId::DEFAULT` at slot `0`.
/// 2. Incoming floats pass through `canonicalize_entry` to normalize `-0.0` to `+0.0` and reject `NaN`/`Inf` before hashing and comparing by `f32::to_bits`,
///    preventing unbounded table growth caused by `NaN != NaN`.
#[derive(Clone, Debug)]
pub struct StyleTable {
    entries: Vec<StyleEntry>,
    buckets: HashMap<u64, Vec<StyleId>>,
    revision: Revision,
}

impl Default for StyleTable {
    fn default() -> Self {
        Self::new()
    }
}

impl StyleTable {
    /// Creates a flyweight style table with `StyleId::DEFAULT == StyleId(0)` pre-reserved.
    #[must_use]
    pub fn new() -> Self {
        let default_entry = StyleEntry::new();
        let hash = hash_canonical_entry(&default_entry);
        let mut buckets = HashMap::with_capacity(64);
        buckets.insert(hash, vec![StyleId::DEFAULT]);
        Self {
            entries: vec![default_entry],
            buckets,
            revision: Revision::INITIAL,
        }
    }

    /// Validates, canonicalizes, and deduplicates a style by content hash, returning a compact 4-byte `StyleId`.
    pub fn intern(&mut self, style: StyleEntry) -> Result<StyleId, StyleError> {
        let canonical = canonicalize_entry(style)?;
        let hash = hash_canonical_entry(&canonical);
        if let Some(candidates) = self.buckets.get(&hash) {
            for &existing_id in candidates {
                if self.entries.get(existing_id.0 as usize) == Some(&canonical) {
                    return Ok(existing_id);
                }
            }
        }
        let raw_idx =
            u32::try_from(self.entries.len()).map_err(|_| StyleError::CapacityExhausted)?;
        let id = StyleId(raw_idx);
        self.entries.push(canonical);
        self.buckets.entry(hash).or_default().push(id);
        self.revision = self.revision.next();
        Ok(id)
    }

    /// Returns the canonicalized raw `StyleEntry` for `id`.
    pub fn get(&self, id: StyleId) -> Result<&StyleEntry, StyleError> {
        self.entries
            .get(id.0 as usize)
            .ok_or(StyleError::UnknownStyleId(id))
    }

    /// Resolves a concrete `ResolvedStyle` for the node's current interaction `StateMask` and theme `Palette`.
    pub fn resolve(
        &self,
        id: StyleId,
        state: StateMask,
        palette: &Palette,
    ) -> Result<ResolvedStyle, StyleError> {
        let entry = self.get(id)?;
        let effective_paint = entry.variants().apply(state, *entry.paint());
        Ok(ResolvedStyle {
            layout: *entry.layout(),
            background: effective_paint.background().resolve(palette)?,
            foreground: effective_paint.foreground().resolve(palette)?,
            border_color: effective_paint.border_color().resolve(palette)?,
            border_widths: effective_paint.border_widths(),
            corner_radii: effective_paint.corner_radii(),
            font_size: effective_paint.font_size(),
            opacity: effective_paint.opacity(),
        })
    }

    /// Computes the exact dirty flag set between two `ResolvedStyle` snapshots.
    #[inline]
    #[must_use]
    pub fn classify_dirty_diff(previous: &ResolvedStyle, current: &ResolvedStyle) -> DirtyFlags {
        previous.diff_dirty_flags(current)
    }

    /// Total number of interned style entries (always `>= 1`).
    #[inline]
    #[must_use]
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// Returns whether the table is empty (always `false` because `StyleId::DEFAULT` is reserved).
    #[inline]
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// Returns the style table catalog revision.
    #[inline]
    #[must_use]
    pub const fn revision(&self) -> Revision {
        self.revision
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::palette::{ColorVal, ThemeTokenId};
    use crate::schema::{LayoutStyle, PaintStyle, Sizing};
    use crate::variants::{PaintOverride, VariantSet};
    use kpui_types::{Edges, Px};

    #[test]
    fn default_and_new_both_reserve_style_id_zero() {
        let palette = Palette::dark_default();
        let t_new = StyleTable::new();
        let t_def = StyleTable::default();
        let r_new = t_new
            .resolve(StyleId::DEFAULT, StateMask::NONE, &palette)
            .unwrap();
        let r_def = t_def
            .resolve(StyleId::DEFAULT, StateMask::NONE, &palette)
            .unwrap();
        assert_eq!(r_new, r_def);
        assert_eq!(t_new.len(), 1);
    }

    #[test]
    fn negative_zero_canonicalizes_and_nan_or_invalid_bounds_are_rejected() {
        let mut table = StyleTable::new();
        let pos = StyleEntry::new().with_layout(LayoutStyle::new().with_gap(Px(0.0)));
        let neg = StyleEntry::new().with_layout(LayoutStyle::new().with_gap(Px(-0.0)));
        assert_eq!(table.intern(pos).unwrap(), table.intern(neg).unwrap());

        let nan_style = StyleEntry::new().with_layout(LayoutStyle::new().with_gap(Px(f32::NAN)));
        assert_eq!(table.intern(nan_style), Err(StyleError::NonFiniteFloat));

        let bad_minmax =
            StyleEntry::new().with_layout(LayoutStyle::new().with_width(Sizing::MinMax {
                min: Px(100.0),
                max: Px(50.0),
            }));
        assert_eq!(table.intern(bad_minmax), Err(StyleError::MinExceedsMax));
    }

    #[test]
    fn variant_resolution_and_dirty_diff_classify_paint_vs_composite_vs_layout() {
        let mut table = StyleTable::new();
        let palette = Palette::dark_default();
        let entry = StyleEntry::new()
            .with_paint(
                PaintStyle::new()
                    .with_background(ColorVal::token(ThemeTokenId::SURFACE))
                    .with_opacity(1.0),
            )
            .with_variants(
                VariantSet::new()
                    .with_rule(
                        StateMask::HOVER,
                        PaintOverride::new().with_background(ColorVal::token(ThemeTokenId::ACCENT)),
                    )
                    .with_rule(StateMask::DISABLED, PaintOverride::new().with_opacity(0.5)),
            );
        let id = table.intern(entry).unwrap();

        let normal = table.resolve(id, StateMask::NONE, &palette).unwrap();
        let hovered = table.resolve(id, StateMask::HOVER, &palette).unwrap();
        let disabled = table.resolve(id, StateMask::DISABLED, &palette).unwrap();

        let hover_diff = StyleTable::classify_dirty_diff(&normal, &hovered);
        assert!(hover_diff.contains(DirtyFlags::PAINT));
        assert!(hover_diff.contains(DirtyFlags::DAMAGE));
        assert!(!hover_diff.contains(DirtyFlags::MEASURE));
        assert!(!hover_diff.contains(DirtyFlags::COMPOSITE));

        let disabled_diff = StyleTable::classify_dirty_diff(&normal, &disabled);
        assert!(disabled_diff.contains(DirtyFlags::COMPOSITE));

        let padded_id = table
            .intern(
                StyleEntry::new().with_layout(LayoutStyle::new().with_padding(Edges::all(Px(8.0)))),
            )
            .unwrap();
        let padded = table.resolve(padded_id, StateMask::NONE, &palette).unwrap();
        let layout_diff = StyleTable::classify_dirty_diff(&normal, &padded);
        assert!(layout_diff.contains(DirtyFlags::MEASURE));
        assert!(layout_diff.contains(DirtyFlags::PLACE));
    }
}
