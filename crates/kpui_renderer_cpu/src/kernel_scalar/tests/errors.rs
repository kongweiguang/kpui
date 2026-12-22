// @author kongweiguang

//! Strict unsupported-operation and malformed-stack regression tests.

use super::*;

/// Confirms unsupported operations and every malformed stack/range fail explicitly.
#[test]
fn malformed_operations_and_ranges_are_rejected() {
    let cases = [
        (
            vec![RenderOp::CustomPass(PassId(1))],
            ScalarRenderError::UnsupportedRenderOp,
        ),
        (
            vec![RenderOp::ExternalSurface(SurfaceId::INVALID)],
            ScalarRenderError::UnsupportedRenderOp,
        ),
        (
            vec![RenderOp::PopClip],
            ScalarRenderError::ClipStackUnderflow,
        ),
        (
            vec![RenderOp::PushClip(ClipId(1))],
            ScalarRenderError::UnknownClipId,
        ),
        (
            vec![
                RenderOp::BeginLayer(LayerId(1)),
                RenderOp::EndLayer(LayerId(2)),
            ],
            ScalarRenderError::LayerStackMismatch,
        ),
        (
            vec![RenderOp::BeginLayer(LayerId(1))],
            ScalarRenderError::UnclosedLayer,
        ),
        (
            vec![RenderOp::Composite(LayerId(1))],
            ScalarRenderError::MissingFinishedLayer,
        ),
        (
            vec![RenderOp::Draw(PrimitiveRange { start: 2, count: 1 })],
            ScalarRenderError::InvalidPrimitiveRange,
        ),
    ];
    for (ops, expected) in cases {
        assert_eq!(
            render_scalar_reference_detailed(&frame(ops), &ScalarReferenceResources::new()),
            Err(expected),
        );
    }
    let unclosed =
        frame(vec![RenderOp::PushClip(ClipId(1))]).with_clips(vec![DamageRect::new(0, 0, 1, 1)]);
    assert_eq!(
        render_scalar_reference_detailed(&unclosed, &ScalarReferenceResources::new()),
        Err(ScalarRenderError::UnclosedClipStack),
    );
    let duplicate = frame(vec![
        RenderOp::BeginLayer(LayerId(2)),
        RenderOp::BeginLayer(LayerId(2)),
    ]);
    assert_eq!(
        render_scalar_reference_detailed(&duplicate, &ScalarReferenceResources::new()),
        Err(ScalarRenderError::LayerStackMismatch),
    );
}

/// Confirms the legacy facade maps strict failures into `RenderError` without suppressing them.
#[test]
fn legacy_entry_point_maps_strict_errors() {
    let result = render_scalar_reference(&frame(vec![RenderOp::CustomPass(PassId(9))]));
    assert_eq!(
        result,
        Err(RenderError::ExtensionFailed(
            "scalar reference does not support this render operation"
        )),
    );
}
