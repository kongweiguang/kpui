// @author kongweiguang

//! Long deterministic replay coverage for all three independent equivalence oracles.

use super::support::CounterApp;
use crate::{DivergenceReport, EventLog, TestConfig, TestEvent, TestHost};
use kpui::scene::{DamageRect, FramePlan, LayerId, PrimitiveRange, QuadInstance, RenderOp};
use kpui_diagnostics::DiagCode;
use kpui_renderer_cpu::{ScalarReferenceResources, render_scalar_reference_detailed};
use kpui_types::{ClipId, Color, DevicePx, Px, Revision, Size};
const FUZZ_VIEWPORT: Size<Px> = Size::new(Px(160.0), Px(120.0));

/// Runs 500 seeded events per seed and validates all three oracles after every commit.
#[test]
fn three_oracles_readonly_replay_and_wp29a_scalar_parity() {
    let mut checked_frames = 0usize;
    let seeds = [0, 77, 8181, TestConfig::default().seed()];
    for seed in seeds {
        let config = TestConfig::new(FUZZ_VIEWPORT).with_seed(seed);
        let mut host = TestHost::new(config, CounterApp::new(seed % 11, seed % 17)).unwrap();
        assert_all_oracles(&host);
        checked_frames = checked_frames.saturating_add(1);
        let mut log = EventLog::new(seed);
        for step in 0..500usize {
            let event = log.generate_next();
            host.dispatch(event.clone()).unwrap();
            assert_all_oracles(&host);
            assert_complex_scene_parity(seed, step);
            checked_frames = checked_frames.saturating_add(1);
        }
    }
    assert_eq!(checked_frames, 2_004);
}

/// Requires each successful report to certify logical, derived, and pixel paths.
fn assert_all_oracles(host: &TestHost<CounterApp>) {
    let report = host
        .assert_incremental_matches_full()
        .unwrap_or_else(|divergence| panic!("unexpected KUI015 in seeded replay: {divergence}"));
    assert!(report.oracle1_logical_reconstruction());
    assert!(report.oracle2_derived_recompute());
    assert!(report.oracle3_pixel_parity());
}

/// Exercises overlapping alpha, a hard barrier, clip scope, and isolated group opacity.
fn assert_complex_scene_parity(seed: u64, step: usize) {
    let shift = ((seed ^ step as u64) % 9) as f32;
    let alpha = 96 + ((seed.wrapping_add(step as u64) % 96) as u8);
    let quads = vec![
        QuadInstance::solid_rect(
            [8.0 + shift, 8.0, 88.0 + shift, 70.0],
            Color::from_rgba8_premul(alpha, 0, 0, alpha),
        ),
        QuadInstance::solid_rect(
            [40.0, 20.0 + shift, 118.0, 84.0 + shift],
            Color::from_rgba8_premul(0, alpha, 0, alpha),
        ),
        QuadInstance::solid_rect(
            [24.0, 12.0, 136.0, 102.0],
            Color::from_rgba8_premul(0, 0, alpha, alpha),
        ),
    ];
    let base = FramePlan::new(
        Size::new(DevicePx(160), DevicePx(120)),
        Color::TRANSPARENT,
        Revision::INITIAL,
    )
    .with_quads(quads)
    .with_clips(vec![DamageRect::new(20, 12, 140, 108)])
    .with_layer_opacity(LayerId(1), 0.63);
    let painter = base.clone().with_ops(vec![
        RenderOp::Draw(PrimitiveRange { start: 0, count: 1 }),
        RenderOp::Draw(PrimitiveRange { start: 1, count: 1 }),
        RenderOp::Barrier,
        RenderOp::BeginLayer(LayerId(1)),
        RenderOp::PushClip(ClipId(1)),
        RenderOp::Draw(PrimitiveRange { start: 2, count: 1 }),
        RenderOp::PopClip,
        RenderOp::EndLayer(LayerId(1)),
        RenderOp::Composite(LayerId(1)),
    ]);
    let batched = base.with_ops(vec![
        RenderOp::Draw(PrimitiveRange { start: 0, count: 2 }),
        RenderOp::Barrier,
        RenderOp::BeginLayer(LayerId(1)),
        RenderOp::PushClip(ClipId(1)),
        RenderOp::Draw(PrimitiveRange { start: 2, count: 1 }),
        RenderOp::PopClip,
        RenderOp::EndLayer(LayerId(1)),
        RenderOp::Composite(LayerId(1)),
    ]);
    let resources = ScalarReferenceResources::new();
    let expected = render_scalar_reference_detailed(&painter, &resources)
        .unwrap_or_else(|error| panic!("strict painter scene rejected: {error:?}"));
    let actual = render_scalar_reference_detailed(&batched, &resources)
        .unwrap_or_else(|error| panic!("strict batched scene rejected: {error:?}"));
    assert_eq!(expected.bytes(), actual.bytes());
}

/// Replays a single injected scale fault from a new host and returns its first report.
fn replay_scale_fault(seed: u64, events: &[TestEvent]) -> Option<DivergenceReport> {
    let config = TestConfig::new(FUZZ_VIEWPORT).with_seed(seed);
    let mut host = TestHost::new(config, CounterApp::new(seed % 11, seed % 17)).ok()?;
    for event in events {
        let fault_event = matches!(event, TestEvent::ScaleFactorChanged(scale) if *scale == 1.5);
        if fault_event {
            host.runtime_mut().skip_next_projection();
        }
        host.dispatch(event.clone()).ok()?;
        match host.assert_incremental_matches_full() {
            Ok(_) => {}
            Err(divergence) if fault_event => return Some(divergence),
            Err(_) => return None,
        }
    }
    None
}

/// Shrinks an event-triggered stale-DPI failure while preserving its exact oracle and node path.
#[test]
fn event_fault_shrinks_from_fresh_hosts_with_identical_canonical_failure() {
    let seed = 77;
    let events = vec![
        TestEvent::MultiDomainUpdate {
            domain: 1,
            amount: 4,
        },
        TestEvent::KeyedInsert { key: 40, index: 1 },
        TestEvent::QueueEffect {
            tag: 9,
            payload: 31,
        },
        TestEvent::DynamicTextUpdate("shrink trigger context".to_owned()),
        TestEvent::ScaleFactorChanged(1.5),
    ];
    let original =
        replay_scale_fault(seed, &events).expect("scale event should expose stale projection");
    assert_eq!(original.code(), DiagCode::IncrementalDivergence);
    let still_matches = |candidate: &[TestEvent]| {
        replay_scale_fault(seed, candidate).is_some_and(|failure| {
            failure.oracle() == original.oracle()
                && failure.kind() == original.kind()
                && failure.path() == original.path()
        })
    };
    let reduced = crate::shrinker::shrink_event_sequence(seed, &events, still_matches);
    let repeated = crate::shrinker::shrink_event_sequence(seed, &events, still_matches);
    assert!(reduced.failure_preserved());
    assert!(reduced.events().len() <= 6);
    assert_eq!(reduced.replay_printout(), repeated.replay_printout());
    let replayed = replay_scale_fault(seed, reduced.events()).expect("shrunk sequence must replay");
    assert_eq!(replayed.oracle(), original.oracle());
    assert_eq!(replayed.kind(), original.kind());
    assert_eq!(replayed.path(), original.path());
}
