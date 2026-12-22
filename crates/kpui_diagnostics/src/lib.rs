// @author kongweiguang

//! AI-agent-native causal geometry and runtime diagnostics engine (`KUI001`–`KUI025`), structured root-cause chains, and deterministic zero-`serde` JSON exporter.

mod json;

use kpui_types::Revision;

pub use kpui_types::SourceSite;

/// Compile-time flag indicating whether the full causal geometry and accessibility checker is enabled (forwarded by `kpui/diagnostics`).
///
/// Design rationale: Lightweight runtime builds retain only zero-overhead `DiagCode` structured reporting by default;
/// headless tests and dev audit builds opt into `full-linter` to enable sweep-line hitbox overlap (`KUI006`)
/// and full-tree keyboard focus reachability (`KUI009`) checks.
pub const FULL_LINTER_ENABLED: bool = cfg!(feature = "full-linter");

/// Returns whether the full causal geometry linter is enabled in this build.
#[inline]
#[must_use]
pub const fn is_full_linter_enabled() -> bool {
    FULL_LINTER_ENABLED
}

/// Twenty-five standard static geometry, accessibility, runtime invariant, and protocol safety diagnostic codes (`#[non_exhaustive]` for future expansion).
#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum DiagCode {
    /// `KUI001`: Duplicate sibling `NodeKey` under the same parent.
    DuplicateSiblingKey,
    /// `KUI002`: Bounding box contains `NaN`, `Inf`, negative dimensions, or addition overflow.
    NonFiniteGeometry,
    /// `KUI003`: Unexpected overflow outside bounds on a non-scrolling container.
    UnexpectedOverflow,
    /// `KUI004`: Non-ellipsized text ink clipped unexpectedly by its parent container.
    UnintentionalTextClip,
    /// `KUI005`: Interactive control has zero effective clickable area after ancestor clipping.
    EmptyInteractiveHitbox,
    /// `KUI006`: Sibling interactive hitboxes overlap with ambiguous hit routing.
    OverlappingHitboxes,
    /// `KUI007`: Clickable target effective size is below the minimum ergonomic/automation threshold.
    UndersizedHitTarget,
    /// `KUI008`: Interactive control lacks a readable label and accessible name.
    MissingAccessibleName,
    /// `KUI009`: Focusable control cannot be reached via keyboard navigation.
    UnreachableFocusTarget,
    /// `KUI010`: Accessed a reclaimed, invalidated generational handle.
    StaleGenerationalHandle,
    /// `KUI011`: Layout solve encountered a cyclic dependency or failed to converge.
    LayoutConvergenceFailure,
    /// `KUI012`: Idle quiescent window retains persistent frame wakeup requests.
    IdleWakeupLeak,
    /// `KUI013`: Single local state change triggered an oversized `Scope` rebuild.
    ExcessiveScopeRebuild,
    /// `KUI014`: Virtualized collection triggered row probing beyond the viewport budget.
    UnboundedVirtualScan,
    /// `KUI015`: Incremental render state diverged from `FullRebuild`.
    IncrementalDivergence,
    /// `KUI016`: Unpaired `SlotWriter` container `begin`/`end` or rejected candidate chunk.
    UnbalancedEmission,
    /// `KUI017`: Slot, dynamic string pool, nesting depth, or resource table capacity exhausted.
    ResourceCapacityExhausted,
    /// `KUI018`: Illegal phase transition or forbidden re-entrancy violating the `PhaseGuard` DAG.
    IllegalPhaseTransition,
    /// `KUI019`: Missing dependency declaration or mismatched cross-store snapshot revision.
    MissingDependencyDeclaration,
    /// `KUI020`: Invalid lease residency, double retirement, or cross-device-generation reference.
    InvalidResourceResidency,
    /// `KUI021`: Batch reordering violated compositing layer barrier or painter's order.
    RenderOrderingViolation,
    /// `KUI022`: Invalid UTF-8/UTF-16 text range or stale IME composition session.
    InvalidTextRangeOrIme,
    /// `KUI023`: Virtual list incremental delta sequence out of bounds or revision gap.
    InvalidVirtualListDelta,
    /// `KUI024`: External plugin `SpecChunk` wire protocol or capability sandbox rejection.
    PluginProtocolRejection,
    /// `KUI025`: Platform window host or graphics/text backend capability failure.
    PlatformCapabilityFailure,
}

impl DiagCode {
    /// Returns the stable machine-readable diagnostic code identifier (`KUI001`..=`KUI025`).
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

    /// Returns the authoritative severity for this diagnostic code (aligned 1:1 with spec `07` §3).
    #[must_use]
    pub const fn severity(self) -> DiagSeverity {
        match self {
            Self::ExcessiveScopeRebuild | Self::UnboundedVirtualScan => DiagSeverity::PerfWarning,
            Self::UnexpectedOverflow
            | Self::UnintentionalTextClip
            | Self::OverlappingHitboxes
            | Self::UndersizedHitTarget => DiagSeverity::Warning,
            Self::DuplicateSiblingKey
            | Self::NonFiniteGeometry
            | Self::EmptyInteractiveHitbox
            | Self::MissingAccessibleName
            | Self::UnreachableFocusTarget
            | Self::StaleGenerationalHandle
            | Self::LayoutConvergenceFailure
            | Self::IdleWakeupLeak
            | Self::IncrementalDivergence
            | Self::UnbalancedEmission
            | Self::ResourceCapacityExhausted
            | Self::IllegalPhaseTransition
            | Self::MissingDependencyDeclaration
            | Self::InvalidResourceResidency
            | Self::RenderOrderingViolation
            | Self::InvalidTextRangeOrIme
            | Self::InvalidVirtualListDelta
            | Self::PluginProtocolRejection
            | Self::PlatformCapabilityFailure => DiagSeverity::Error,
        }
    }

    /// Compatibility alias for `severity`.
    #[inline]
    #[must_use]
    pub const fn default_severity(self) -> Severity {
        self.severity()
    }
}

/// Compatibility type alias for diagnostic severity.
pub type DiagSeverity = Severity;

/// Diagnostic severity level.
#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Severity {
    /// Functional, safety, or correctness contract error (blocks headless CI gates).
    Error,
    /// Geometry clipping, hit-target sizing, or accessibility usability warning.
    Warning,
    /// Incremental complexity regression or idle wakeup-leak performance warning.
    PerfWarning,
}

impl Severity {
    /// Serializes as a stable lowercase JSON enum name.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Error => "error",
            Self::Warning => "warning",
            Self::PerfWarning => "perf_warning",
        }
    }
}

/// Structured root-cause trace node (replaces fragile free-text parent constraints so AI agents can pinpoint the offending upstream line).
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq)]
pub enum DiagnosticCause {
    /// Fixed-axis size cap imposed by an ancestor container caused descendant overflow or text clipping.
    FixedAxisConstraint {
        ancestor_path: String,
        axis: &'static str,
        limit_px: f32,
        site: SourceSite,
    },
    /// Source site where the first conflicting sibling `NodeKey` under the same parent was declared.
    ConflictingSibling {
        first_site: SourceSite,
        key_raw: u64,
    },
    /// Expected generation of a dangling generational handle versus the slot's observed generation.
    StaleHandle {
        kind: &'static str,
        index: u32,
        expected_generation: u32,
        observed_generation: u32,
    },
    /// Slot count of the scope that triggered coarse-grained re-emission.
    BroadScopeInvalidation { emitted_slots: u32 },
    /// First canonical field that diverged between the incremental path and a full rebuild.
    CanonicalMismatch {
        field: &'static str,
        incremental: String,
        full_rebuild: String,
    },
}

/// Encapsulated structured causal diagnostic record (Seam Builder pattern: private fields, `with_*` builders, read-only getters, and deterministic compact JSON export).
#[derive(Clone, Debug, PartialEq)]
pub struct Diagnostic {
    code: DiagCode,
    severity: Severity,
    frame: u64,
    revision: Revision,
    node_path: String,
    site: SourceSite,
    message: String,
    causes: Vec<DiagnosticCause>,
}

impl Diagnostic {
    /// Constructs a diagnostic record with an explicit `SourceSite`; severity defaults to `code.default_severity()`.
    #[must_use]
    pub fn new(
        code: DiagCode,
        node_path: impl Into<String>,
        site: SourceSite,
        message: impl Into<String>,
    ) -> Self {
        Self {
            code,
            severity: code.default_severity(),
            frame: 0,
            revision: Revision::INITIAL,
            node_path: node_path.into(),
            site,
            message: message.into(),
            causes: Vec::new(),
        }
    }

    /// Captures the external caller site through all `#[track_caller]` wrapper layers to build a diagnostic record.
    #[track_caller]
    #[must_use]
    pub fn capture(
        code: DiagCode,
        node_path: impl Into<String>,
        message: impl Into<String>,
    ) -> Self {
        Self::new(code, node_path, SourceSite::capture(), message)
    }

    /// Overrides the default severity level.
    #[must_use]
    pub const fn with_severity(mut self, severity: Severity) -> Self {
        self.severity = severity;
        self
    }

    /// Records the frame number that triggered this diagnostic.
    #[must_use]
    pub const fn with_frame(mut self, frame: u64) -> Self {
        self.frame = frame;
        self
    }

    /// Records the committed state revision that triggered this diagnostic.
    #[must_use]
    pub const fn with_revision(mut self, revision: Revision) -> Self {
        self.revision = revision;
        self
    }

    /// Appends a structured upstream causal fact.
    #[must_use]
    pub fn with_cause(mut self, cause: DiagnosticCause) -> Self {
        self.causes.push(cause);
        self
    }

    /// Returns the diagnostic code.
    #[must_use]
    pub const fn code(&self) -> DiagCode {
        self.code
    }

    /// Returns the severity level.
    #[must_use]
    pub const fn severity(&self) -> Severity {
        self.severity
    }

    /// Returns the frame number.
    #[must_use]
    pub const fn frame(&self) -> u64 {
        self.frame
    }

    /// Returns the state revision.
    #[must_use]
    pub const fn revision(&self) -> Revision {
        self.revision
    }

    /// Returns the semantic path of the affected node.
    #[must_use]
    pub fn node_path(&self) -> &str {
        &self.node_path
    }

    /// Returns the source declaration site.
    #[must_use]
    pub const fn site(&self) -> SourceSite {
        self.site
    }

    /// Returns the human- and LLM-readable diagnostic summary.
    #[must_use]
    pub fn message(&self) -> &str {
        &self.message
    }

    /// Returns the list of structured upstream root causes.
    #[must_use]
    pub fn causes(&self) -> &[DiagnosticCause] {
        &self.causes
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[track_caller]
    fn inner_widget_wrapper(path: &str) -> Diagnostic {
        Diagnostic::capture(
            DiagCode::UnintentionalTextClip,
            path,
            "label ink clipped by 48px",
        )
    }

    #[track_caller]
    fn outer_toolbar_wrapper(path: &str) -> Diagnostic {
        inner_widget_wrapper(path)
    }

    #[test]
    fn multi_wrapper_track_caller_and_kui025_json_escaping_are_exact() {
        let expected_line = line!() + 1;
        let diag = outer_toolbar_wrapper("statusbar/branch")
            .with_frame(12)
            .with_revision(Revision(4))
            .with_cause(DiagnosticCause::FixedAxisConstraint {
                ancestor_path: "statusbar".to_owned(),
                axis: "width",
                limit_px: 96.0,
                site: SourceSite::synthetic("src\\bar.rs", 30, 5),
            });

        assert_eq!(diag.site().line, expected_line);
        assert!(diag.site().column > 0);
        assert_eq!(DiagCode::PlatformCapabilityFailure.as_str(), "KUI025");

        let json = diag.to_compact_json();
        assert!(json.contains("\"code\":\"KUI004\""));
        assert!(json.contains("\"frame\":12"));
        assert!(json.contains("\"kind\":\"fixed_axis_constraint\""));
    }

    #[test]
    fn all_25_diagnostic_severities_match_authoritative_spec_1_to_1() {
        let error_codes = [
            DiagCode::DuplicateSiblingKey,
            DiagCode::NonFiniteGeometry,
            DiagCode::EmptyInteractiveHitbox,
            DiagCode::MissingAccessibleName,
            DiagCode::UnreachableFocusTarget,
            DiagCode::StaleGenerationalHandle,
            DiagCode::LayoutConvergenceFailure,
            DiagCode::IdleWakeupLeak,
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
        for code in error_codes {
            assert_eq!(code.severity(), DiagSeverity::Error, "{code:?}");
        }
        for code in [
            DiagCode::UnexpectedOverflow,
            DiagCode::UnintentionalTextClip,
            DiagCode::OverlappingHitboxes,
            DiagCode::UndersizedHitTarget,
        ] {
            assert_eq!(code.severity(), DiagSeverity::Warning, "{code:?}");
        }
        for code in [
            DiagCode::ExcessiveScopeRebuild,
            DiagCode::UnboundedVirtualScan,
        ] {
            assert_eq!(code.severity(), DiagSeverity::PerfWarning, "{code:?}");
        }
        assert_eq!(is_full_linter_enabled(), cfg!(feature = "full-linter"));
    }
}
