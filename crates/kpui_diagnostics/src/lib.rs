// @author kongweiguang

//! Lightweight diagnostics surface with optional full geometry and semantic analysis.

#![deny(unsafe_code)]

mod cause;
mod code;
mod fact;
mod json_writer;
mod report;
mod sink;

pub use cause::{
    CausalChain, DiagnosticCause, DuplicateSibling, MAX_CAUSES, ReplayBookmark, RollbackOutcome,
};
pub use code::{DiagCode, DiagSeverity, Severity};
pub use fact::{Axis, DiagnosticFact, FactDetail, GeometryIssue, TextClipKind};
pub use kpui_types::SourceSite;
pub use report::{Diagnostic, DiagnosticReport, Phase};
pub use sink::{DiagnosticSink, DiagnosticSinkDrain, DiagnosticSinkIter};

/// Compile-time flag indicating whether full geometry and semantic analysis is enabled.
pub const FULL_LINTER_ENABLED: bool = cfg!(feature = "full-linter");

/// Compatibility function returning whether the full linter is enabled.
#[inline]
#[must_use]
pub const fn is_full_linter_enabled() -> bool {
    FULL_LINTER_ENABLED
}

#[cfg(feature = "full-linter")]
pub mod geo_linter;

#[cfg(feature = "full-linter")]
pub mod semantic_dump;
