// @author kongweiguang

//! Semantic design tokens and their shared `kpui_style::Palette` projection.

use kpui_types::{Color, Point, Px};

use crate::{Elevation, Palette, ShadowSpec, ThemeTokenId};

/// Provides deterministic low-to-high theme shadow parameters shared by light and dark palettes.
const fn base_shadow_specs() -> [ShadowSpec; 6] {
    [
        ShadowSpec::new(
            Px(0.0),
            Px(0.0),
            Point::new(Px(0.0), Px(0.0)),
            crate::ColorVal::literal(Color::TRANSPARENT),
        ),
        ShadowSpec::new(
            Px(2.0),
            Px(0.0),
            Point::new(Px(0.0), Px(1.0)),
            crate::ColorVal::literal(Color::from_rgba8_unpremultiplied(0, 0, 0, 48)),
        ),
        ShadowSpec::new(
            Px(4.0),
            Px(0.0),
            Point::new(Px(0.0), Px(2.0)),
            crate::ColorVal::literal(Color::from_rgba8_unpremultiplied(0, 0, 0, 72)),
        ),
        ShadowSpec::new(
            Px(8.0),
            Px(0.0),
            Point::new(Px(0.0), Px(4.0)),
            crate::ColorVal::literal(Color::from_rgba8_unpremultiplied(0, 0, 0, 96)),
        ),
        ShadowSpec::new(
            Px(12.0),
            Px(0.0),
            Point::new(Px(0.0), Px(6.0)),
            crate::ColorVal::literal(Color::from_rgba8_unpremultiplied(0, 0, 0, 120)),
        ),
        ShadowSpec::new(
            Px(18.0),
            Px(0.0),
            Point::new(Px(0.0), Px(8.0)),
            crate::ColorVal::literal(Color::from_rgba8_unpremultiplied(0, 0, 0, 144)),
        ),
    ]
}

/// Semantic theme colors and corner radius, kept private so new tokens remain `SemVer` compatible.
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq)]
pub struct ThemeTokens {
    background: Color,
    surface: Color,
    foreground: Color,
    primary: Color,
    border: Color,
    radius_md: Px,
    accent: Color,
    muted: Color,
    warning: Color,
    danger: Color,
    selection_bg: Color,
    shadow_specs: [ShadowSpec; 6],
}

impl Default for ThemeTokens {
    fn default() -> Self {
        Self::dark()
    }
}

impl ThemeTokens {
    /// Palette slot used for secondary text and subdued icons.
    pub const MUTED_TOKEN: ThemeTokenId = ThemeTokenId(7);
    /// Palette slot used for warnings and caution indicators.
    pub const WARNING_TOKEN: ThemeTokenId = ThemeTokenId(8);
    /// Palette slot used for selected text and rows.
    pub const SELECTION_BACKGROUND_TOKEN: ThemeTokenId = ThemeTokenId(9);

    /// Builds the dark productivity theme with every semantic palette slot populated.
    #[must_use]
    pub const fn dark() -> Self {
        Self {
            background: Color::from_rgba8_unpremultiplied(11, 14, 20, 255),
            surface: Color::from_rgba8_unpremultiplied(17, 21, 32, 255),
            foreground: Color::from_rgba8_unpremultiplied(230, 234, 242, 255),
            primary: Color::from_rgba8_unpremultiplied(99, 102, 241, 255),
            border: Color::from_rgba8_unpremultiplied(38, 45, 64, 255),
            radius_md: Px(6.0),
            accent: Color::from_rgba8_unpremultiplied(129, 140, 248, 255),
            muted: Color::from_rgba8_unpremultiplied(148, 163, 184, 255),
            warning: Color::from_rgba8_unpremultiplied(245, 158, 11, 255),
            danger: Color::from_rgba8_unpremultiplied(239, 68, 68, 255),
            selection_bg: Color::from_rgba8_unpremultiplied(36, 59, 100, 255),
            shadow_specs: base_shadow_specs(),
        }
    }

    /// Builds the light productivity theme with every semantic palette slot populated.
    #[must_use]
    pub const fn light() -> Self {
        Self {
            background: Color::from_rgba8_unpremultiplied(248, 250, 252, 255),
            surface: Color::from_rgba8_unpremultiplied(255, 255, 255, 255),
            foreground: Color::from_rgba8_unpremultiplied(15, 23, 42, 255),
            primary: Color::from_rgba8_unpremultiplied(79, 70, 229, 255),
            border: Color::from_rgba8_unpremultiplied(226, 232, 240, 255),
            radius_md: Px(6.0),
            accent: Color::from_rgba8_unpremultiplied(67, 56, 202, 255),
            muted: Color::from_rgba8_unpremultiplied(102, 112, 133, 255),
            warning: Color::from_rgba8_unpremultiplied(181, 71, 8, 255),
            danger: Color::from_rgba8_unpremultiplied(180, 35, 24, 255),
            selection_bg: Color::from_rgba8_unpremultiplied(220, 235, 255, 255),
            shadow_specs: base_shadow_specs(),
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

    /// Overrides the primary brand color while preserving the earlier `primary` API.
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

    /// Overrides the secondary semantic accent color.
    #[must_use]
    pub const fn with_accent(mut self, accent: Color) -> Self {
        self.accent = accent;
        self
    }

    /// Overrides the subdued foreground color used for secondary information.
    #[must_use]
    pub const fn with_muted(mut self, muted: Color) -> Self {
        self.muted = muted;
        self
    }

    /// Overrides the warning and caution color.
    #[must_use]
    pub const fn with_warning(mut self, warning: Color) -> Self {
        self.warning = warning;
        self
    }

    /// Overrides the danger and error color.
    #[must_use]
    pub const fn with_danger(mut self, danger: Color) -> Self {
        self.danger = danger;
        self
    }

    /// Overrides the selected text or row background color.
    #[must_use]
    pub const fn with_selection_bg(mut self, selection_bg: Color) -> Self {
        self.selection_bg = selection_bg;
        self
    }

    /// Sets the shadow specification selected by an elevation token.
    #[must_use]
    pub fn with_shadow_spec(mut self, elevation: Elevation, spec: ShadowSpec) -> Self {
        self.shadow_specs[elevation.index()] = spec;
        self
    }

    /// Returns the shadow specification selected by an elevation token.
    #[must_use]
    pub const fn shadow_spec(&self, elevation: Elevation) -> ShadowSpec {
        self.shadow_specs[elevation.index()]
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

    /// Returns the primary brand color.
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

    /// Returns the secondary semantic accent color.
    #[must_use]
    pub const fn accent(&self) -> Color {
        self.accent
    }

    /// Returns the subdued foreground color.
    #[must_use]
    pub const fn muted(&self) -> Color {
        self.muted
    }

    /// Returns the warning color.
    #[must_use]
    pub const fn warning(&self) -> Color {
        self.warning
    }

    /// Returns the danger color.
    #[must_use]
    pub const fn danger(&self) -> Color {
        self.danger
    }

    /// Returns the selected text or row background color.
    #[must_use]
    pub const fn selection_bg(&self) -> Color {
        self.selection_bg
    }

    /// Applies every semantic color to an existing palette, preserving its revision history.
    pub fn apply_to_palette(&self, palette: &mut Palette) -> Result<(), crate::StyleError> {
        let entries = [
            (ThemeTokenId::BACKGROUND, self.background),
            (ThemeTokenId::SURFACE, self.surface),
            (ThemeTokenId::FOREGROUND, self.foreground),
            (ThemeTokenId::PRIMARY, self.primary),
            (ThemeTokenId::BORDER, self.border),
            (ThemeTokenId::ACCENT, self.accent),
            (ThemeTokenId::DANGER, self.danger),
            (Self::MUTED_TOKEN, self.muted),
            (Self::WARNING_TOKEN, self.warning),
            (Self::SELECTION_BACKGROUND_TOKEN, self.selection_bg),
        ];
        for (token, color) in entries {
            palette.set(token, color)?;
        }
        Ok(())
    }

    /// Maps every semantic token into a new shared palette.
    #[must_use]
    pub fn to_palette(&self) -> Palette {
        let mut palette = Palette::new();
        let _ = self.apply_to_palette(&mut palette);
        palette
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{ColorVal, PaintStyle, StyleEntry, StyleTable};
    use kpui_types::{StateMask, StyleId};

    /// Keeps existing builder methods and checks every new semantic slot reaches the palette.
    #[test]
    fn legacy_builders_and_expanded_palette_projection_remain_available() {
        let custom = ThemeTokens::light()
            .with_radius_md(Px(8.0))
            .with_background(Color::BLACK)
            .with_surface(Color::WHITE)
            .with_primary(Color::WHITE)
            .with_accent(Color::BLACK)
            .with_muted(Color::BLACK)
            .with_warning(Color::BLACK)
            .with_danger(Color::BLACK)
            .with_selection_bg(Color::BLACK);
        assert_eq!(custom.radius_md(), Px(8.0));
        assert_eq!(custom.background(), Color::BLACK);
        assert_eq!(custom.surface(), Color::WHITE);
        assert_eq!(custom.shadow_spec(Elevation::Low).sigma(), Px(2.0));
        let custom_shadow = ShadowSpec::new(
            Px(6.0),
            Px(1.0),
            Point::new(Px(0.0), Px(3.0)),
            ColorVal::literal(Color::BLACK),
        );
        let custom = custom.with_shadow_spec(Elevation::Modal, custom_shadow);
        assert_eq!(custom.shadow_spec(Elevation::Modal), custom_shadow);
        let palette = custom.to_palette();

        let mut table = StyleTable::new();
        let card = StyleEntry::new()
            .with_paint(PaintStyle::new().with_background(ColorVal::token(ThemeTokenId::SURFACE)));
        let id = table.intern(card).unwrap();
        assert_ne!(id, StyleId::DEFAULT);
        let resolved = table.resolve(id, StateMask::NONE, &palette).unwrap();
        assert_eq!(resolved.background(), custom.surface());
        for token in [
            ThemeTokenId(5),
            ThemeTokenId(6),
            ThemeTokenId(7),
            ThemeTokenId(8),
            ThemeTokenId(9),
        ] {
            assert_eq!(palette.get(token), Some(Color::BLACK));
        }
    }
}
