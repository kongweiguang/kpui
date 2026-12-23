// @author kongweiguang

//! Runs the DirectWrite script, `BiDi`, and line-break analysis passes.

use crate::TextError;
use crate::cache_bridge::BackendInner;
use crate::com;
use crate::com::analysis_sink::{AnalysisData, AnalysisSink, AnalysisSource};
use crate::utf16::Utf16Text;
use kpui_text::{ParagraphRequest, ReservationBackedBuilder};

/// Creates callback objects, runs all three analysis passes, and returns owned results.
pub(crate) fn analyze(
    inner: &BackendInner,
    request: &ParagraphRequest,
    mapped: &Utf16Text,
    builder: &ReservationBackedBuilder,
) -> Result<(AnalysisSource, AnalysisData), TextError> {
    let source = AnalysisSource::new(
        mapped.units(),
        request.locale(),
        paragraph_is_rtl(request.text()),
        builder,
    )?;
    let sink = AnalysisSink::new(mapped.units().len(), builder)?;
    com::analyze_text(
        &inner.analyzer,
        source.as_raw(),
        sink.as_raw(),
        mapped.units().len() as u32,
    )?;
    Ok((source, sink.snapshot(builder)?))
}

/// Chooses the paragraph base direction from the first strong directional scalar.
fn paragraph_is_rtl(text: &str) -> bool {
    for scalar in text.chars() {
        if is_rtl(scalar) {
            return true;
        }
        if scalar.is_ascii_alphabetic() || is_cjk(scalar) {
            return false;
        }
    }
    false
}

/// Recognizes the common right-to-left strong-script ranges used for paragraph defaults.
fn is_rtl(scalar: char) -> bool {
    matches!(
        scalar as u32,
        0x0590..=0x08ff | 0xfb1d..=0xfdff | 0xfe70..=0xfeff | 0x10800..=0x10fff
    )
}

/// Recognizes common left-to-right East Asian scripts for base-direction selection.
fn is_cjk(scalar: char) -> bool {
    matches!(scalar as u32, 0x2e80..=0x9fff | 0xf900..=0xfaff | 0x20000..=0x3134f)
}
