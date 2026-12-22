// @author kongweiguang

//! Owned diagnostics, caller-attributed constructors, and growable report aggregation.

use kpui_types::{NodeId, Revision, ScopeId, SourceSite};

use crate::{CausalChain, DiagCode, DiagnosticCause, DiagnosticFact, ReplayBookmark, Severity};

/// Runtime phase attached to a diagnostic report entry.
#[non_exhaustive]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Phase {
    /// No phase was supplied.
    #[default]
    Unknown,
    /// Input dispatch.
    Dispatch,
    /// State reduction.
    Reduce,
    /// State commit.
    Commit,
    /// Declarative emission.
    Emit,
    /// Geometry layout.
    Layout,
    /// Paint and semantic tree production.
    PaintAndSemantics,
    /// Effects and external work.
    Effects,
}

impl Phase {
    /// Returns the stable JSON phase name.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Unknown => "unknown",
            Self::Dispatch => "dispatch",
            Self::Reduce => "reduce",
            Self::Commit => "commit",
            Self::Emit => "emit",
            Self::Layout => "layout",
            Self::PaintAndSemantics => "paint_and_semantics",
            Self::Effects => "effects",
        }
    }
}

/// Owned diagnostic with a bounded causal chain and deterministic replay metadata.
#[derive(Clone, Debug, PartialEq)]
pub struct Diagnostic {
    code: DiagCode,
    severity: Severity,
    frame: u64,
    revision: Revision,
    phase: Phase,
    scope: ScopeId,
    node: NodeId,
    node_path: String,
    site: SourceSite,
    message: String,
    fact: Option<DiagnosticFact>,
    causes: CausalChain,
    replay: Option<ReplayBookmark>,
    sensitive: bool,
}

impl Diagnostic {
    /// Constructs an owned diagnostic at a caller-provided source location.
    #[must_use]
    pub fn new(
        code: DiagCode,
        node_path: impl Into<String>,
        site: SourceSite,
        message: impl Into<String>,
    ) -> Self {
        Self {
            code,
            severity: code.severity(),
            frame: 0,
            revision: Revision::INITIAL,
            phase: Phase::Unknown,
            scope: ScopeId::INVALID,
            node: NodeId::INVALID,
            node_path: node_path.into(),
            site,
            message: message.into(),
            fact: None,
            causes: CausalChain::new(),
            replay: None,
            sensitive: false,
        }
    }

    /// Captures the external caller location through any `#[track_caller]` wrappers.
    #[track_caller]
    #[must_use]
    pub fn capture(
        code: DiagCode,
        node_path: impl Into<String>,
        message: impl Into<String>,
    ) -> Self {
        Self::new(code, node_path, SourceSite::capture(), message)
    }

    /// Builds an owned diagnostic around a copy-only fact.
    #[track_caller]
    #[must_use]
    pub fn from_fact(
        fact: DiagnosticFact,
        node_path: impl Into<String>,
        message: impl Into<String>,
    ) -> Self {
        let mut diagnostic = Self::new(fact.code, node_path, fact.site, message);
        diagnostic.frame = fact.frame;
        diagnostic.revision = fact.revision;
        diagnostic.scope = fact.scope;
        diagnostic.node = fact.node;
        diagnostic.fact = Some(fact);
        diagnostic
    }

    /// Overrides the default severity.
    #[must_use]
    pub const fn with_severity(mut self, severity: Severity) -> Self {
        self.severity = severity;
        self
    }

    /// Records the frame that produced this diagnostic.
    #[must_use]
    pub const fn with_frame(mut self, frame: u64) -> Self {
        self.frame = frame;
        self
    }

    /// Records the committed state revision.
    #[must_use]
    pub const fn with_revision(mut self, revision: Revision) -> Self {
        self.revision = revision;
        self
    }

    /// Records the runtime phase.
    #[must_use]
    pub const fn with_phase(mut self, phase: Phase) -> Self {
        self.phase = phase;
        self
    }

    /// Attaches persistent scope and node identities.
    #[must_use]
    pub const fn with_identity(mut self, scope: ScopeId, node: NodeId) -> Self {
        self.scope = scope;
        self.node = node;
        self
    }

    /// Appends a cause until the fixed eight-entry chain is full.
    #[must_use]
    pub fn with_cause(mut self, cause: DiagnosticCause) -> Self {
        self.causes.push(cause);
        if self.sensitive {
            self.causes.redact_sensitive_text();
        }
        self
    }

    /// Adds deterministic replay coordinates.
    #[must_use]
    pub const fn with_replay(mut self, replay: ReplayBookmark) -> Self {
        self.replay = Some(replay);
        self
    }

    /// Attaches a copy-only fact while synchronizing its core identity fields.
    #[must_use]
    pub const fn with_fact(mut self, fact: DiagnosticFact) -> Self {
        self.code = fact.code;
        self.frame = fact.frame;
        self.revision = fact.revision;
        self.scope = fact.scope;
        self.node = fact.node;
        self.site = fact.site;
        self.fact = Some(fact);
        self
    }

    /// Marks all user-derived text as sensitive so serializers redact it.
    #[must_use]
    pub fn with_sensitive(mut self, sensitive: bool) -> Self {
        self.sensitive = sensitive;
        if sensitive {
            self.node_path = "[REDACTED]".to_owned();
            self.message = "[REDACTED]".to_owned();
            self.causes.redact_sensitive_text();
        }
        self
    }

    /// Returns the diagnostic code.
    #[must_use]
    pub const fn code(&self) -> DiagCode {
        self.code
    }

    /// Returns the severity.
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

    /// Returns the runtime phase.
    #[must_use]
    pub const fn phase(&self) -> Phase {
        self.phase
    }

    /// Returns the owning scope.
    #[must_use]
    pub const fn scope(&self) -> ScopeId {
        self.scope
    }

    /// Returns the affected node.
    #[must_use]
    pub const fn node(&self) -> NodeId {
        self.node
    }

    /// Returns the semantic path of the affected node.
    #[must_use]
    pub fn node_path(&self) -> &str {
        &self.node_path
    }

    /// Returns the source declaration location.
    #[must_use]
    pub const fn site(&self) -> SourceSite {
        self.site
    }

    /// Returns the human-readable diagnostic summary.
    #[must_use]
    pub fn message(&self) -> &str {
        &self.message
    }

    /// Returns the optional copy-only fact.
    #[must_use]
    pub const fn fact(&self) -> Option<DiagnosticFact> {
        self.fact
    }

    /// Returns the retained causal records.
    #[must_use]
    pub fn causes(&self) -> &[DiagnosticCause] {
        self.causes.as_slice()
    }

    /// Returns whether the causal chain exceeded its fixed capacity.
    #[must_use]
    pub const fn causes_truncated(&self) -> bool {
        self.causes.is_truncated()
    }

    /// Returns the optional deterministic replay bookmark.
    #[must_use]
    pub const fn replay(&self) -> Option<ReplayBookmark> {
        self.replay
    }

    /// Returns whether serialized text must be redacted.
    #[must_use]
    pub const fn is_sensitive(&self) -> bool {
        self.sensitive
    }

    /// Marks the last overlap record as capped after the report reached its bound.
    #[cfg(feature = "full-linter")]
    pub(crate) fn mark_overlap_capped(&mut self) {
        if let Some(mut fact) = self.fact
            && let crate::FactDetail::Overlap {
                other, area_px2, ..
            } = fact.detail
        {
            fact.detail = crate::FactDetail::Overlap {
                other,
                area_px2,
                capped: true,
            };
            self.fact = Some(fact);
        }
    }
}

/// Collection of owned diagnostics produced by one lint pass or subsystem operation.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct DiagnosticReport {
    diagnostics: Vec<Diagnostic>,
}

impl DiagnosticReport {
    /// Creates an empty report.
    #[must_use]
    pub const fn new() -> Self {
        Self {
            diagnostics: Vec::new(),
        }
    }

    /// Captures a diagnostic at the external caller and appends it to the report.
    #[track_caller]
    pub fn capture(
        &mut self,
        code: DiagCode,
        node_path: impl Into<String>,
        message: impl Into<String>,
    ) {
        self.push(Diagnostic::capture(code, node_path, message));
    }

    /// Converts a zero-allocation fact into an owned report entry.
    #[track_caller]
    pub fn push_fact(
        &mut self,
        fact: DiagnosticFact,
        node_path: impl Into<String>,
        message: impl Into<String>,
    ) {
        self.push(Diagnostic::from_fact(fact, node_path, message));
    }

    /// Appends an already constructed diagnostic.
    pub fn push(&mut self, diagnostic: Diagnostic) {
        self.diagnostics.push(diagnostic);
    }

    /// Returns report entries in emission order.
    #[must_use]
    pub fn diagnostics(&self) -> &[Diagnostic] {
        &self.diagnostics
    }

    /// Returns whether the report is empty.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.diagnostics.is_empty()
    }

    /// Returns the number of report entries.
    #[must_use]
    pub fn len(&self) -> usize {
        self.diagnostics.len()
    }

    /// Returns a mutable entry for a bounded in-place metadata update.
    #[cfg(feature = "full-linter")]
    pub(crate) fn last_mut(&mut self) -> Option<&mut Diagnostic> {
        self.diagnostics.last_mut()
    }
}

#[cfg(test)]
mod tests;
