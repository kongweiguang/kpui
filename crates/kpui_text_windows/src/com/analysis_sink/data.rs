// @author kongweiguang

//! Reserved analysis snapshots consumed by the native paragraph shaper.

use crate::com::vtables::{DWriteLineBreakpoint, DWriteScriptAnalysis};
use kpui_text::AllocationReservation;

#[derive(Debug)]
pub(crate) struct AnalysisData {
    pub(crate) scripts: Vec<DWriteScriptAnalysis>,
    pub(crate) bidi_levels: Vec<u8>,
    pub(crate) breaks: Vec<DWriteLineBreakpoint>,
    pub(super) _reservation: AllocationReservation,
}
