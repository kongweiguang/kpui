// @author kongweiguang

//! Content-addressed flyweight style interning table `StyleTable`.

use crate::canonical::{canonicalize_entry, hash_canonical_entry};
use crate::palette::Palette;
use crate::variants::{ResolvedStyle, StyleEntry, classify_paint_diff};
use kpui_types::{DirtyFlags, Revision, StateMask, StyleId};
use std::collections::HashMap;

pub use crate::canonical::StyleError;

/// Content-hashed flyweight style catalog (Flyweight Pattern).
///
/// Incoming floats are canonicalized before hashing and equality checks, so `-0.0` maps to `+0.0` and non-finite values are rejected.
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

    /// Validates, canonicalizes, and deduplicates a style by content hash.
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

    /// Resolves a concrete paint snapshot for the current interaction state and theme palette.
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
            background_bottom: effective_paint.background_bottom().resolve(palette)?,
            foreground: effective_paint.foreground().resolve(palette)?,
            border_color: effective_paint.border_color().resolve(palette)?,
            border_widths: effective_paint.border_widths(),
            corner_radii: effective_paint.corner_radii(),
            font_size: effective_paint.font_size(),
            opacity: effective_paint.opacity(),
            elevation: effective_paint.elevation(),
        })
    }

    /// Classifies two resolved snapshots with the shared invalidation lattice.
    #[inline]
    #[must_use]
    pub fn classify_dirty_diff(previous: &ResolvedStyle, current: &ResolvedStyle) -> DirtyFlags {
        previous.diff_dirty_flags(current)
    }

    /// Classifies a state transition directly from canonical paint values without resolving palette colors.
    pub fn classify_state_transition(
        &self,
        id: StyleId,
        old: StateMask,
        new: StateMask,
    ) -> Result<DirtyFlags, StyleError> {
        let entry = self.get(id)?;
        if old == new || entry.variants().rules().is_empty() {
            return Ok(DirtyFlags::NONE);
        }
        let previous = entry.variants().apply(old, *entry.paint());
        let next = entry.variants().apply(new, *entry.paint());
        Ok(classify_paint_diff(&previous, &next))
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
    use crate::canonical::{canonicalize_entry, hash_canonical_entry};
    use crate::palette::{ColorVal, ThemeTokenId};
    use crate::schema::{DisplayMode, LayoutAlgoId, LayoutStyle, PaintStyle, Sizing};
    use crate::variants::{PaintOverride, VariantSet};
    use kpui_types::{Corners, Edges, Px};

    /// Confirms the default style is reserved consistently by both constructors.
    #[test]
    fn default_and_new_both_reserve_style_id_zero() {
        let palette = Palette::dark_default();
        let new_table = StyleTable::new();
        let default_table = StyleTable::default();
        let resolved_new = new_table
            .resolve(StyleId::DEFAULT, StateMask::NONE, &palette)
            .unwrap();
        let resolved_default = default_table
            .resolve(StyleId::DEFAULT, StateMask::NONE, &palette)
            .unwrap();
        assert_eq!(resolved_new, resolved_default);
        assert_eq!(new_table.len(), 1);
    }

    /// Locks float normalization and rejection of invalid constraints.
    #[test]
    fn negative_zero_canonicalizes_and_nan_or_invalid_bounds_are_rejected() {
        let mut table = StyleTable::new();
        let positive = StyleEntry::new().with_layout(LayoutStyle::new().with_gap(Px(0.0)));
        let negative = StyleEntry::new().with_layout(LayoutStyle::new().with_gap(Px(-0.0)));
        assert_eq!(
            table.intern(positive).unwrap(),
            table.intern(negative).unwrap()
        );

        let nan_style = StyleEntry::new().with_layout(LayoutStyle::new().with_gap(Px(f32::NAN)));
        assert_eq!(table.intern(nan_style), Err(StyleError::NonFiniteFloat));
        let bad_minmax =
            StyleEntry::new().with_layout(LayoutStyle::new().with_width(Sizing::MinMax {
                min: Px(100.0),
                max: Px(50.0),
            }));
        assert_eq!(table.intern(bad_minmax), Err(StyleError::MinExceedsMax));
    }

    /// Checks the inclusive grow-weight domain and the fixed zero-weight case.
    #[test]
    fn grow_weights_enforce_the_supported_range_and_zero_fixed_weight() {
        let mut table = StyleTable::new();
        for weight in [1e-5, 1.1e6] {
            let style =
                StyleEntry::new().with_layout(LayoutStyle::new().with_width(Sizing::Grow {
                    weight,
                    min: None,
                    max: None,
                }));
            assert_eq!(table.intern(style), Err(StyleError::OutOfRangeWeight));
        }
        let negative = StyleEntry::new().with_layout(LayoutStyle::new().with_width(Sizing::Grow {
            weight: -1.0,
            min: None,
            max: None,
        }));
        assert_eq!(table.intern(negative), Err(StyleError::NegativeDimension));
        for weight in [0.0, 1e-4, 1.0, 1e6] {
            let style =
                StyleEntry::new().with_layout(LayoutStyle::new().with_width(Sizing::Grow {
                    weight,
                    min: None,
                    max: None,
                }));
            assert!(table.intern(style).is_ok());
        }
    }

    /// Rejects oversized layout and paint extents, including signed margin boundaries.
    #[test]
    fn extents_outside_the_layout_domain_are_rejected_at_every_style_boundary() {
        let mut table = StyleTable::new();
        let max = kpui_types::MAX_LAYOUT_EXTENT_PX;
        let invalid_styles = [
            StyleEntry::new()
                .with_layout(LayoutStyle::new().with_width(Sizing::Fixed(Px(max + 2.0)))),
            StyleEntry::new().with_layout(LayoutStyle::new().with_width(Sizing::MinMax {
                min: Px(max + 2.0),
                max: Px(max + 4.0),
            })),
            StyleEntry::new().with_layout(LayoutStyle::new().with_width(Sizing::Grow {
                weight: 1.0,
                min: Some(Px(max + 2.0)),
                max: Some(Px(max + 4.0)),
            })),
            StyleEntry::new()
                .with_layout(LayoutStyle::new().with_padding(Edges::all(Px(max + 2.0)))),
            StyleEntry::new()
                .with_layout(LayoutStyle::new().with_margin(Edges::all(Px(max + 2.0)))),
            StyleEntry::new()
                .with_layout(LayoutStyle::new().with_margin(Edges::all(Px(-max - 2.0)))),
            StyleEntry::new().with_layout(LayoutStyle::new().with_gap(Px(max + 2.0))),
            StyleEntry::new()
                .with_paint(PaintStyle::new().with_border_widths(Edges::all(Px(max + 2.0)))),
            StyleEntry::new()
                .with_paint(PaintStyle::new().with_corner_radii(Corners::all(Px(max + 2.0)))),
            StyleEntry::new().with_paint(PaintStyle::new().with_font_size(Px(max + 2.0))),
            StyleEntry::new().with_variants(VariantSet::new().with_rule(
                StateMask::HOVER,
                PaintOverride::new().with_border_widths(Edges::all(Px(max + 2.0))),
            )),
            StyleEntry::new().with_variants(VariantSet::new().with_rule(
                StateMask::HOVER,
                PaintOverride::new().with_corner_radii(Corners::all(Px(max + 2.0))),
            )),
        ];
        for style in invalid_styles {
            assert_eq!(table.intern(style), Err(StyleError::ExtentOutOfDomain));
        }
        let signed_boundary = StyleEntry::new().with_layout(
            LayoutStyle::new().with_margin(Edges::new(Px(max), Px(-max), Px(max), Px(-max))),
        );
        assert!(table.intern(signed_boundary).is_ok());
    }

    /// Prevents enum-tag and optional-field collisions in canonical style hashes.
    #[test]
    fn canonical_hash_distinguishes_custom_ids_and_optional_override_fields() {
        let custom_zero = canonicalize_entry(
            StyleEntry::new()
                .with_layout(LayoutStyle::new().with_display(DisplayMode::Custom(LayoutAlgoId(0)))),
        )
        .unwrap();
        let custom_256 =
            canonicalize_entry(StyleEntry::new().with_layout(
                LayoutStyle::new().with_display(DisplayMode::Custom(LayoutAlgoId(256))),
            ))
            .unwrap();
        assert_ne!(
            hash_canonical_entry(&custom_zero),
            hash_canonical_entry(&custom_256)
        );

        let color = ColorVal::literal(kpui_types::Color::WHITE);
        let background =
            canonicalize_entry(StyleEntry::new().with_variants(VariantSet::new().with_rule(
                StateMask::HOVER,
                PaintOverride::new().with_background(color),
            )))
            .unwrap();
        let foreground =
            canonicalize_entry(StyleEntry::new().with_variants(VariantSet::new().with_rule(
                StateMask::HOVER,
                PaintOverride::new().with_foreground(color),
            )))
            .unwrap();
        assert_ne!(
            hash_canonical_entry(&background),
            hash_canonical_entry(&foreground)
        );
    }

    /// Confirms overlay styles survive interning and resolved lookup.
    #[test]
    fn overlay_display_mode_interns_and_resolves_cleanly() {
        let mut table = StyleTable::new();
        let id = table
            .intern(
                StyleEntry::new()
                    .with_layout(LayoutStyle::new().with_display(DisplayMode::Overlay)),
            )
            .unwrap();
        assert_eq!(
            table.get(id).unwrap().layout().display(),
            DisplayMode::Overlay
        );
        let resolved = table
            .resolve(id, StateMask::NONE, &Palette::dark_default())
            .unwrap();
        assert_eq!(resolved.layout().display(), DisplayMode::Overlay);
    }

    /// Keeps resolved snapshot diffing aligned with the shared invalidation lattice.
    #[test]
    fn variant_resolution_and_resolved_diff_share_expected_invalidation() {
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
        assert_eq!(hover_diff, DirtyFlags::PAINT | DirtyFlags::DAMAGE);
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

    /// Covers equal states, empty variants, and unknown style handles.
    #[test]
    fn state_transition_noops_and_unknown_style_ids_are_reported() {
        let mut table = StyleTable::new();
        let empty = table.intern(StyleEntry::new()).unwrap();
        let variant = table
            .intern(
                StyleEntry::new().with_variants(
                    VariantSet::new()
                        .with_rule(StateMask::HOVER, PaintOverride::new().with_opacity(0.5)),
                ),
            )
            .unwrap();
        assert_eq!(
            table.classify_state_transition(variant, StateMask::HOVER, StateMask::HOVER),
            Ok(DirtyFlags::NONE)
        );
        assert_eq!(
            table.classify_state_transition(empty, StateMask::NONE, StateMask::HOVER),
            Ok(DirtyFlags::NONE)
        );
        assert_eq!(
            table.classify_state_transition(StyleId(u32::MAX), StateMask::NONE, StateMask::HOVER),
            Err(StyleError::UnknownStyleId(StyleId(u32::MAX)))
        );
    }

    /// Checks hover paint invalidation and disabled masking of lower-priority hover rules.
    #[test]
    fn state_transition_classifies_hover_and_masks_lower_priority_rules() {
        let mut table = StyleTable::new();
        let base = ColorVal::literal(kpui_types::Color::WHITE);
        let hover = ColorVal::literal(kpui_types::Color::BLACK);
        let id = table
            .intern(
                StyleEntry::new()
                    .with_paint(PaintStyle::new().with_background(base))
                    .with_variants(
                        VariantSet::new()
                            .with_rule(
                                StateMask::HOVER,
                                PaintOverride::new().with_background(hover),
                            )
                            .with_rule(
                                StateMask::DISABLED,
                                PaintOverride::new().with_background(base),
                            ),
                    ),
            )
            .unwrap();
        assert_eq!(
            table.classify_state_transition(id, StateMask::NONE, StateMask::HOVER),
            Ok(DirtyFlags::PAINT | DirtyFlags::DAMAGE)
        );
        let disabled_hover = StateMask(StateMask::DISABLED.0 | StateMask::HOVER.0);
        assert_eq!(
            table.classify_state_transition(id, StateMask::DISABLED, disabled_hover),
            Ok(DirtyFlags::NONE)
        );
    }

    /// Checks interior opacity updates and transitions across both visibility thresholds.
    #[test]
    fn state_transition_classifies_opacity_interior_and_both_threshold_directions() {
        let mut table = StyleTable::new();
        let id = table
            .intern(
                StyleEntry::new().with_variants(
                    VariantSet::new()
                        .with_rule(StateMask::HOVER, PaintOverride::new().with_opacity(0.5))
                        .with_rule(StateMask::ACTIVE, PaintOverride::new().with_opacity(0.6))
                        .with_rule(StateMask::SELECTED, PaintOverride::new().with_opacity(0.0)),
                ),
            )
            .unwrap();
        assert_eq!(
            table.classify_state_transition(id, StateMask::HOVER, StateMask::ACTIVE),
            Ok(DirtyFlags::COMPOSITE | DirtyFlags::PAINT | DirtyFlags::DAMAGE)
        );
        let threshold = DirtyFlags::COMPOSITE
            | DirtyFlags::SPATIAL
            | DirtyFlags::SEMANTICS
            | DirtyFlags::PAINT
            | DirtyFlags::DAMAGE;
        for (old, new) in [
            (StateMask::NONE, StateMask::HOVER),
            (StateMask::HOVER, StateMask::NONE),
            (StateMask::SELECTED, StateMask::HOVER),
            (StateMask::HOVER, StateMask::SELECTED),
        ] {
            assert_eq!(table.classify_state_transition(id, old, new), Ok(threshold));
        }
    }

    /// Checks the spatial and layout invalidation classes for radius and width overrides.
    #[test]
    fn state_transition_classifies_corner_and_border_metric_changes() {
        let mut table = StyleTable::new();
        let id = table
            .intern(
                StyleEntry::new().with_variants(
                    VariantSet::new()
                        .with_rule(
                            StateMask::HOVER,
                            PaintOverride::new().with_border_widths(Edges::all(Px(2.0))),
                        )
                        .with_rule(
                            StateMask::SELECTED,
                            PaintOverride::new().with_corner_radii(Corners::all(Px(5.0))),
                        ),
                ),
            )
            .unwrap();
        assert_eq!(
            table.classify_state_transition(id, StateMask::NONE, StateMask::SELECTED),
            Ok(DirtyFlags::PAINT | DirtyFlags::DAMAGE | DirtyFlags::SPATIAL)
        );
        assert_eq!(
            table.classify_state_transition(id, StateMask::NONE, StateMask::HOVER),
            Ok(DirtyFlags::MEASURE
                | DirtyFlags::PLACE
                | DirtyFlags::SPATIAL
                | DirtyFlags::PAINT
                | DirtyFlags::DAMAGE
                | DirtyFlags::SEMANTICS)
        );
    }
}
