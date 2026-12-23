// @author kongweiguang

//! Style float canonicalization (`-0.0 -> +0.0`), validity checks, and deterministic 64-bit content hashing.

use crate::palette::{ColorVal, ThemeTokenId};
use crate::schema::{
    AlignItems, DisplayMode, JustifyContent, LayoutStyle, PaintStyle, ScrollGutterPolicy, Sizing,
};
use crate::variants::{PaintOverride, StyleEntry, VariantSet};
use core::fmt;
use kpui_types::{Corners, Edges, MAX_LAYOUT_EXTENT_PX, Px, StyleId, mix64};

const MIN_GROW_WEIGHT: f32 = 1e-4;
const MAX_GROW_WEIGHT: f32 = 1e6;

/// Error returned during style interning validation or resolution.
#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StyleError {
    /// Style contains a `NaN` or infinite float.
    NonFiniteFloat,
    /// Dimension, padding, radius, or gap is negative, or font size is `<= 0.0`.
    NegativeDimension,
    /// `min` exceeds `max` in `MinMax` or `Grow`.
    MinExceedsMax,
    /// `Percent` value is negative.
    InvalidPercent,
    /// Nonzero `Grow` weight is outside the supported inclusive range.
    OutOfRangeWeight,
    /// A layout extent exceeds `MAX_LAYOUT_EXTENT_PX`.
    ExtentOutOfDomain,
    /// `AspectRatio` is `<= 0.0`.
    InvalidAspectRatio,
    /// `opacity` is outside the closed interval `0.0..=1.0`.
    InvalidOpacity,
    /// Queried an unregistered `StyleId`.
    UnknownStyleId(StyleId),
    /// Referenced a `ThemeTokenId` missing from the active `Palette`.
    UnknownThemeToken(ThemeTokenId),
    /// Style table or palette capacity is exhausted.
    CapacityExhausted,
}

impl fmt::Display for StyleError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NonFiniteFloat => write!(f, "style contains NaN or infinite float"),
            Self::NegativeDimension => write!(f, "style dimension must be non-negative"),
            Self::MinExceedsMax => write!(f, "minimum constraint exceeds maximum constraint"),
            Self::InvalidPercent => write!(f, "percentage sizing must be finite and >= 0.0"),
            Self::OutOfRangeWeight => write!(f, "nonzero grow weight must be within 1e-4..=1e6"),
            Self::ExtentOutOfDomain => write!(
                f,
                "layout extent must be within -{MAX_LAYOUT_EXTENT_PX}..={MAX_LAYOUT_EXTENT_PX}"
            ),
            Self::InvalidAspectRatio => write!(f, "aspect ratio must be finite and > 0.0"),
            Self::InvalidOpacity => write!(f, "opacity must be finite within 0.0..=1.0"),
            Self::UnknownStyleId(id) => write!(f, "unknown style id {}", id.0),
            Self::UnknownThemeToken(tok) => write!(f, "unknown theme token {}", tok.0),
            Self::CapacityExhausted => write!(f, "style catalog capacity exhausted"),
        }
    }
}

impl core::error::Error for StyleError {}

#[inline]
fn canon_f32(v: f32) -> Result<f32, StyleError> {
    if !v.is_finite() {
        return Err(StyleError::NonFiniteFloat);
    }
    Ok(if v == 0.0 { 0.0 } else { v })
}

#[inline]
/// Canonicalizes a non-negative extent and rejects values outside the shared layout domain.
fn canon_non_neg_px(px: Px) -> Result<Px, StyleError> {
    let v = canon_f32(px.0)?;
    if v < 0.0 {
        return Err(StyleError::NegativeDimension);
    }
    if v > MAX_LAYOUT_EXTENT_PX {
        return Err(StyleError::ExtentOutOfDomain);
    }
    Ok(Px(v))
}

/// Keeps signed margins within the supported `[-MAX_LAYOUT_EXTENT_PX, MAX_LAYOUT_EXTENT_PX]` domain.
#[inline]
fn canon_signed_px(px: Px) -> Result<Px, StyleError> {
    let value = canon_f32(px.0)?;
    if value.abs() > MAX_LAYOUT_EXTENT_PX {
        return Err(StyleError::ExtentOutOfDomain);
    }
    Ok(Px(value))
}

fn canon_edges_non_neg(e: Edges<Px>) -> Result<Edges<Px>, StyleError> {
    Ok(Edges::new(
        canon_non_neg_px(e.top)?,
        canon_non_neg_px(e.right)?,
        canon_non_neg_px(e.bottom)?,
        canon_non_neg_px(e.left)?,
    ))
}

fn canon_edges_signed(e: Edges<Px>) -> Result<Edges<Px>, StyleError> {
    Ok(Edges::new(
        canon_signed_px(e.top)?,
        canon_signed_px(e.right)?,
        canon_signed_px(e.bottom)?,
        canon_signed_px(e.left)?,
    ))
}

fn canon_corners(c: Corners<Px>) -> Result<Corners<Px>, StyleError> {
    Ok(Corners::new(
        canon_non_neg_px(c.top_left)?,
        canon_non_neg_px(c.top_right)?,
        canon_non_neg_px(c.bottom_right)?,
        canon_non_neg_px(c.bottom_left)?,
    ))
}

/// Canonicalizes one sizing constraint, including grow-weight and extent bounds.
fn canon_sizing(sizing: Sizing) -> Result<Sizing, StyleError> {
    match sizing {
        Sizing::Fixed(px) => Ok(Sizing::Fixed(canon_non_neg_px(px)?)),
        Sizing::Percent(p) => {
            let cp = canon_f32(p)?;
            if cp < 0.0 {
                return Err(StyleError::InvalidPercent);
            }
            Ok(Sizing::Percent(cp))
        }
        Sizing::FitContent => Ok(Sizing::FitContent),
        Sizing::MinMax { min, max } => {
            let cmin = canon_non_neg_px(min)?;
            let cmax = canon_non_neg_px(max)?;
            if cmin.0 > cmax.0 {
                return Err(StyleError::MinExceedsMax);
            }
            Ok(Sizing::MinMax {
                min: cmin,
                max: cmax,
            })
        }
        Sizing::Grow { weight, min, max } => {
            let cw = canon_f32(weight)?;
            if cw < 0.0 {
                return Err(StyleError::NegativeDimension);
            }
            if cw != 0.0 && !(MIN_GROW_WEIGHT..=MAX_GROW_WEIGHT).contains(&cw) {
                return Err(StyleError::OutOfRangeWeight);
            }
            let cmin = min.map(canon_non_neg_px).transpose()?;
            let cmax = max.map(canon_non_neg_px).transpose()?;
            if let (Some(lo), Some(hi)) = (cmin, cmax)
                && lo.0 > hi.0
            {
                return Err(StyleError::MinExceedsMax);
            }
            Ok(Sizing::Grow {
                weight: cw,
                min: cmin,
                max: cmax,
            })
        }
        Sizing::AspectRatio(r) => {
            let cr = canon_f32(r)?;
            if cr <= 0.0 {
                return Err(StyleError::InvalidAspectRatio);
            }
            Ok(Sizing::AspectRatio(cr))
        }
    }
}

fn canon_opacity(opacity: f32) -> Result<f32, StyleError> {
    let co = canon_f32(opacity)?;
    if !(0.0..=1.0).contains(&co) {
        return Err(StyleError::InvalidOpacity);
    }
    Ok(co)
}

/// Validates layout and paint values and canonicalizes every float before hashing.
pub(crate) fn canonicalize_entry(entry: StyleEntry) -> Result<StyleEntry, StyleError> {
    let l = entry.layout();
    let cl = LayoutStyle::new()
        .with_display(l.display())
        .with_width(canon_sizing(l.width())?)
        .with_height(canon_sizing(l.height())?)
        .with_padding(canon_edges_non_neg(l.padding())?)
        .with_margin(canon_edges_signed(l.margin())?)
        .with_gap(canon_non_neg_px(l.gap())?)
        .with_scroll_gutter(l.scroll_gutter())
        .with_justify_content(l.justify_content())
        .with_align_items(l.align_items());

    let p = entry.paint();
    let font_px = canon_f32(p.font_size().0)?;
    if font_px <= 0.0 {
        return Err(StyleError::NegativeDimension);
    }
    if font_px > MAX_LAYOUT_EXTENT_PX {
        return Err(StyleError::ExtentOutOfDomain);
    }
    let cp = PaintStyle::new()
        .with_background(p.background())
        .with_vertical_gradient(p.background(), p.background_bottom())
        .with_foreground(p.foreground())
        .with_border_color(p.border_color())
        .with_border_widths(canon_edges_non_neg(p.border_widths())?)
        .with_corner_radii(canon_corners(p.corner_radii())?)
        .with_font_size(Px(font_px))
        .with_opacity(canon_opacity(p.opacity())?)
        .with_elevation(p.elevation());

    let mut cv = VariantSet::new();
    for &(mask, ref ov) in entry.variants().rules() {
        let mut cov = PaintOverride::new();
        if let Some(top) = ov.background() {
            cov = match ov.background_bottom() {
                Some(bottom) => cov.with_vertical_gradient(top, bottom),
                None => cov.with_background(top),
            };
        }
        if let Some(fg) = ov.foreground() {
            cov = cov.with_foreground(fg);
        }
        if let Some(bc) = ov.border_color() {
            cov = cov.with_border_color(bc);
        }
        if let Some(op) = ov.opacity() {
            cov = cov.with_opacity(canon_opacity(op)?);
        }
        if let Some(widths) = ov.border_widths() {
            cov = cov.with_border_widths(canon_edges_non_neg(widths)?);
        }
        if let Some(radii) = ov.corner_radii() {
            cov = cov.with_corner_radii(canon_corners(radii)?);
        }
        cv = cv.with_rule(mask, cov);
    }

    Ok(StyleEntry::new()
        .with_layout(cl)
        .with_paint(cp)
        .with_variants(cv))
}

struct HashAcc(u64);

impl HashAcc {
    const fn new() -> Self {
        Self(0xcbf2_9ce4_8422_2325)
    }

    fn feed_u64(&mut self, v: u64) {
        self.0 = mix64(self.0 ^ v.wrapping_add(0x9e37_79b9_7f4a_7c15));
    }

    fn feed_f32(&mut self, v: f32) {
        self.feed_u64(u64::from(v.to_bits()));
    }

    fn feed_color_val(&mut self, c: ColorVal) {
        match c {
            ColorVal::Literal(col) => {
                self.feed_u64(1);
                self.feed_u64(u64::from(col.0));
            }
            ColorVal::Token { token, alpha_scale } => {
                self.feed_u64(2);
                self.feed_u64((u64::from(token.0) << 8) | u64::from(alpha_scale));
            }
        }
    }

    /// Feeds an optional color with a presence tag so absent and transparent overrides remain distinct.
    fn feed_optional_color_val(&mut self, value: Option<ColorVal>) {
        match value {
            Some(color) => {
                self.feed_u64(1);
                self.feed_color_val(color);
            }
            None => self.feed_u64(0),
        }
    }

    /// Feeds an optional opacity with a presence tag.
    fn feed_optional_f32(&mut self, value: Option<f32>) {
        match value {
            Some(number) => {
                self.feed_u64(1);
                self.feed_f32(number);
            }
            None => self.feed_u64(0),
        }
    }

    /// Feeds optional edge widths with a presence tag and fixed top-right-bottom-left order.
    fn feed_optional_edges(&mut self, value: Option<Edges<Px>>) {
        match value {
            Some(edges) => {
                self.feed_u64(1);
                for edge in [edges.top, edges.right, edges.bottom, edges.left] {
                    self.feed_f32(edge.0);
                }
            }
            None => self.feed_u64(0),
        }
    }

    /// Feeds optional corner radii with a presence tag and fixed clockwise order.
    fn feed_optional_corners(&mut self, value: Option<Corners<Px>>) {
        match value {
            Some(corners) => {
                self.feed_u64(1);
                for radius in [
                    corners.top_left,
                    corners.top_right,
                    corners.bottom_right,
                    corners.bottom_left,
                ] {
                    self.feed_f32(radius.0);
                }
            }
            None => self.feed_u64(0),
        }
    }

    fn feed_sizing(&mut self, s: Sizing) {
        match s {
            Sizing::Fixed(px) => {
                self.feed_u64(1);
                self.feed_f32(px.0);
            }
            Sizing::Percent(p) => {
                self.feed_u64(2);
                self.feed_f32(p);
            }
            Sizing::FitContent => self.feed_u64(3),
            Sizing::MinMax { min, max } => {
                self.feed_u64(4);
                self.feed_f32(min.0);
                self.feed_f32(max.0);
            }
            Sizing::Grow { weight, min, max } => {
                self.feed_u64(5);
                self.feed_f32(weight);
                self.feed_f32(min.map_or(-1.0, |v| v.0));
                self.feed_f32(max.map_or(-1.0, |v| v.0));
            }
            Sizing::AspectRatio(r) => {
                self.feed_u64(6);
                self.feed_f32(r);
            }
        }
    }
}

/// Hashes a canonical style with explicit tags for enum variants and optional override fields.
pub(crate) fn hash_canonical_entry(entry: &StyleEntry) -> u64 {
    let mut h = HashAcc::new();
    let layout = entry.layout();
    match layout.display() {
        DisplayMode::FlexRow => h.feed_u64(1),
        DisplayMode::FlexCol => h.feed_u64(2),
        DisplayMode::Stack => h.feed_u64(3),
        DisplayMode::Absolute => h.feed_u64(4),
        DisplayMode::Scroll => h.feed_u64(5),
        DisplayMode::Overlay => h.feed_u64(6),
        DisplayMode::Custom(id) => {
            h.feed_u64(7);
            h.feed_u64(u64::from(id.0));
        }
    }
    h.feed_sizing(layout.width());
    h.feed_sizing(layout.height());
    for edges in [layout.padding(), layout.margin()] {
        for value in [edges.top, edges.right, edges.bottom, edges.left] {
            h.feed_f32(value.0);
        }
    }
    h.feed_f32(layout.gap().0);
    let gutter_tag = match layout.scroll_gutter() {
        ScrollGutterPolicy::Reserved => 1,
        ScrollGutterPolicy::Overlay => 2,
        ScrollGutterPolicy::AutoFirstPass => 3,
    };
    h.feed_u64(gutter_tag);

    match layout.align_items() {
        AlignItems::Start => h.feed_u64(1),
        AlignItems::End => h.feed_u64(2),
        AlignItems::Center => h.feed_u64(3),
        AlignItems::Stretch => h.feed_u64(4),
        AlignItems::Baseline => h.feed_u64(5),
    }
    match layout.justify_content() {
        JustifyContent::Start => h.feed_u64(1),
        JustifyContent::End => h.feed_u64(2),
        JustifyContent::Center => h.feed_u64(3),
        JustifyContent::SpaceBetween => h.feed_u64(4),
        JustifyContent::SpaceAround => h.feed_u64(5),
        JustifyContent::SpaceEvenly => h.feed_u64(6),
    }

    let paint = entry.paint();
    h.feed_color_val(paint.background());
    h.feed_color_val(paint.background_bottom());
    h.feed_u64(u64::from(paint.elevation() as u8));
    h.feed_color_val(paint.foreground());
    h.feed_color_val(paint.border_color());
    for value in [
        paint.border_widths().top.0,
        paint.border_widths().right.0,
        paint.border_widths().bottom.0,
        paint.border_widths().left.0,
        paint.corner_radii().top_left.0,
        paint.corner_radii().top_right.0,
        paint.corner_radii().bottom_right.0,
        paint.corner_radii().bottom_left.0,
        paint.font_size().0,
        paint.opacity(),
    ] {
        h.feed_f32(value);
    }

    h.feed_u64(entry.variants().rules().len() as u64);
    for &(mask, ref override_values) in entry.variants().rules() {
        h.feed_u64(u64::from(mask.0));
        h.feed_optional_color_val(override_values.background());
        h.feed_optional_color_val(override_values.background_bottom());
        h.feed_optional_color_val(override_values.foreground());
        h.feed_optional_color_val(override_values.border_color());
        h.feed_optional_f32(override_values.opacity());
        h.feed_optional_edges(override_values.border_widths());
        h.feed_optional_corners(override_values.corner_radii());
    }
    h.0
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Confirms signed margins normalize negative zero while other spacing stays non-negative.
    #[test]
    fn signed_margin_is_accepted_and_nonnegative_spacing_is_rejected() {
        let layout =
            LayoutStyle::new().with_margin(Edges::new(Px(-2.5), Px(-0.0), Px(1.0), Px(-4.0)));
        let canonical = canonicalize_entry(StyleEntry::new().with_layout(layout)).unwrap();
        assert_eq!(canonical.layout().margin().top, Px(-2.5));
        assert_eq!(
            canonical.layout().margin().right.0.to_bits(),
            0.0_f32.to_bits()
        );

        let negative_gap = LayoutStyle::new().with_gap(Px(-1.0));
        assert_eq!(
            canonicalize_entry(StyleEntry::new().with_layout(negative_gap)),
            Err(StyleError::NegativeDimension)
        );
        let negative_padding = LayoutStyle::new().with_padding(Edges::all(Px(-1.0)));
        assert_eq!(
            canonicalize_entry(StyleEntry::new().with_layout(negative_padding)),
            Err(StyleError::NegativeDimension)
        );
        let negative_border = PaintStyle::new().with_border_widths(Edges::all(Px(-1.0)));
        assert_eq!(
            canonicalize_entry(StyleEntry::new().with_paint(negative_border)),
            Err(StyleError::NegativeDimension)
        );
    }

    /// Rejects non-finite values independently at each layout and border spacing boundary.
    #[test]
    fn signed_margin_and_nonnegative_spacing_reject_non_finite_values() {
        let margin = LayoutStyle::new().with_margin(Edges::all(Px(f32::NAN)));
        let gap = LayoutStyle::new().with_gap(Px(f32::INFINITY));
        let padding = LayoutStyle::new().with_padding(Edges::all(Px(f32::NEG_INFINITY)));
        let border = PaintStyle::new().with_border_widths(Edges::all(Px(f32::INFINITY)));
        for entry in [
            StyleEntry::new().with_layout(margin),
            StyleEntry::new().with_layout(gap),
            StyleEntry::new().with_layout(padding),
            StyleEntry::new().with_paint(border),
        ] {
            assert_eq!(canonicalize_entry(entry), Err(StyleError::NonFiniteFloat));
        }
    }
}
