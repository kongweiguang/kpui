// @author kongweiguang

//! Semantic design tokens (`ThemeTokens`), palette mapping, and standard desktop visual kit (reusing Tier-1 `kpui_style`).

use kpui_types::{Color, Px};

pub use kpui_style::{
    ColorVal, DisplayMode, LayoutAlgoId, LayoutStyle, PaintOverride, PaintStyle, Palette,
    ResolvedStyle, ScrollGutterPolicy, Sizing, StyleEntry, StyleError, StyleTable, ThemeTokenId,
    VariantSet,
};

/// Semantic theme colors and corner-radius tokens (Seam Builder + `#[non_exhaustive]`: private fields, `with_*` builders, read-only getters).
///
/// Rationale: encapsulating fields lets `kpui_kit` add tokens such as `warning`, `selection_bg`, or spacing scales in minor versions without breaking downstream struct literals.
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq)]
pub struct ThemeTokens {
    background: Color,
    surface: Color,
    foreground: Color,
    primary: Color,
    border: Color,
    radius_md: Px,
}

impl Default for ThemeTokens {
    fn default() -> Self {
        Self::dark()
    }
}

impl ThemeTokens {
    /// Builds the high-contrast dark productivity default theme (aligned with `ja-docs` / `kode`).
    #[must_use]
    pub const fn dark() -> Self {
        Self {
            background: Color::from_rgba8_unpremultiplied(11, 14, 20, 255),
            surface: Color::from_rgba8_unpremultiplied(17, 21, 32, 255),
            foreground: Color::from_rgba8_unpremultiplied(230, 234, 242, 255),
            primary: Color::from_rgba8_unpremultiplied(99, 102, 241, 255),
            border: Color::from_rgba8_unpremultiplied(38, 45, 64, 255),
            radius_md: Px(6.0),
        }
    }

    /// Builds the clean, high-legibility light theme.
    #[must_use]
    pub const fn light() -> Self {
        Self {
            background: Color::from_rgba8_unpremultiplied(248, 250, 252, 255),
            surface: Color::from_rgba8_unpremultiplied(255, 255, 255, 255),
            foreground: Color::from_rgba8_unpremultiplied(15, 23, 42, 255),
            primary: Color::from_rgba8_unpremultiplied(79, 70, 229, 255),
            border: Color::from_rgba8_unpremultiplied(226, 232, 240, 255),
            radius_md: Px(6.0),
        }
    }

    /// Overrides the primary window background color.
    #[must_use]
    pub const fn with_background(mut self, background: Color) -> Self {
        self.background = background;
        self
    }

    /// Overrides the card and sidebar surface color.
    #[must_use]
    pub const fn with_surface(mut self, surface: Color) -> Self {
        self.surface = surface;
        self
    }

    /// Overrides the primary foreground color.
    #[must_use]
    pub const fn with_foreground(mut self, foreground: Color) -> Self {
        self.foreground = foreground;
        self
    }

    /// Overrides the primary brand accent color.
    #[must_use]
    pub const fn with_primary(mut self, primary: Color) -> Self {
        self.primary = primary;
        self
    }

    /// Overrides the default border color.
    #[must_use]
    pub const fn with_border(mut self, border: Color) -> Self {
        self.border = border;
        self
    }

    /// Overrides the medium control corner radius.
    #[must_use]
    pub const fn with_radius_md(mut self, radius_md: Px) -> Self {
        self.radius_md = radius_md;
        self
    }

    /// Returns the primary window background color.
    #[must_use]
    pub const fn background(&self) -> Color {
        self.background
    }

    /// Returns the surface fill color.
    #[must_use]
    pub const fn surface(&self) -> Color {
        self.surface
    }

    /// Returns the primary foreground color.
    #[must_use]
    pub const fn foreground(&self) -> Color {
        self.foreground
    }

    /// Returns the primary brand accent color.
    #[must_use]
    pub const fn primary(&self) -> Color {
        self.primary
    }

    /// Returns the default border color.
    #[must_use]
    pub const fn border(&self) -> Color {
        self.border
    }

    /// Returns the medium corner radius in logical pixels.
    #[must_use]
    pub const fn radius_md(&self) -> Px {
        self.radius_md
    }

    /// Exports these semantic theme tokens as a `Palette` for `kpui_style::StyleTable::resolve`.
    #[must_use]
    pub fn to_palette(&self) -> Palette {
        let mut palette = Palette::dark_default();
        let _ = palette.set(ThemeTokenId::BACKGROUND, self.background);
        let _ = palette.set(ThemeTokenId::SURFACE, self.surface);
        let _ = palette.set(ThemeTokenId::FOREGROUND, self.foreground);
        let _ = palette.set(ThemeTokenId::PRIMARY, self.primary);
        let _ = palette.set(ThemeTokenId::BORDER, self.border);
        palette
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kpui_types::{StateMask, StyleId};

    #[test]
    fn theme_tokens_bridge_cleanly_into_shared_kpui_style_table() {
        let custom = ThemeTokens::light().with_radius_md(Px(8.0));
        assert_eq!(custom.radius_md(), Px(8.0));
        let palette = custom.to_palette();

        let mut table = StyleTable::new();
        let card = StyleEntry::new()
            .with_paint(PaintStyle::new().with_background(ColorVal::token(ThemeTokenId::SURFACE)));
        let id = table.intern(card).unwrap();
        assert_ne!(id, StyleId::DEFAULT);
        let resolved = table.resolve(id, StateMask::NONE, &palette).unwrap();
        assert_eq!(resolved.background(), custom.surface());
    }
}
