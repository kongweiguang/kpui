// @author kongweiguang

//! KPUI 驻留场景存储、空间乱序合批、三阶滚动策略与无重叠脏区追踪器。
//!
//! 详细架构规格见 `docs/03-SCENE-AND-RENDERING.md`。

/// 局部重绘最大保留脏矩形数。
pub const MAX_DAMAGE_RECTS: usize = 4;

/// 三阶自适应滚动策略（文本列表默认采用 `RetainedCommandReplay` 零瓦片显存重放）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ScrollStrategy {
    TransformOnly,
    RetainedCommandReplay,
    RasterTiles,
}

/// 屏幕物理像素半开区间损伤矩形 `[x0, x1) × [y0, y1)`。
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct DamageRect {
    pub x0: i32,
    pub y0: i32,
    pub x1: i32,
    pub y1: i32,
}

impl DamageRect {
    #[inline]
    pub const fn new(x0: i32, y0: i32, x1: i32, y1: i32) -> Self {
        Self { x0, y0, x1, y1 }
    }

    #[inline]
    pub const fn is_empty(&self) -> bool {
        self.x1 <= self.x0 || self.y1 <= self.y0
    }

    #[inline]
    pub const fn intersects(&self, other: &Self) -> bool {
        self.x0 < other.x1 && other.x0 < self.x1 && self.y0 < other.y1 && other.y0 < self.y1
    }

    #[inline]
    pub fn union(&self, other: &Self) -> Self {
        if self.is_empty() {
            return *other;
        }
        if other.is_empty() {
            return *self;
        }
        Self {
            x0: self.x0.min(other.x0),
            y0: self.y0.min(other.y0),
            x1: self.x1.max(other.x1),
            y1: self.y1.max(other.y1),
        }
    }

    #[inline]
    pub fn area(&self) -> i64 {
        if self.is_empty() {
            0
        } else {
            (self.x1 - self.x0) as i64 * (self.y1 - self.y0) as i64
        }
    }
}

/// 将新增脏矩形并入无重叠列表，并压制总数不超过 `MAX_DAMAGE_RECTS`。
/// 设计约束：部分重绘后端按脏矩形逐一设 Scissor 绘制，若两矩形重叠会导致交集内半透明阴影与文字边缘
/// 被重复混合两次；因此凡相交者无条件合并，超限时合并新增浪费面积最小的一对并递归消交。
pub fn add_damage_rect(rects: &mut Vec<DamageRect>, mut rect: DamageRect) {
    if rect.is_empty() {
        return;
    }
    while let Some(idx) = rects.iter().position(|r| r.intersects(&rect)) {
        rect = rect.union(&rects.swap_remove(idx));
    }
    rects.push(rect);
    if rects.len() <= MAX_DAMAGE_RECTS {
        return;
    }
    let mut best = (0usize, 1usize, i64::MAX);
    for a in 0..rects.len() {
        for b in (a + 1)..rects.len() {
            let wasted = rects[a].union(&rects[b]).area() - rects[a].area() - rects[b].area();
            if wasted < best.2 {
                best = (a, b, wasted);
            }
        }
    }
    let merged = rects[best.0].union(&rects[best.1]);
    rects.swap_remove(best.1);
    rects.swap_remove(best.0);
    add_damage_rect(rects, merged);
}

/// GPU/CPU 共享 48 字节圆角矩形/边框/渐变驻留实例。
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct QuadInstance {
    pub bounds: [f32; 4],
    pub corner_radii_q2: [u16; 4],
    pub border_widths_q2: [u16; 4],
    pub bg_color_a: u32,
    pub bg_color_b: u32,
    pub border_color: u32,
    pub xform_and_clip: u32,
}

/// GPU/CPU 共享 32 字节字形精灵驻留实例。
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct GlyphInstance {
    pub pos: [f32; 2],
    pub size: [u16; 2],
    pub atlas_uv: [u16; 2],
    pub color: u32,
    pub atlas_page_and_flags: u32,
    pub xform_and_clip: u32,
    pub reserved: u32,
}

const _: () = {
    assert!(size_of::<QuadInstance>() == 48);
    assert!(size_of::<GlyphInstance>() == 32);
};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn damage_merger_guarantees_zero_pairwise_overlap_and_bounded_count() {
        let inputs = [
            DamageRect::new(10, 10, 60, 60),
            DamageRect::new(40, 40, 90, 90),
            DamageRect::new(200, 10, 240, 50),
            DamageRect::new(400, 10, 440, 50),
            DamageRect::new(600, 10, 640, 50),
            DamageRect::new(610, 20, 660, 70),
            DamageRect::new(800, 300, 900, 400),
        ];
        let mut out = Vec::new();
        for r in inputs {
            add_damage_rect(&mut out, r);
        }
        assert!(out.len() <= MAX_DAMAGE_RECTS);
        for i in 0..out.len() {
            for j in (i + 1)..out.len() {
                assert!(
                    !out[i].intersects(&out[j]),
                    "overlap between {:?} and {:?}",
                    out[i],
                    out[j]
                );
            }
        }
    }
}
