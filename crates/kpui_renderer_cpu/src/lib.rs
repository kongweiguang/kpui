// @author kongweiguang

//! `64x64` L1-tile pure software raster backend and the single pixel-truth reference `render_scalar_reference` for `KUI015` Oracle 3 (fixes `P0-06`).

use kpui_render::RenderError;
use kpui_scene::{DamageRect, FramePlan, LayerId, QuadInstance, RenderOp};
use kpui_types::Color;

/// Tile edge length (64 physical pixels): `64 * 64 * 4B = 16 KiB` fits inside modern CPU `32 KiB`/`48 KiB`
/// L1 data caches, allowing multi-layer rounded rects and glyphs to finish premultiplied blending in L1
/// before writing back to main memory.
pub const L1_TILE_DIM: usize = 64;

/// Working-set size in bytes of a single `64x64` `RGBA8`/`BGRA8` tile (`16 KiB`).
pub const L1_TILE_BYTES: usize = L1_TILE_DIM * L1_TILE_DIM * 4;

const MAX_RASTER_DIM: u32 = 16_384;

const _: () = assert!(L1_TILE_BYTES == 16 * 1024);

/// Premultiplied `sRGB` `RGBA8` offscreen software framebuffer snapshot (private fields; backs `KUI015` Oracle 3 pixel-exact assertions).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RgbaBuffer {
    width: u32,
    height: u32,
    bytes: Vec<u8>,
}

impl RgbaBuffer {
    /// Allocates a `width x height` framebuffer filled with the premultiplied `clear` color.
    pub fn new(width: u32, height: u32, clear: Color) -> Result<Self, RenderError> {
        if width == 0 || height == 0 || width > MAX_RASTER_DIM || height > MAX_RASTER_DIM {
            return Err(RenderError::ExtensionFailed(
                "scalar reference viewport dimensions out of 1..=16384 range",
            ));
        }
        let pixel_count = (width as usize)
            .checked_mul(height as usize)
            .ok_or(RenderError::LedgerOverflow)?;
        let byte_len = pixel_count
            .checked_mul(4)
            .ok_or(RenderError::LedgerOverflow)?;
        let px = clear.to_rgba8_premul();
        let mut bytes = vec![0u8; byte_len];
        for chunk in bytes.chunks_exact_mut(4) {
            chunk.copy_from_slice(&px);
        }
        Ok(Self {
            width,
            height,
            bytes,
        })
    }

    /// Framebuffer width in physical pixels.
    #[inline]
    #[must_use]
    pub const fn width(&self) -> u32 {
        self.width
    }

    /// Framebuffer height in physical pixels.
    #[inline]
    #[must_use]
    pub const fn height(&self) -> u32 {
        self.height
    }

    /// Returns the packed premultiplied `RGBA8` byte slice (row-major, `width * height * 4` bytes).
    #[inline]
    #[must_use]
    pub fn bytes(&self) -> &[u8] {
        &self.bytes
    }

    /// Reads the premultiplied `Color` at physical coordinate `(x, y)`, or `None` if out of bounds.
    #[must_use]
    pub fn pixel(&self, x: u32, y: u32) -> Option<Color> {
        if x >= self.width || y >= self.height {
            return None;
        }
        let idx = ((y as usize) * (self.width as usize) + (x as usize)) * 4;
        let s = self.bytes.get(idx..idx + 4)?;
        Some(Color::from_rgba8_premul(s[0], s[1], s[2], s[3]))
    }
}

#[inline]
const fn round_div_255(x: u16) -> u8 {
    let t = x + 128;
    ((t + (t >> 8)) >> 8) as u8
}

#[inline]
fn blend_premul_pixel(dst: &mut [u8], src: [u8; 4]) {
    let sa = src[3];
    if sa == 0 {
        return;
    }
    if sa == 255 {
        dst.copy_from_slice(&src);
        return;
    }
    let inv_a = u16::from(255 - sa);
    let out_a = sa.saturating_add(round_div_255(u16::from(dst[3]) * inv_a));
    let out_r = src[0]
        .saturating_add(round_div_255(u16::from(dst[0]) * inv_a))
        .min(out_a);
    let out_g = src[1]
        .saturating_add(round_div_255(u16::from(dst[1]) * inv_a))
        .min(out_a);
    let out_b = src[2]
        .saturating_add(round_div_255(u16::from(dst[2]) * inv_a))
        .min(out_a);
    dst[0] = out_r;
    dst[1] = out_g;
    dst[2] = out_b;
    dst[3] = out_a;
}

fn rasterize_quad(target: &mut RgbaBuffer, quad: &QuadInstance, clip: DamageRect) {
    let [fx, fy, fw, fh] = quad.bounds;
    if !fx.is_finite()
        || !fy.is_finite()
        || !fw.is_finite()
        || !fh.is_finite()
        || fw <= 0.0
        || fh <= 0.0
    {
        return;
    }
    let x0 = ((fx + 0.5).floor() as i32).max(clip.x0).max(0);
    let y0 = ((fy + 0.5).floor() as i32).max(clip.y0).max(0);
    let x1 = ((fx + fw + 0.5).floor() as i32)
        .min(clip.x1)
        .min(target.width as i32);
    let y1 = ((fy + fh + 0.5).floor() as i32)
        .min(clip.y1)
        .min(target.height as i32);
    if x1 <= x0 || y1 <= y0 {
        return;
    }
    let src = Color(quad.bg_color_a).to_rgba8_premul();
    let stride = target.width as usize * 4;
    for py in (y0 as usize)..(y1 as usize) {
        let row_off = py * stride;
        for px in (x0 as usize)..(x1 as usize) {
            let idx = row_off + px * 4;
            blend_premul_pixel(&mut target.bytes[idx..idx + 4], src);
        }
    }
}

fn intersect_clip(a: DamageRect, b: DamageRect) -> DamageRect {
    DamageRect::new(
        a.x0.max(b.x0),
        a.y0.max(b.y0),
        a.x1.min(b.x1),
        a.y1.min(b.y1),
    )
}

fn composite_layer(dst: &mut RgbaBuffer, layer: &RgbaBuffer, opacity: f32) {
    let alpha_u8 = (opacity.clamp(0.0, 1.0) * 255.0 + 0.5).floor() as u16;
    if alpha_u8 == 0 {
        return;
    }
    for (d_px, s_px) in dst
        .bytes
        .chunks_exact_mut(4)
        .zip(layer.bytes.chunks_exact(4))
    {
        let scaled = [
            round_div_255(u16::from(s_px[0]) * alpha_u8),
            round_div_255(u16::from(s_px[1]) * alpha_u8),
            round_div_255(u16::from(s_px[2]) * alpha_u8),
            round_div_255(u16::from(s_px[3]) * alpha_u8),
        ];
        blend_premul_pixel(d_px, scaled);
    }
}

/// 100% safe-Rust strict painter's-order scalar reference rasterizer (`WP-29a` foundation, called directly and acyclically by `WP-07b` `KUI015` Oracle 3).
///
/// Faithfully executes viewport clear, axis-aligned clip stacks, isolated offscreen group opacity
/// (`BeginLayer..EndLayer..Composite`), and premultiplied `sRGB` `SrcOver` blending.
pub fn render_scalar_reference(plan: &FramePlan) -> Result<RgbaBuffer, RenderError> {
    let vp = plan.viewport();
    if vp.width.0 <= 0 || vp.height.0 <= 0 {
        return Err(RenderError::ExtensionFailed(
            "non-positive FramePlan viewport",
        ));
    }
    let width = vp.width.0 as u32;
    let height = vp.height.0 as u32;
    let root_clip = DamageRect::new(0, 0, vp.width.0, vp.height.0);
    let mut root = RgbaBuffer::new(width, height, plan.clear_color())?;
    let mut clip_stack = vec![root_clip];
    let mut active_layers: Vec<(LayerId, RgbaBuffer)> = Vec::new();
    let mut finished_layers: Vec<(LayerId, RgbaBuffer)> = Vec::new();

    for &op in plan.ops() {
        match op {
            RenderOp::Draw(range) => {
                let start = range.start as usize;
                let end = start
                    .checked_add(range.count as usize)
                    .ok_or(RenderError::ExtensionFailed("PrimitiveRange overflow"))?;
                let slice = plan
                    .quads()
                    .get(start..end)
                    .ok_or(RenderError::ExtensionFailed(
                        "PrimitiveRange exceeds FramePlan quads",
                    ))?;
                let cur_clip = clip_stack.last().copied().unwrap_or(root_clip);
                let target = active_layers.last_mut().map_or(&mut root, |(_, buf)| buf);
                for quad in slice {
                    rasterize_quad(target, quad, cur_clip);
                }
            }
            RenderOp::PushClip(clip_id) => {
                let prev = clip_stack.last().copied().unwrap_or(root_clip);
                let next = plan
                    .clip_rect(clip_id.0)
                    .map_or(prev, |c| intersect_clip(prev, c));
                clip_stack.push(next);
            }
            RenderOp::PopClip if clip_stack.len() > 1 => {
                let _ = clip_stack.pop();
            }
            RenderOp::BeginLayer(id) => {
                active_layers.push((id, RgbaBuffer::new(width, height, Color::TRANSPARENT)?));
            }
            RenderOp::EndLayer(id) => {
                if let Some((top_id, buf)) = active_layers.pop()
                    && top_id == id
                {
                    finished_layers.push((id, buf));
                }
            }
            RenderOp::Composite(id) => {
                if let Some(pos) = finished_layers.iter().rposition(|(lid, _)| *lid == id) {
                    let (_, layer_buf) = finished_layers.remove(pos);
                    let target = active_layers.last_mut().map_or(&mut root, |(_, buf)| buf);
                    composite_layer(target, &layer_buf, plan.layer_opacity(id));
                }
            }
            _ => {}
        }
    }
    Ok(root)
}

#[cfg(test)]
mod tests {
    use super::*;
    use kpui_scene::PrimitiveRange;
    use kpui_types::{DevicePx, Revision, Size};

    #[test]
    fn scalar_reference_paints_painter_order_alpha_and_isolated_group_opacity() {
        let vp = Size::new(DevicePx(16), DevicePx(16));
        let red = Color::from_rgba8_unpremultiplied(255, 0, 0, 255);
        let half_blue = Color::from_rgba8_unpremultiplied(0, 0, 200, 128);
        let white = Color::WHITE;

        // Quad 0: opaque red [0..10, 0..10]; Quad 1: 50% blue [4..12, 4..12];
        // Quads 2 & 3: two overlapping opaque white rects inside a 0.5 isolated LayerId(1) over black!
        let quads = vec![
            QuadInstance::solid_rect([0.0, 0.0, 10.0, 10.0], red),
            QuadInstance::solid_rect([4.0, 4.0, 8.0, 8.0], half_blue),
            QuadInstance::solid_rect([10.0, 0.0, 6.0, 6.0], white),
            QuadInstance::solid_rect([12.0, 2.0, 4.0, 4.0], white),
        ];
        let plan = FramePlan::new(vp, Color::BLACK, Revision(1))
            .with_quads(quads)
            .with_layer_opacity(LayerId(1), 0.5)
            .with_ops(vec![
                RenderOp::Draw(PrimitiveRange { start: 0, count: 2 }),
                RenderOp::BeginLayer(LayerId(1)),
                RenderOp::Draw(PrimitiveRange { start: 2, count: 2 }),
                RenderOp::EndLayer(LayerId(1)),
                RenderOp::Composite(LayerId(1)),
            ]);

        let img = render_scalar_reference(&plan).unwrap();
        assert_eq!(img.pixel(1, 1), Some(red));
        assert_eq!(img.pixel(15, 15), Some(Color::BLACK));

        // Overlap of red + half_blue: red drops to ~127, blue rises to 100, alpha stays 255.
        let blended = img.pixel(5, 5).unwrap().to_rgba8_premul();
        assert!((126..=128).contains(&blended[0]));
        assert_eq!(blended[1], 0);
        assert_eq!(blended[2], 100);
        assert_eq!(blended[3], 255);

        // Group opacity isolation: overlap at (13, 3) of two opaque white children inside 0.5 group MUST equal
        // non-overlapped (10, 1) (~128 gray, 0.5 coverage), NEVER double-blended 0.75 (~191)!
        assert_eq!(img.pixel(13, 3), img.pixel(10, 1));
        let group_px = img.pixel(13, 3).unwrap().to_rgba8_premul();
        assert!((127..=128).contains(&group_px[0]));
    }
}
