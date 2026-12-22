// @author kongweiguang

/// 七阶段单向防重入执行相位。
/// 设计约束：状态写操作仅在 `Reduce` 合法，槽发射仅在 `Emit` 合法，外部 I/O 与系统调用仅在 `Effects` 合法；
/// Win32 模态循环或原生子控件触发的同步重入回调在受保护相位一律入延迟队列，彻底消灭 `RefCell` 双借用崩溃。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Phase {
    Idle,
    Dispatch,
    Reduce,
    Commit,
    Emit,
    Layout,
    PaintAndSemantics,
    Effects,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PhaseError {
    pub current: Phase,
    pub required: Phase,
}

/// 运行时相位锁状态机。
#[derive(Debug)]
pub struct PhaseGuard {
    current: Phase,
}

impl Default for PhaseGuard {
    fn default() -> Self {
        Self::new()
    }
}

impl PhaseGuard {
    #[inline]
    pub const fn new() -> Self {
        Self {
            current: Phase::Idle,
        }
    }

    #[inline]
    pub const fn current(&self) -> Phase {
        self.current
    }

    /// 判断当前是否处于受保护的只读渲染或状态提交窗口；若是，平台同步回调必须推迟排空。
    #[inline]
    pub const fn must_defer_platform_callback(&self) -> bool {
        !matches!(self.current, Phase::Idle | Phase::Effects)
    }

    /// 校验当前相位是否允许执行目标操作，拒绝非法跨相位状态篡改。
    #[inline]
    pub const fn require(&self, expected: Phase) -> Result<(), PhaseError> {
        if self.current as u8 == expected as u8 {
            Ok(())
        } else {
            Err(PhaseError {
                current: self.current,
                required: expected,
            })
        }
    }

    #[inline]
    pub fn transition_to(&mut self, next: Phase) {
        self.current = next;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn phase_guard_blocks_state_mutation_during_emit_and_defers_reentrancy() {
        let mut guard = PhaseGuard::new();
        assert!(!guard.must_defer_platform_callback());

        guard.transition_to(Phase::Emit);
        assert!(guard.must_defer_platform_callback());
        assert_eq!(
            guard.require(Phase::Reduce),
            Err(PhaseError {
                current: Phase::Emit,
                required: Phase::Reduce,
            })
        );
        assert!(guard.require(Phase::Emit).is_ok());
    }
}
