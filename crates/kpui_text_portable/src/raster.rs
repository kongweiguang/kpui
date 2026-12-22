// @author kongweiguang

//! Deterministic outline and embedded coverage rasterization through Skrifa.

use crate::fonts::FONTS;
use crate::shaper::font::GlyphRasterDescriptor;
use kpui_text::{GlyphBitmap, GlyphRasterRequest, TextError};
use skrifa::{
    FontRef, GlyphId, MetadataProvider, bitmap::BitmapData, instance::Size, outline::OutlinePen,
};

#[derive(Default)]
struct OutlinePath {
    contours: Vec<Vec<(f32, f32)>>,
    current: Option<(f32, f32)>,
}

impl OutlinePen for OutlinePath {
    /// Begins a contour at one scaled outline point.
    fn move_to(&mut self, x: f32, y: f32) {
        self.contours.push(vec![(x, y)]);
        self.current = Some((x, y));
    }
    /// Appends a straight outline edge.
    fn line_to(&mut self, x: f32, y: f32) {
        self.push_point((x, y));
    }
    /// Flattens one quadratic segment into deterministic fixed subdivisions.
    fn quad_to(&mut self, cx: f32, cy: f32, x: f32, y: f32) {
        if let Some((sx, sy)) = self.current {
            for step in 1..=8 {
                let t = step as f32 / 8.0;
                let inv = 1.0 - t;
                self.push_point((
                    inv * inv * sx + 2.0 * inv * t * cx + t * t * x,
                    inv * inv * sy + 2.0 * inv * t * cy + t * t * y,
                ));
            }
        }
    }
    /// Flattens one cubic segment into deterministic fixed subdivisions.
    fn curve_to(&mut self, c0x: f32, c0y: f32, c1x: f32, c1y: f32, x: f32, y: f32) {
        if let Some((sx, sy)) = self.current {
            for step in 1..=12 {
                let t = step as f32 / 12.0;
                let inv = 1.0 - t;
                self.push_point((
                    inv.powi(3) * sx
                        + 3.0 * inv.powi(2) * t * c0x
                        + 3.0 * inv * t * t * c1x
                        + t.powi(3) * x,
                    inv.powi(3) * sy
                        + 3.0 * inv.powi(2) * t * c0y
                        + 3.0 * inv * t * t * c1y
                        + t.powi(3) * y,
                ));
            }
        }
    }
    /// Closes the current contour for nonzero winding coverage tests.
    fn close(&mut self) {
        if let Some(contour) = self.contours.last_mut()
            && let Some(first) = contour.first().copied()
        {
            if contour.last().copied() != Some(first) {
                contour.push(first);
            }
            self.current = Some(first);
        }
    }
}

impl OutlinePath {
    /// Appends a point to the active contour and updates the pen location.
    fn push_point(&mut self, point: (f32, f32)) {
        if let Some(contour) = self.contours.last_mut() {
            contour.push(point);
        }
        self.current = Some(point);
    }
}

/// Rasterizes one glyph through Skrifa outlines, bitmap masks, or a visible missing-glyph box.
pub(crate) fn rasterize(
    request: &GlyphRasterRequest,
    descriptor: GlyphRasterDescriptor,
) -> Result<GlyphBitmap, TextError> {
    let size = request.font_size().0 * request.scale_factor().get() as f32;
    if !size.is_finite() || size <= 0.0 {
        return Err(TextError::InvalidRasterRequest);
    }
    let Some(asset) = FONTS.iter().find(|asset| asset.id == descriptor.font_id) else {
        return fallback_box(size, descriptor.italic);
    };
    if descriptor.missing {
        return fallback_box(size, descriptor.italic);
    }
    let font = FontRef::new(asset.bytes).map_err(|_| TextError::BackendUnavailable)?;
    let glyph_id = GlyphId::new(request.glyph_id());
    if let Some(bitmap) = rasterize_bitmap(&font, glyph_id, size)? {
        return Ok(bitmap);
    }
    let location = if asset.kind == crate::fonts::FontKind::Variable {
        font.axes()
            .location([("wght", f32::from(descriptor.weight))])
    } else {
        skrifa::instance::Location::default()
    };
    let Some(outline) = font.outline_glyphs().get(glyph_id) else {
        return fallback_box(size, descriptor.italic);
    };
    let mut path = OutlinePath::default();
    outline
        .draw(
            skrifa::outline::DrawSettings::unhinted(Size::new(size), &location),
            &mut path,
        )
        .map_err(|_| TextError::InvalidRasterRequest)?;
    if path.contours.iter().all(|contour| contour.len() < 3) {
        return blank_bitmap();
    }
    if descriptor.italic && asset.kind != crate::fonts::FontKind::Italic {
        shear_path(&mut path, 0.2);
    }
    rasterize_path(&path)
}

/// Converts a Skrifa embedded bitmap mask or BGRA alpha plane to one-channel coverage.
fn rasterize_bitmap(
    font: &FontRef<'_>,
    glyph_id: GlyphId,
    requested_size: f32,
) -> Result<Option<GlyphBitmap>, TextError> {
    let Some(glyph) = font
        .bitmap_strikes()
        .glyph_for_size(Size::new(requested_size), glyph_id)
    else {
        return Ok(None);
    };
    let width = u16::try_from(glyph.width).map_err(|_| TextError::InvalidRasterRequest)?;
    let height = u16::try_from(glyph.height).map_err(|_| TextError::InvalidRasterRequest)?;
    let coverage = match glyph.data {
        BitmapData::Bgra(bytes) => bytes.chunks_exact(4).map(|pixel| pixel[3]).collect(),
        BitmapData::Mask(mask) => decode_mask(mask.data, width, height, mask.bpp, mask.is_packed)?,
        BitmapData::Png(_) => return Ok(None),
    };
    let bearing_x = glyph
        .inner_bearing_x
        .round()
        .clamp(f32::from(i16::MIN), f32::from(i16::MAX)) as i16;
    let bearing_y = (f32::from(height) + glyph.inner_bearing_y)
        .round()
        .clamp(f32::from(i16::MIN), f32::from(i16::MAX)) as i16;
    GlyphBitmap::new(width, height, bearing_x, bearing_y, coverage).map(Some)
}

/// Expands 1-, 2-, 4-, or 8-bit embedded masks to grayscale coverage.
fn decode_mask(
    data: &[u8],
    width: u16,
    height: u16,
    bpp: u8,
    packed: bool,
) -> Result<Vec<u8>, TextError> {
    if !matches!(bpp, 1 | 2 | 4 | 8) {
        return Err(TextError::InvalidRasterRequest);
    }
    let row_bits = usize::from(width).saturating_mul(usize::from(bpp));
    let row_bytes = row_bits.saturating_add(7) / 8;
    let required = row_bytes.saturating_mul(usize::from(height));
    if data.len() < required {
        return Err(TextError::InvalidRasterRequest);
    }
    let mut output = Vec::with_capacity(usize::from(width).saturating_mul(usize::from(height)));
    let maximum = (1u16 << bpp) - 1;
    for y in 0..usize::from(height) {
        for x in 0..usize::from(width) {
            let bit = x * usize::from(bpp);
            let byte = data[y * row_bytes + bit / 8];
            let shift = 8 - u32::from(bpp) - (bit % 8) as u32;
            let value = (u16::from(byte) >> shift) & maximum;
            output.push(((value * 255) / maximum) as u8);
        }
        if !packed {
            output.resize((y + 1) * usize::from(width), *output.last().unwrap_or(&0));
        }
    }
    Ok(output)
}

/// Rasterizes flattened outline contours with deterministic 4x4 coverage samples.
fn rasterize_path(path: &OutlinePath) -> Result<GlyphBitmap, TextError> {
    let points = path.contours.iter().flatten().copied().collect::<Vec<_>>();
    let min_x = points
        .iter()
        .map(|point| point.0)
        .fold(f32::INFINITY, f32::min);
    let max_x = points
        .iter()
        .map(|point| point.0)
        .fold(f32::NEG_INFINITY, f32::max);
    let min_y = points
        .iter()
        .map(|point| point.1)
        .fold(f32::INFINITY, f32::min);
    let max_y = points
        .iter()
        .map(|point| point.1)
        .fold(f32::NEG_INFINITY, f32::max);
    let left = min_x.floor();
    let top = max_y.ceil();
    let width = (max_x.ceil() - left).max(1.0) as u16;
    let height = (top - min_y.floor()).max(1.0) as u16;
    if width > 2048 || height > 2048 {
        return Err(TextError::InvalidRasterRequest);
    }
    let mut coverage = Vec::with_capacity(usize::from(width) * usize::from(height));
    for row in 0..height {
        for column in 0..width {
            let mut hits = 0u16;
            for sy in 0..4 {
                for sx in 0..4 {
                    let x = left + f32::from(column) + (sx as f32 + 0.5) * 0.25;
                    let y = top - f32::from(row) - (sy as f32 + 0.5) * 0.25;
                    if inside_nonzero(path, x, y) {
                        hits += 1;
                    }
                }
            }
            coverage.push(((hits * 255) / 16) as u8);
        }
    }
    let bearing_x = left.clamp(f32::from(i16::MIN), f32::from(i16::MAX)) as i16;
    let bearing_y = top.clamp(f32::from(i16::MIN), f32::from(i16::MAX)) as i16;
    GlyphBitmap::new(width, height, bearing_x, bearing_y, coverage)
}

/// Applies a synthetic italic shear to all flattened outline points.
fn shear_path(path: &mut OutlinePath, factor: f32) {
    for contour in &mut path.contours {
        for point in contour {
            point.0 += point.1 * factor;
        }
    }
}

/// Returns true when the nonzero winding number encloses the sample point.
fn inside_nonzero(path: &OutlinePath, x: f32, y: f32) -> bool {
    let mut winding = 0i32;
    for contour in &path.contours {
        for edge in contour.windows(2) {
            let (x0, y0) = edge[0];
            let (x1, y1) = edge[1];
            if y0 <= y && y1 > y && (x1 - x0) * (y - y0) - (x - x0) * (y1 - y0) > 0.0 {
                winding += 1;
            }
            if y0 > y && y1 <= y && (x1 - x0) * (y - y0) - (x - x0) * (y1 - y0) < 0.0 {
                winding -= 1;
            }
        }
    }
    winding != 0
}

/// Builds a high-contrast tofu outline when no subset face contains the requested scalar.
fn fallback_box(size: f32, italic: bool) -> Result<GlyphBitmap, TextError> {
    let slant = if italic { (size * 0.2).ceil() } else { 0.0 };
    let width = (size * 0.62 + slant).ceil().clamp(3.0, 512.0) as u16;
    let height = size.ceil().clamp(3.0, 512.0) as u16;
    let mut coverage = vec![0u8; usize::from(width) * usize::from(height)];
    for y in 0..height {
        for x in 0..width {
            let border = x < 2 || y < 2 || x + 2 >= width || y + 2 >= height;
            let diagonal = (i32::from(x) - i32::from(y)).abs() <= 1
                || (i32::from(x) + i32::from(y) - i32::from(width)).abs() <= 1;
            if border {
                coverage[usize::from(y) * usize::from(width) + usize::from(x)] = 220;
            } else if diagonal {
                coverage[usize::from(y) * usize::from(width) + usize::from(x)] = 96;
            }
        }
    }
    GlyphBitmap::new(width, height, 0, height as i16, coverage)
}

/// Returns a valid transparent bitmap for space glyphs with no visible outline.
fn blank_bitmap() -> Result<GlyphBitmap, TextError> {
    GlyphBitmap::new(1, 1, 0, 0, vec![0])
}
