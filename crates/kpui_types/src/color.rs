// @author kongweiguang

/// 紧凑预乘 RGBA8 色彩（4 Bytes，低位到高位依次编码 R, G, B, A）。
/// 设计约束：统一在入库阶段完成 Alpha 预乘，使 GPU 着色器与 CPU SIMD 瓦片混合共用单条无分支混合公式。
#[repr(transparent)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct Color(pub u32);

impl Color {
    pub const TRANSPARENT: Self = Self(0);
    pub const BLACK: Self = Self::from_rgba8_unpremultiplied(0, 0, 0, 255);
    pub const WHITE: Self = Self::from_rgba8_unpremultiplied(255, 255, 255, 255);

    /// 从直通（非预乘）RGBA8 构造预乘色彩，使用整数舍入消除浮点开销。
    #[inline]
    pub const fn from_rgba8_unpremultiplied(r: u8, g: u8, b: u8, a: u8) -> Self {
        let a16 = a as u16;
        let pr = ((r as u16 * a16 + 127) / 255) as u32;
        let pg = ((g as u16 * a16 + 127) / 255) as u32;
        let pb = ((b as u16 * a16 + 127) / 255) as u32;
        Self(pr | (pg << 8) | (pb << 16) | ((a as u32) << 24))
    }

    #[inline]
    pub const fn is_opaque(self) -> bool {
        (self.0 >> 24) == 255
    }
}
