// @author kongweiguang

//! Semantic theme color token `ThemeTokenId`, scalable `ColorVal`, and versioned `Palette`.

use crate::table::StyleError;
use kpui_types::{Color, Revision};

/// Semantic theme palette slot identifier (2 bytes).
///
/// Rationale: storing compact token indices in `StyleEntry` instead of concrete RGB values lets light/dark theme switches
/// bump the `Palette` revision and mark `DirtyFlags::PAINT | DirtyFlags::DAMAGE` without rebuilding `StyleTable` or changing node `StyleId`s.
#[repr(transparent)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct ThemeTokenId(pub u16);

impl ThemeTokenId {
    /// Primary window background color token.
    pub const BACKGROUND: Self = Self(0);
    /// Card and sidebar surface color token.
    pub const SURFACE: Self = Self(1);
    /// Primary text foreground color token.
    pub const FOREGROUND: Self = Self(2);
    /// Primary brand accent color token.
    pub const PRIMARY: Self = Self(3);
    /// Default divider and border color token.
    pub const BORDER: Self = Self(4);
    /// Secondary hover highlight color token.
    pub const ACCENT: Self = Self(5);
    /// Danger and error indicator color token.
    pub const DANGER: Self = Self(6);
    /// Maximum number of token slots in a single palette.
    pub const MAX_SLOTS: usize = 512;
}

/// Style color value: either a semantic `Palette` token with alpha scaling or a premultiplied literal `Color`.
#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ColorVal {
    /// Directly encoded premultiplied `sRGB` `Color` literal.
    Literal(Color),
    /// Semantic theme token scaled across all four premultiplied channels by `alpha_scale / 255`.
    Token {
        token: ThemeTokenId,
        alpha_scale: u8,
    },
}

impl Default for ColorVal {
    fn default() -> Self {
        Self::TRANSPARENT
    }
}

impl ColorVal {
    /// Fully transparent default color value.
    pub const TRANSPARENT: Self = Self::Literal(Color::TRANSPARENT);

    /// Constructs a literal premultiplied color value.
    #[inline]
    #[must_use]
    pub const fn literal(color: Color) -> Self {
        Self::Literal(color)
    }

    /// Constructs a semantic theme token reference at `100%` opacity (`255`).
    #[inline]
    #[must_use]
    pub const fn token(token: ThemeTokenId) -> Self {
        Self::Token {
            token,
            alpha_scale: 255,
        }
    }

    /// Constructs a semantic theme token reference scaled by `0..=255` alpha (e.g., translucent primary selection fill).
    #[inline]
    #[must_use]
    pub const fn token_with_alpha(token: ThemeTokenId, alpha_scale: u8) -> Self {
        Self::Token { token, alpha_scale }
    }

    /// Resolves to a final premultiplied `Color` against `palette`; returns a structured `StyleError` if the token is missing.
    pub fn resolve(self, palette: &Palette) -> Result<Color, StyleError> {
        match self {
            Self::Literal(c) => Ok(c),
            Self::Token { token, alpha_scale } => {
                let base = palette
                    .get(token)
                    .ok_or(StyleError::UnknownThemeToken(token))?;
                if alpha_scale == 255 {
                    return Ok(base);
                }
                let [pr, pg, pb, a] = base.to_rgba8_premul();
                let scale = u16::from(alpha_scale);
                let sr = ((u16::from(pr) * scale + 127) / 255) as u8;
                let sg = ((u16::from(pg) * scale + 127) / 255) as u8;
                let sb = ((u16::from(pb) * scale + 127) / 255) as u8;
                let sa = ((u16::from(a) * scale + 127) / 255) as u8;
                Ok(Color::from_rgba8_premul(sr, sg, sb, sa))
            }
        }
    }
}

/// Encapsulated map from semantic tokens to premultiplied `Color`, carrying a monotonic `Revision` for live theme switching.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Palette {
    slots: Vec<Option<Color>>,
    revision: Revision,
}

impl Default for Palette {
    fn default() -> Self {
        Self::dark_default()
    }
}

impl Palette {
    /// Creates an empty palette starting at `Revision::INITIAL`.
    #[must_use]
    pub fn new() -> Self {
        Self {
            slots: Vec::new(),
            revision: Revision::INITIAL,
        }
    }

    /// Builds the built-in dark productivity palette with all core semantic tokens populated.
    #[must_use]
    pub fn dark_default() -> Self {
        let mut p = Self::new();
        p.slots = vec![
            Some(Color::from_rgba8_unpremultiplied(11, 14, 20, 255)),
            Some(Color::from_rgba8_unpremultiplied(17, 21, 32, 255)),
            Some(Color::from_rgba8_unpremultiplied(230, 234, 242, 255)),
            Some(Color::from_rgba8_unpremultiplied(99, 102, 241, 255)),
            Some(Color::from_rgba8_unpremultiplied(38, 45, 64, 255)),
            Some(Color::from_rgba8_unpremultiplied(30, 41, 59, 255)),
            Some(Color::from_rgba8_unpremultiplied(239, 68, 68, 255)),
        ];
        p
    }

    /// Builds a built-in light productivity palette with all core semantic tokens populated.
    #[must_use]
    pub fn light_default() -> Self {
        let mut palette = Self::new();
        palette.slots = vec![
            Some(Color::from_rgba8_unpremultiplied(250, 250, 252, 255)),
            Some(Color::from_rgba8_unpremultiplied(255, 255, 255, 255)),
            Some(Color::from_rgba8_unpremultiplied(29, 36, 51, 255)),
            Some(Color::from_rgba8_unpremultiplied(21, 94, 239, 255)),
            Some(Color::from_rgba8_unpremultiplied(152, 162, 179, 255)),
            Some(Color::from_rgba8_unpremultiplied(220, 235, 255, 255)),
            Some(Color::from_rgba8_unpremultiplied(180, 35, 24, 255)),
        ];
        palette
    }

    /// Inserts or updates a semantic token color; advances `revision` only when the value actually changes to avoid redundant repaints.
    pub fn set(&mut self, token: ThemeTokenId, color: Color) -> Result<(), StyleError> {
        let idx = usize::from(token.0);
        if idx >= ThemeTokenId::MAX_SLOTS {
            return Err(StyleError::CapacityExhausted);
        }
        if idx >= self.slots.len() {
            self.slots.resize(idx + 1, None);
        }
        if self.slots[idx] != Some(color) {
            self.slots[idx] = Some(color);
            self.revision = self.revision.next();
        }
        Ok(())
    }

    /// Returns the current premultiplied color for `token`.
    #[inline]
    #[must_use]
    pub fn get(&self, token: ThemeTokenId) -> Option<Color> {
        self.slots.get(usize::from(token.0)).copied().flatten()
    }

    /// Returns the palette's current monotonic revision.
    #[inline]
    #[must_use]
    pub const fn revision(&self) -> Revision {
        self.revision
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Confirms all core tokens are populated and differ from the dark palette.
    #[test]
    fn light_default_populates_core_tokens_and_differs_from_dark_default() {
        let light = Palette::light_default();
        let dark = Palette::dark_default();
        for token in [
            ThemeTokenId::BACKGROUND,
            ThemeTokenId::SURFACE,
            ThemeTokenId::FOREGROUND,
            ThemeTokenId::PRIMARY,
            ThemeTokenId::BORDER,
            ThemeTokenId::ACCENT,
            ThemeTokenId::DANGER,
        ] {
            assert!(light.get(token).is_some());
        }
        assert_ne!(light, dark);
    }
}
