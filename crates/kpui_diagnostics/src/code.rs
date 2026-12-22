// @author kongweiguang

//! Stable diagnostic codes, compatibility aliases, and authoritative severity mapping.

/// Stable diagnostic categories emitted by KPUI runtime and lint passes.
#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum DiagCode {
    /// Duplicate local sibling identity under one parent.
    DuplicateSiblingKey,
    /// Invalid finite geometry or derived edge overflow.
    NonFiniteGeometry,
    /// Unexpected transformed content overflow.
    UnexpectedOverflow,
    /// Text advance or ink is clipped unexpectedly.
    UnintentionalTextClip,
    /// Interactive content has no effective hit area.
    EmptyInteractiveHitbox,
    /// Actionable hit areas overlap ambiguously.
    OverlappingHitboxes,
    /// Interactive hit target is below the configured minimum.
    UndersizedHitTarget,
    /// Interactive or focusable content has no accessible name.
    MissingAccessibleName,
    /// A focusable control cannot be reached by keyboard navigation.
    UnreachableFocusTarget,
    /// A stale generational handle was accessed or dispatched.
    StaleGenerationalHandle,
    /// Layout failed to converge or violated constraints.
    LayoutConvergenceFailure,
    /// An idle window keeps requesting frame wakeups.
    IdleWakeupLeak,
    /// A local change caused an excessive scope rebuild.
    ExcessiveScopeRebuild,
    /// Virtualized row probing exceeded its work budget.
    UnboundedVirtualScan,
    /// Incremental state diverged from the reference result.
    IncrementalDivergence,
    /// Emission was unbalanced or a candidate chunk was rejected.
    UnbalancedEmission,
    /// A bounded runtime resource or capacity was exhausted.
    ResourceCapacityExhausted,
    /// A phase transition or re-entrant call violated the scheduler contract.
    IllegalPhaseTransition,
    /// A dependency declaration is missing or revisions disagree.
    MissingDependencyDeclaration,
    /// A resource lease or residency reference is invalid.
    InvalidResourceResidency,
    /// Render ordering crossed a compositing barrier.
    RenderOrderingViolation,
    /// A text range or input method session is invalid.
    InvalidTextRangeOrIme,
    /// A virtual list delta is invalid or discontinuous.
    InvalidVirtualListDelta,
    /// A plugin frame or capability request was rejected.
    PluginProtocolRejection,
    /// A platform or backend capability is unavailable.
    PlatformCapabilityFailure,
}

impl DiagCode {
    /// Returns the stable machine-readable identifier.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::DuplicateSiblingKey => "KUI001",
            Self::NonFiniteGeometry => "KUI002",
            Self::UnexpectedOverflow => "KUI003",
            Self::UnintentionalTextClip => "KUI004",
            Self::EmptyInteractiveHitbox => "KUI005",
            Self::OverlappingHitboxes => "KUI006",
            Self::UndersizedHitTarget => "KUI007",
            Self::MissingAccessibleName => "KUI008",
            Self::UnreachableFocusTarget => "KUI009",
            Self::StaleGenerationalHandle => "KUI010",
            Self::LayoutConvergenceFailure => "KUI011",
            Self::IdleWakeupLeak => "KUI012",
            Self::ExcessiveScopeRebuild => "KUI013",
            Self::UnboundedVirtualScan => "KUI014",
            Self::IncrementalDivergence => "KUI015",
            Self::UnbalancedEmission => "KUI016",
            Self::ResourceCapacityExhausted => "KUI017",
            Self::IllegalPhaseTransition => "KUI018",
            Self::MissingDependencyDeclaration => "KUI019",
            Self::InvalidResourceResidency => "KUI020",
            Self::RenderOrderingViolation => "KUI021",
            Self::InvalidTextRangeOrIme => "KUI022",
            Self::InvalidVirtualListDelta => "KUI023",
            Self::PluginProtocolRejection => "KUI024",
            Self::PlatformCapabilityFailure => "KUI025",
        }
    }

    /// Returns the authoritative severity for the code.
    #[must_use]
    pub const fn severity(self) -> Severity {
        match self {
            Self::UnexpectedOverflow
            | Self::UnintentionalTextClip
            | Self::OverlappingHitboxes
            | Self::UndersizedHitTarget => Severity::Warning,
            Self::ExcessiveScopeRebuild | Self::UnboundedVirtualScan => Severity::PerfWarning,
            _ => Severity::Error,
        }
    }

    /// Compatibility alias for `severity`.
    #[inline]
    #[must_use]
    pub const fn default_severity(self) -> Severity {
        self.severity()
    }
}

/// Compatibility type alias retained for existing consumers.
pub type DiagSeverity = Severity;

/// Severity level for one diagnostic.
#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Severity {
    /// Functional, safety, or correctness contract failure.
    Error,
    /// Geometry or accessibility usability issue.
    Warning,
    /// Performance budget regression.
    PerfWarning,
}

impl Severity {
    /// Returns the stable lowercase JSON name.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Error => "error",
            Self::Warning => "warning",
            Self::PerfWarning => "perf_warning",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{DiagCode, Severity};

    /// Keeps all public code identifiers and severity assignments stable.
    #[test]
    fn all_codes_have_exact_strings_and_severities() {
        let codes = [
            DiagCode::DuplicateSiblingKey,
            DiagCode::NonFiniteGeometry,
            DiagCode::UnexpectedOverflow,
            DiagCode::UnintentionalTextClip,
            DiagCode::EmptyInteractiveHitbox,
            DiagCode::OverlappingHitboxes,
            DiagCode::UndersizedHitTarget,
            DiagCode::MissingAccessibleName,
            DiagCode::UnreachableFocusTarget,
            DiagCode::StaleGenerationalHandle,
            DiagCode::LayoutConvergenceFailure,
            DiagCode::IdleWakeupLeak,
            DiagCode::ExcessiveScopeRebuild,
            DiagCode::UnboundedVirtualScan,
            DiagCode::IncrementalDivergence,
            DiagCode::UnbalancedEmission,
            DiagCode::ResourceCapacityExhausted,
            DiagCode::IllegalPhaseTransition,
            DiagCode::MissingDependencyDeclaration,
            DiagCode::InvalidResourceResidency,
            DiagCode::RenderOrderingViolation,
            DiagCode::InvalidTextRangeOrIme,
            DiagCode::InvalidVirtualListDelta,
            DiagCode::PluginProtocolRejection,
            DiagCode::PlatformCapabilityFailure,
        ];
        for (index, code) in codes.into_iter().enumerate() {
            assert_eq!(code.as_str(), format!("KUI{:03}", index + 1));
            assert_eq!(code.default_severity(), code.severity());
            let expected = match index + 1 {
                3 | 4 | 6 | 7 => Severity::Warning,
                13 | 14 => Severity::PerfWarning,
                _ => Severity::Error,
            };
            assert_eq!(code.severity(), expected, "{}", code.as_str());
        }
    }
}
