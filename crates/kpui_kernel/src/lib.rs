// @author kongweiguang

//! KPUI 单态化驻留槽表内核与防重入相位状态机。
//!
//! 详细架构规格见 `docs/01-KERNEL-AND-STATE.md`。

pub mod phase;
pub mod slot;

pub use phase::{Phase, PhaseError, PhaseGuard};
pub use slot::{ActionBinding, ChunkHandle, PropBinding, Slot, SlotKind};
