// @author kongweiguang

/// 窗口逻辑像素（受 DPI 缩放前的布局坐标）。
#[repr(transparent)]
#[derive(Clone, Copy, Debug, Default, PartialEq, PartialOrd)]
pub struct Px(pub f32);

/// 屏幕或帧缓冲整物理设备像素（用于脏矩形裁剪、交换链尺寸与整像素滚动拷贝）。
#[repr(transparent)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct DevicePx(pub i32);

/// 百万行虚拟文档累积坐标（双精度 `f64`）。
/// 设计约束：`f32` 在超过 16,777,216 px 后精度劣于 1px，长文档滚动偏移必须全程用 `DocPx` 并在进入视口前减去原点转为 `Px`。
#[repr(transparent)]
#[derive(Clone, Copy, Debug, Default, PartialEq, PartialOrd)]
pub struct DocPx(pub f64);

impl DocPx {
    /// 将长文档绝对坐标安全投射为视口局部 `f32` 逻辑像素，消除高偏移下的浮点抖动。
    #[inline]
    #[must_use]
    pub fn to_viewport_local(self, viewport_origin: Self) -> Px {
        Px((self.0 - viewport_origin.0) as f32)
    }
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Point<T = Px> {
    pub x: T,
    pub y: T,
}

impl<T> Point<T> {
    #[inline]
    pub const fn new(x: T, y: T) -> Self {
        Self { x, y }
    }
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Size<T = Px> {
    pub width: T,
    pub height: T,
}

impl<T> Size<T> {
    #[inline]
    pub const fn new(width: T, height: T) -> Self {
        Self { width, height }
    }
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Rect<T = Px> {
    pub origin: Point<T>,
    pub size: Size<T>,
}

impl Rect<Px> {
    #[inline]
    pub const fn from_xywh(x: f32, y: f32, w: f32, h: f32) -> Self {
        Self {
            origin: Point::new(Px(x), Px(y)),
            size: Size::new(Px(w), Px(h)),
        }
    }

    #[inline]
    pub fn max_x(self) -> f32 {
        self.origin.x.0 + self.size.width.0
    }

    #[inline]
    pub fn max_y(self) -> f32 {
        self.origin.y.0 + self.size.height.0
    }

    /// 检查矩形几何值是否全部有限且非负（用于 `KUI002` 非法几何静态诊断）。
    #[inline]
    pub fn is_valid_finite(self) -> bool {
        self.origin.x.0.is_finite()
            && self.origin.y.0.is_finite()
            && self.size.width.0.is_finite()
            && self.size.height.0.is_finite()
            && self.size.width.0 >= 0.0
            && self.size.height.0 >= 0.0
    }

    /// 求与裁剪框的有效交集，用于判断可点击控件是否被祖先完全裁没（`KUI005`）。
    #[inline]
    pub fn intersect(self, other: Self) -> Self {
        let x0 = self.origin.x.0.max(other.origin.x.0);
        let y0 = self.origin.y.0.max(other.origin.y.0);
        let x1 = self.max_x().min(other.max_x());
        let y1 = self.max_y().min(other.max_y());
        Self::from_xywh(x0, y0, (x1 - x0).max(0.0), (y1 - y0).max(0.0))
    }
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Edges<T = Px> {
    pub top: T,
    pub right: T,
    pub bottom: T,
    pub left: T,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn doc_px_preserves_subpixel_precision_at_30_million_pixels() {
        let origin = DocPx(30_000_000.0);
        let row_y = DocPx(30_000_028.25);
        let local = row_y.to_viewport_local(origin);
        assert!((local.0 - 28.25).abs() < 1e-5);
    }
}
