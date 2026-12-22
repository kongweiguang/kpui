// @author kongweiguang

//! 可彻底剥离 GPU 独立编译的 `64×64` L1-Tile SIMD 纯软件光栅后端。

/// 瓦片边长（64 物理像素）：`64 × 64 × 4B = 16 KiB` 恰好常驻现代 CPU 32KB/48KB L1 数据缓存，
/// 使多层半透明圆角与字形在写回系统内存前于 L1 缓存内一次性完成合成。
pub const L1_TILE_DIM: usize = 64;
pub const L1_TILE_BYTES: usize = L1_TILE_DIM * L1_TILE_DIM * 4;

const _: () = assert!(L1_TILE_BYTES == 16 * 1024);
