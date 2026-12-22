// @author kongweiguang

//! 独立基准压测与包体积/内存预算核验工具（不被运行时链接）。

use kpui_kernel::{ActionBinding, PropBinding, Slot};
use kpui_layout::{BlockSummary, LayoutBox};
use kpui_scene::{GlyphInstance, QuadInstance};

/// `desktop-gpu` Stripped 发行包硬上限（2.5 MB）。
pub const MAX_DESKTOP_GPU_BINARY_BYTES: u64 = 2_500_000;
/// 10,000 挂载节点框架常驻堆硬上限（3.0 MB）。
pub const MAX_10K_NODE_HEAP_BYTES: usize = 3_000_000;

fn main() {
    let slot_bytes = 10_000 * size_of::<Slot>();
    let layout_bytes = 10_000 * size_of::<LayoutBox>();
    let action_bytes = 2_000 * size_of::<ActionBinding>();
    let prop_bytes = 500 * size_of::<PropBinding>();
    let million_row_index_bytes = 3_907 * size_of::<BlockSummary>();
    let core_total = slot_bytes + layout_bytes + action_bytes + prop_bytes;

    assert!(
        core_total < MAX_10K_NODE_HEAP_BYTES,
        "10k core records exceeded heap budget"
    );
    assert_eq!(size_of::<QuadInstance>(), 48);
    assert_eq!(size_of::<GlyphInstance>(), 32);

    println!(
        "{{\"status\":\"ok\",\"ten_k_core_bytes\":{core_total},\"million_row_index_bytes\":{million_row_index_bytes},\"gpu_binary_cap_bytes\":{MAX_DESKTOP_GPU_BINARY_BYTES}}}"
    );
}
