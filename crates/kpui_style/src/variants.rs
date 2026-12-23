// @author kongweiguang

//! State-based paint overrides, stable rule precedence, and the shared paint invalidation lattice.

use crate::palette::ColorVal;
use crate::schema::{LayoutStyle, PaintStyle};
use crate::shadow::Elevation;
use kpui_types::{Color, Corners, DirtyFlags, Edges, Px, StateMask};

/// Override values selected by an interaction pseudo-class rule.
///
/// Border metrics are included because state transitions can change layout and semantics as well as paint.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct PaintOverride {
    background: Option<ColorVal>,
    background_bottom: Option<ColorVal>,
    foreground: Option<ColorVal>,
    border_color: Option<ColorVal>,
    opacity: Option<f32>,
    border_widths: Option<Edges<Px>>,
    corner_radii: Option<Corners<Px>>,
}

impl PaintOverride {
    /// Creates an empty pseudo-class override.
    #[must_use]
    pub const fn new() -> Self {
        Self {
            background: None,
            background_bottom: None,
            foreground: None,
            border_color: None,
            opacity: None,
            border_widths: None,
            corner_radii: None,
        }
    }

    /// Overrides background color while the pseudo-class is active.
    #[must_use]
    pub const fn with_background(mut self, color: ColorVal) -> Self {
        self.background = Some(color);
        self.background_bottom = Some(color);
        self
    }

    /// Sets both color stops for a vertical gradient state override.
    #[must_use]
    pub const fn with_vertical_gradient(mut self, top: ColorVal, bottom: ColorVal) -> Self {
        self.background = Some(top);
        self.background_bottom = Some(bottom);
        self
    }

    /// Overrides the foreground color while the pseudo-class is active.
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

    /// Overrides all four border widths while the pseudo-class is active.
    #[must_use]
    pub const fn with_border_widths(mut self, border_widths: Edges<Px>) -> Self {
        self.border_widths = Some(border_widths);
        self
    }

    /// Overrides all four corner radii while the pseudo-class is active.
    #[must_use]
    pub const fn with_corner_radii(mut self, corner_radii: Corners<Px>) -> Self {
        self.corner_radii = Some(corner_radii);
        self
    }

    /// Returns the background override.
    #[must_use]
    pub const fn background(&self) -> Option<ColorVal> {
        self.background
    }

    /// Returns the bottom background override.
    #[must_use]
    pub const fn background_bottom(&self) -> Option<ColorVal> {
        self.background_bottom
    }

    /// Returns the foreground override.
    #[must_use]
    pub const fn foreground(&self) -> Option<ColorVal> {
        self.foreground
    }

    /// Returns the border color override.
    #[must_use]
    pub const fn border_color(&self) -> Option<ColorVal> {
        self.border_color
    }

    /// Returns the opacity override.
    #[must_use]
    pub const fn opacity(&self) -> Option<f32> {
        self.opacity
    }

    /// Returns the border width override.
    #[must_use]
    pub const fn border_widths(&self) -> Option<Edges<Px>> {
        self.border_widths
    }

    /// Returns the corner radius override.
    #[must_use]
    pub const fn corner_radii(&self) -> Option<Corners<Px>> {
        self.corner_radii
    }
}

/// Ordered pseudo-class rules with fixed semantic precedence and zero-allocation application.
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

    /// Appends a rule applied when `state` contains every bit in `mask`.
    #[must_use]
    pub fn with_rule(mut self, mask: StateMask, paint_override: PaintOverride) -> Self {
        if mask != StateMask::NONE {
            self.rules.push((mask, paint_override));
        }
        self
    }

    /// Returns the registered pseudo-class rules in insertion order.
    #[must_use]
    pub fn rules(&self) -> &[(StateMask, PaintOverride)] {
        &self.rules
    }

    /// Applies matching rules from lowest to highest semantic precedence without allocating.
    #[must_use]
    pub fn apply(&self, state: StateMask, mut paint: PaintStyle) -> PaintStyle {
        for rank in 0u8..=5 {
            for &(mask, ref override_values) in &self.rules {
                if rule_priority(mask) != rank || !state.contains(mask) {
                    continue;
                }
                if let Some(value) = override_values.background {
                    paint.background = value;
                }
                if let Some(value) = override_values.background_bottom {
                    paint.background_bottom = value;
                }
                if let Some(value) = override_values.foreground {
                    paint.foreground = value;
                }
                if let Some(value) = override_values.border_color {
                    paint.border_color = value;
                }
                if let Some(value) = override_values.opacity {
                    paint.opacity = value;
                }
                if let Some(value) = override_values.border_widths {
                    paint.border_widths = value;
                }
                if let Some(value) = override_values.corner_radii {
                    paint.corner_radii = value;
                }
            }
        }
        paint
    }
}

/// Maps compound masks to their strongest state so insertion order cannot weaken standard pseudo-class precedence.
const fn rule_priority(mask: StateMask) -> u8 {
    if mask.contains(StateMask::DISABLED) {
        5
    } else if mask.contains(StateMask::ACTIVE) {
        4
    } else if mask.contains(StateMask::FOCUS_VISIBLE) {
        3
    } else if mask.contains(StateMask::SELECTED) {
        2
    } else if mask.contains(StateMask::HOVER) {
        1
    } else {
        0
    }
}

/// Classifies changes to paint attributes using the shared invalidation lattice.
pub(crate) fn classify_paint_diff(previous: &PaintStyle, next: &PaintStyle) -> DirtyFlags {
    let mut flags = DirtyFlags::NONE;
    if previous.background() != next.background()
        || previous.background_bottom() != next.background_bottom()
        || previous.foreground() != next.foreground()
        || previous.border_color() != next.border_color()
        || previous.elevation() != next.elevation()
    {
        flags |= DirtyFlags::PAINT | DirtyFlags::DAMAGE;
    }
    if previous.corner_radii() != next.corner_radii() {
        flags |= DirtyFlags::PAINT | DirtyFlags::DAMAGE | DirtyFlags::SPATIAL;
    }
    if previous.opacity() != next.opacity() {
        let crosses_threshold = (previous.opacity() == 1.0) != (next.opacity() == 1.0)
            || (previous.opacity() == 0.0) != (next.opacity() == 0.0);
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
    if previous.border_widths() != next.border_widths()
        || previous.font_size().0.to_bits() != next.font_size().0.to_bits()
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

    /// Sets the pseudo-class variant set.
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
    pub(crate) background_bottom: Color,
    pub(crate) foreground: Color,
    pub(crate) border_color: Color,
    pub(crate) border_widths: Edges<Px>,
    pub(crate) corner_radii: Corners<Px>,
    pub(crate) font_size: Px,
    pub(crate) opacity: f32,
    pub(crate) elevation: Elevation,
}

impl ResolvedStyle {
    /// Returns the node layout geometry configuration.
    #[must_use]
    pub const fn layout(&self) -> &LayoutStyle {
        &self.layout
    }

    /// Returns the resolved premultiplied top-edge background color.
    #[must_use]
    pub const fn background(&self) -> Color {
        self.background
    }

    /// Returns the resolved premultiplied bottom-edge background color for `bg_color_b`.
    #[must_use]
    pub const fn background_bottom(&self) -> Color {
        self.background_bottom
    }

    /// Returns top and bottom colors in `QuadInstance.bg_color_a` / `bg_color_b` order.
    #[must_use]
    pub const fn background_gradient(&self) -> (Color, Color) {
        (self.background, self.background_bottom)
    }

    /// Returns the semantic elevation token resolved from the style.
    #[must_use]
    pub const fn elevation(&self) -> Elevation {
        self.elevation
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

    /// Computes the minimal safe invalidation flags between two resolved snapshots.
    #[must_use]
    pub fn diff_dirty_flags(&self, newer: &Self) -> DirtyFlags {
        let previous = resolved_paint(self);
        let next = resolved_paint(newer);
        let mut flags = classify_paint_diff(&previous, &next);
        if self.layout != newer.layout {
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

/// Converts resolved colors into literal paint values for the shared diff classifier.
fn resolved_paint(style: &ResolvedStyle) -> PaintStyle {
    PaintStyle::new()
        .with_vertical_gradient(
            ColorVal::literal(style.background),
            ColorVal::literal(style.background_bottom),
        )
        .with_foreground(ColorVal::literal(style.foreground))
        .with_border_color(ColorVal::literal(style.border_color))
        .with_border_widths(style.border_widths)
        .with_corner_radii(style.corner_radii)
        .with_font_size(style.font_size)
        .with_opacity(style.opacity)
        .with_elevation(style.elevation)
}

#[cfg(test)]
mod tests;
