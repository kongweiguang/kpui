// @author kongweiguang

//! Paint-only interaction pseudo-class overrides (`VariantSet`), full style entry (`StyleEntry`), and resolved style dirty diff (`ResolvedStyle`).

use crate::palette::ColorVal;
use crate::schema::{LayoutStyle, PaintStyle};
use kpui_types::{Color, Corners, DirtyFlags, Edges, Px, StateMask};

/// Paint-only override for an interaction pseudo-class.
///
/// Design constraint: only colors and opacity may be overridden; mutating `LayoutStyle` or font size in `:hover` / `:active`
/// is disallowed so pointer-hover fast paths never trigger reflow.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct PaintOverride {
    background: Option<ColorVal>,
    foreground: Option<ColorVal>,
    border_color: Option<ColorVal>,
    opacity: Option<f32>,
}

impl PaintOverride {
    /// Creates an empty pseudo-class paint override.
    #[must_use]
    pub const fn new() -> Self {
        Self {
            background: None,
            foreground: None,
            border_color: None,
            opacity: None,
        }
    }

    /// Overrides background color while the pseudo-class is active.
    #[must_use]
    pub const fn with_background(mut self, color: ColorVal) -> Self {
        self.background = Some(color);
        self
    }

    /// Overrides foreground color while the pseudo-class is active.
    #[must_use]
    pub const fn with_foreground(mut self, color: ColorVal) -> Self {
        self.foreground = Some(color);
        self
    }

    /// Overrides border color while the pseudo-class is active.
    #[must_use]
    pub const fn with_border_color(mut self, color: ColorVal) -> Self {
        self.border_color = Some(color);
        self
    }

    /// Overrides opacity while the pseudo-class is active (`0.0..=1.0`).
    #[must_use]
    pub const fn with_opacity(mut self, opacity: f32) -> Self {
        self.opacity = Some(opacity);
        self
    }

    /// Returns the background override color.
    #[must_use]
    pub const fn background(&self) -> Option<ColorVal> {
        self.background
    }

    /// Returns the foreground override color.
    #[must_use]
    pub const fn foreground(&self) -> Option<ColorVal> {
        self.foreground
    }

    /// Returns the border override color.
    #[must_use]
    pub const fn border_color(&self) -> Option<ColorVal> {
        self.border_color
    }

    /// Returns the opacity override value.
    #[must_use]
    pub const fn opacity(&self) -> Option<f32> {
        self.opacity
    }
}

/// Ordered set of paint-only pseudo-class rules layered by `StateMask`.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct VariantSet {
    rules: Vec<(StateMask, PaintOverride)>,
}

impl VariantSet {
    /// Creates an empty variant set.
    #[must_use]
    pub const fn new() -> Self {
        Self { rules: Vec::new() }
    }

    /// Appends a paint-only override rule applied when `state.contains(mask)` (later higher-priority rules like `ACTIVE` override `HOVER`).
    #[must_use]
    pub fn with_rule(mut self, mask: StateMask, paint_override: PaintOverride) -> Self {
        if mask != StateMask::NONE {
            self.rules.push((mask, paint_override));
        }
        self
    }

    /// Returns the registered pseudo-class override rule slice.
    #[must_use]
    pub fn rules(&self) -> &[(StateMask, PaintOverride)] {
        &self.rules
    }

    /// Applies all rules matching `state` sequentially onto the base `PaintStyle`.
    #[must_use]
    pub fn apply(&self, state: StateMask, mut paint: PaintStyle) -> PaintStyle {
        for &(mask, ref ov) in &self.rules {
            if state.contains(mask) {
                if let Some(bg) = ov.background {
                    paint.background = bg;
                }
                if let Some(fg) = ov.foreground {
                    paint.foreground = fg;
                }
                if let Some(bc) = ov.border_color {
                    paint.border_color = bc;
                }
                if let Some(op) = ov.opacity {
                    paint.opacity = op;
                }
            }
        }
        paint
    }
}

/// Complete style definition entry ready to be interned into `StyleTable`.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct StyleEntry {
    layout: LayoutStyle,
    paint: PaintStyle,
    variants: VariantSet,
}

impl StyleEntry {
    /// Constructs a style entry with default layout, default paint, and empty variants.
    #[must_use]
    pub const fn new() -> Self {
        Self {
            layout: LayoutStyle::new(),
            paint: PaintStyle::new(),
            variants: VariantSet::new(),
        }
    }

    /// Sets the layout geometry portion.
    #[must_use]
    pub const fn with_layout(mut self, layout: LayoutStyle) -> Self {
        self.layout = layout;
        self
    }

    /// Sets the base paint portion.
    #[must_use]
    pub const fn with_paint(mut self, paint: PaintStyle) -> Self {
        self.paint = paint;
        self
    }

    /// Sets the paint-only pseudo-class variant set.
    #[must_use]
    pub fn with_variants(mut self, variants: VariantSet) -> Self {
        self.variants = variants;
        self
    }

    /// Returns the layout geometry configuration.
    #[must_use]
    pub const fn layout(&self) -> &LayoutStyle {
        &self.layout
    }

    /// Returns the base paint configuration.
    #[must_use]
    pub const fn paint(&self) -> &PaintStyle {
        &self.paint
    }

    /// Returns the pseudo-class variant set.
    #[must_use]
    pub fn variants(&self) -> &VariantSet {
        &self.variants
    }
}

/// Concrete node style snapshot resolved against a `StateMask` and `Palette`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ResolvedStyle {
    pub(crate) layout: LayoutStyle,
    pub(crate) background: Color,
    pub(crate) foreground: Color,
    pub(crate) border_color: Color,
    pub(crate) border_widths: Edges<Px>,
    pub(crate) corner_radii: Corners<Px>,
    pub(crate) font_size: Px,
    pub(crate) opacity: f32,
}

impl ResolvedStyle {
    /// Returns the node layout geometry configuration.
    #[must_use]
    pub const fn layout(&self) -> &LayoutStyle {
        &self.layout
    }

    /// Returns the resolved premultiplied background color.
    #[must_use]
    pub const fn background(&self) -> Color {
        self.background
    }

    /// Returns the resolved premultiplied foreground color.
    #[must_use]
    pub const fn foreground(&self) -> Color {
        self.foreground
    }

    /// Returns the resolved premultiplied border color.
    #[must_use]
    pub const fn border_color(&self) -> Color {
        self.border_color
    }

    /// Returns border widths for all four edges.
    #[must_use]
    pub const fn border_widths(&self) -> Edges<Px> {
        self.border_widths
    }

    /// Returns corner radii for all four corners.
    #[must_use]
    pub const fn corner_radii(&self) -> Corners<Px> {
        self.corner_radii
    }

    /// Returns logical text font size.
    #[must_use]
    pub const fn font_size(&self) -> Px {
        self.font_size
    }

    /// Returns the resolved opacity.
    #[must_use]
    pub const fn opacity(&self) -> f32 {
        self.opacity
    }

    /// Computes the minimal safe `DirtyFlags` set required between two `ResolvedStyle` snapshots.
    ///
    /// Invalidation rules (aligned 1:1 with spec volume `01` §6.2):
    /// - Color-only changes (background/foreground/border color) -> `PAINT | DAMAGE`.
    /// - Corner radius changes -> `PAINT | DAMAGE | SPATIAL` (affects rounded clipping and hit bounds).
    /// - Opacity tweaks strictly inside `(0.0, 1.0)` on an existing isolated layer -> `COMPOSITE | PAINT | DAMAGE`.
    /// - Opacity crossing the `1.0` group-isolation threshold or `0.0` full-transparency visibility boundary -> `COMPOSITE | SPATIAL | SEMANTICS | PAINT | DAMAGE`.
    /// - Font size, border widths, or any `LayoutStyle` field change -> `MEASURE | PLACE | SPATIAL | PAINT | DAMAGE | SEMANTICS`.
    #[must_use]
    pub fn diff_dirty_flags(&self, newer: &Self) -> DirtyFlags {
        let mut flags = DirtyFlags::NONE;
        if self.background != newer.background
            || self.foreground != newer.foreground
            || self.border_color != newer.border_color
        {
            flags |= DirtyFlags::PAINT | DirtyFlags::DAMAGE;
        }
        if self.corner_radii != newer.corner_radii {
            flags |= DirtyFlags::PAINT | DirtyFlags::DAMAGE | DirtyFlags::SPATIAL;
        }
        if self.opacity != newer.opacity {
            let crosses_threshold = (self.opacity == 1.0) != (newer.opacity == 1.0)
                || (self.opacity == 0.0) != (newer.opacity == 0.0);
            if crosses_threshold {
                flags |= DirtyFlags::COMPOSITE
                    | DirtyFlags::SPATIAL
                    | DirtyFlags::SEMANTICS
                    | DirtyFlags::PAINT
                    | DirtyFlags::DAMAGE;
            } else {
                flags |= DirtyFlags::COMPOSITE | DirtyFlags::PAINT | DirtyFlags::DAMAGE;
            }
        }
        if self.layout != newer.layout
            || self.border_widths != newer.border_widths
            || self.font_size.0.to_bits() != newer.font_size.0.to_bits()
        {
            flags |= DirtyFlags::MEASURE
                | DirtyFlags::PLACE
                | DirtyFlags::SPATIAL
                | DirtyFlags::PAINT
                | DirtyFlags::DAMAGE
                | DirtyFlags::SEMANTICS;
        }
        flags
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::schema::Sizing;

    fn sample_style() -> ResolvedStyle {
        ResolvedStyle {
            layout: LayoutStyle::new(),
            background: Color::BLACK,
            foreground: Color::WHITE,
            border_color: Color::TRANSPARENT,
            border_widths: Edges::all(Px(0.0)),
            corner_radii: Corners::all(Px(0.0)),
            font_size: Px(14.0),
            opacity: 1.0,
        }
    }

    fn assert_bidirectional(a: &ResolvedStyle, b: &ResolvedStyle, expected: DirtyFlags) {
        assert_eq!(a.diff_dirty_flags(b), expected);
        assert_eq!(b.diff_dirty_flags(a), expected);
    }

    #[test]
    fn invalidation_classifier_matches_every_normative_row_bidirectionally() {
        let base = sample_style();
        assert_eq!(base.diff_dirty_flags(&base), DirtyFlags::NONE);

        let mut bg = base;
        bg.background = Color::from_rgba8_unpremultiplied(32, 64, 128, 255);
        assert_bidirectional(&base, &bg, DirtyFlags::PAINT | DirtyFlags::DAMAGE);

        let mut border_col = base;
        border_col.border_color = Color::WHITE;
        assert_bidirectional(&base, &border_col, DirtyFlags::PAINT | DirtyFlags::DAMAGE);

        let mut radius = base;
        radius.corner_radii = Corners::all(Px(6.0));
        assert_bidirectional(
            &base,
            &radius,
            DirtyFlags::PAINT | DirtyFlags::DAMAGE | DirtyFlags::SPATIAL,
        );

        let mut op_half = base;
        op_half.opacity = 0.5;
        let threshold_expected = DirtyFlags::COMPOSITE
            | DirtyFlags::SPATIAL
            | DirtyFlags::SEMANTICS
            | DirtyFlags::PAINT
            | DirtyFlags::DAMAGE;
        assert_bidirectional(&base, &op_half, threshold_expected);

        let mut op_six = base;
        op_six.opacity = 0.6;
        assert_bidirectional(
            &op_half,
            &op_six,
            DirtyFlags::COMPOSITE | DirtyFlags::PAINT | DirtyFlags::DAMAGE,
        );

        let mut op_zero = base;
        op_zero.opacity = 0.0;
        assert_bidirectional(&op_half, &op_zero, threshold_expected);

        let layout_expected = DirtyFlags::MEASURE
            | DirtyFlags::PLACE
            | DirtyFlags::SPATIAL
            | DirtyFlags::PAINT
            | DirtyFlags::DAMAGE
            | DirtyFlags::SEMANTICS;

        let mut border_w = base;
        border_w.border_widths = Edges::all(Px(1.0));
        assert_bidirectional(&base, &border_w, layout_expected);

        let mut padded = base;
        padded.layout = LayoutStyle::new()
            .with_width(Sizing::Fixed(Px(160.0)))
            .with_padding(Edges::all(Px(8.0)));
        assert_bidirectional(&base, &padded, layout_expected);
    }
}
