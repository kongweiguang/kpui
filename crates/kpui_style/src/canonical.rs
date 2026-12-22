// @author kongweiguang

//! Style float canonicalization (`-0.0 -> +0.0`), validity checks, and deterministic 64-bit content hashing.

use crate::palette::{ColorVal, ThemeTokenId};
use crate::schema::{DisplayMode, LayoutStyle, PaintStyle, ScrollGutterPolicy, Sizing};
use crate::variants::{PaintOverride, StyleEntry, VariantSet};
use core::fmt;
use kpui_types::{Corners, Edges, Px, StyleId, mix64};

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
fn canon_non_neg_px(px: Px) -> Result<Px, StyleError> {
    let v = canon_f32(px.0)?;
    if v < 0.0 {
        return Err(StyleError::NegativeDimension);
    }
    Ok(Px(v))
}

#[inline]
fn canon_signed_px(px: Px) -> Result<Px, StyleError> {
    Ok(Px(canon_f32(px.0)?))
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

pub(crate) fn canonicalize_entry(entry: StyleEntry) -> Result<StyleEntry, StyleError> {
    let l = entry.layout();
    let cl = LayoutStyle::new()
        .with_display(l.display())
        .with_width(canon_sizing(l.width())?)
        .with_height(canon_sizing(l.height())?)
        .with_padding(canon_edges_non_neg(l.padding())?)
        .with_margin(canon_edges_signed(l.margin())?)
        .with_gap(canon_non_neg_px(l.gap())?)
        .with_scroll_gutter(l.scroll_gutter());

    let p = entry.paint();
    let font_px = canon_f32(p.font_size().0)?;
    if font_px <= 0.0 {
        return Err(StyleError::NegativeDimension);
    }
    let cp = PaintStyle::new()
        .with_background(p.background())
        .with_foreground(p.foreground())
        .with_border_color(p.border_color())
        .with_border_widths(canon_edges_non_neg(p.border_widths())?)
        .with_corner_radii(canon_corners(p.corner_radii())?)
        .with_font_size(Px(font_px))
        .with_opacity(canon_opacity(p.opacity())?);

    let mut cv = VariantSet::new();
    for &(mask, ref ov) in entry.variants().rules() {
        let mut cov = PaintOverride::new();
        if let Some(bg) = ov.background() {
            cov = cov.with_background(bg);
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

pub(crate) fn hash_canonical_entry(entry: &StyleEntry) -> u64 {
    let mut h = HashAcc::new();
    let l = entry.layout();
    let disp_tag = match l.display() {
        DisplayMode::FlexRow => 1,
        DisplayMode::FlexCol => 2,
        DisplayMode::Stack => 3,
        DisplayMode::Absolute => 4,
        DisplayMode::Scroll => 5,
        DisplayMode::Custom(id) => 0x100 | u64::from(id.0),
    };
    h.feed_u64(disp_tag);
    h.feed_sizing(l.width());
    h.feed_sizing(l.height());
    for e in [l.padding(), l.margin()] {
        for v in [e.top.0, e.right.0, e.bottom.0, e.left.0] {
            h.feed_f32(v);
        }
    }
    h.feed_f32(l.gap().0);
    let gutter_tag = match l.scroll_gutter() {
        ScrollGutterPolicy::Reserved => 1,
        ScrollGutterPolicy::Overlay => 2,
        ScrollGutterPolicy::AutoFirstPass => 3,
    };
    h.feed_u64(gutter_tag);

    let p = entry.paint();
    h.feed_color_val(p.background());
    h.feed_color_val(p.foreground());
    h.feed_color_val(p.border_color());
    for v in [
        p.border_widths().top.0,
        p.border_widths().right.0,
        p.border_widths().bottom.0,
        p.border_widths().left.0,
        p.corner_radii().top_left.0,
        p.corner_radii().top_right.0,
        p.corner_radii().bottom_right.0,
        p.corner_radii().bottom_left.0,
        p.font_size().0,
        p.opacity(),
    ] {
        h.feed_f32(v);
    }

    h.feed_u64(entry.variants().rules().len() as u64);
    for &(mask, ref ov) in entry.variants().rules() {
        h.feed_u64(u64::from(mask.0));
        if let Some(bg) = ov.background() {
            h.feed_color_val(bg);
        }
        if let Some(fg) = ov.foreground() {
            h.feed_color_val(fg);
        }
        if let Some(bc) = ov.border_color() {
            h.feed_color_val(bc);
        }
        if let Some(op) = ov.opacity() {
            h.feed_f32(op);
        }
    }
    h.0
}
