// @author kongweiguang

//! Caller-site attribution regression coverage for report wrappers.

use super::{Diagnostic, DiagnosticReport};
use crate::{DiagCode, DiagnosticCause};
use kpui_types::SourceSite;

#[track_caller]
fn inner(path: &str) -> Diagnostic {
    Diagnostic::capture(DiagCode::UnintentionalTextClip, path, "clipped")
}

#[track_caller]
fn outer(path: &str) -> Diagnostic {
    inner(path)
}

#[track_caller]
fn capture_report(report: &mut DiagnosticReport) {
    report.capture(DiagCode::IdleWakeupLeak, "root/window", "wake leak");
}

/// Verifies caller attribution survives multiple public and private wrappers.
#[test]
fn track_caller_crosses_multiple_wrapper_layers() {
    let expected = line!() + 1;
    let diagnostic = outer("root/label").with_cause(DiagnosticCause::FixedAxisConstraint {
        ancestor_path: "root".to_owned(),
        axis: "width",
        limit_px: 96.0,
        site: SourceSite::synthetic("app.rs", 12, 3),
    });
    assert_eq!(diagnostic.site().line, expected);
    assert_eq!(diagnostic.causes().len(), 1);
    let mut report = DiagnosticReport::new();
    report.push(diagnostic);
    assert_eq!(report.len(), 1);

    let expected_report_line = line!() + 1;
    capture_report(&mut report);
    assert_eq!(report.diagnostics()[1].site().line, expected_report_line);
}
