// @author kongweiguang

//! Focused acceptance tests for configuration, virtual time, effects, budgets, and shrinking.

mod derived_cases;
mod fuzz;
mod oracle_cases;
mod pixel_cases;
mod support;

use crate::{
    Budget, BudgetMeasure, ClockError, DeterministicEffectQueue, EventLog, ManualClock, TestConfig,
    TestError, TestEvent,
};
use kpui::text::TextProfile;
use kpui_diagnostics::DiagCode;
use kpui_kernel::Effect;
use kpui_types::{Px, Size};
use support::CounterApp;

/// Checks the shared `ScaleFactor` domain and preserves configuration builder accessors.
#[test]
fn config_scale_boundaries_and_builders_are_compatible() {
    assert!(TestConfig::default().validate().is_ok());
    assert!(
        TestConfig::default()
            .with_scale_factor(0.25)
            .validate()
            .is_ok()
    );
    assert!(
        TestConfig::default()
            .with_scale_factor(16.0)
            .validate()
            .is_ok()
    );
    assert!(
        TestConfig::default()
            .with_scale_factor(f32::MIN_POSITIVE)
            .validate()
            .is_ok()
    );
    assert_eq!(
        TestConfig::default().with_scale_factor(0.0).validate(),
        Err(TestError::InvalidScaleFactor(0.0))
    );
    assert_eq!(
        TestConfig::default().with_scale_factor(16.01).validate(),
        Err(TestError::InvalidScaleFactor(16.01))
    );
    assert!(matches!(
        TestConfig::default().with_scale_factor(f32::NAN).validate(),
        Err(TestError::InvalidScaleFactor(value)) if value.is_nan()
    ));
    assert_eq!(
        TestConfig::default()
            .with_scale_factor(f32::INFINITY)
            .validate(),
        Err(TestError::InvalidScaleFactor(f32::INFINITY))
    );
    assert_eq!(
        TestConfig::new(Size::new(Px(f32::NAN), Px(10.0))).validate(),
        Err(TestError::NonFiniteViewport)
    );
    assert_eq!(
        TestConfig::new(Size::new(Px(0.0), Px(10.0))).validate(),
        Err(TestError::NonPositiveViewport)
    );
    let config = TestConfig::default()
        .with_seed(91)
        .with_text_profile(TextProfile::PinnedPortable);
    assert_eq!(config.seed(), 91);
    assert_eq!(config.text_profile(), TextProfile::PinnedPortable);
}

/// Verifies every budget counter can intercept an over-limit frame.
#[test]
fn budget_dimensions_are_checked() {
    let mut host = crate::TestHost::new(TestConfig::default(), CounterApp::new(0, 0)).unwrap();
    host.dispatch(TestEvent::User { kind: 3, value: 99 })
        .unwrap();
    let violation = host
        .assert_budget(
            Budget::new()
                .with_max_emitted_scopes(0)
                .with_max_measured_nodes(10)
                .with_max_steady_alloc_bytes(10)
                .with_max_stale_ids(0),
        )
        .unwrap_err();
    assert_eq!(violation.exceeded().len(), 4);
    assert!(
        violation.exceeded().iter().any(|entry| {
            entry.measure() == BudgetMeasure::EmittedScopes && entry.actual() == 1
        })
    );
    assert!(
        violation.exceeded().iter().any(|entry| {
            entry.measure() == BudgetMeasure::MeasuredNodes && entry.actual() == 99
        })
    );
    assert!(violation.exceeded().iter().any(|entry| {
        entry.measure() == BudgetMeasure::SteadyAllocBytes && entry.actual() == 99
    }));
    assert!(
        violation
            .exceeded()
            .iter()
            .any(|entry| { entry.measure() == BudgetMeasure::StaleIds && entry.actual() == 1 })
    );
}

/// Verifies virtual timer order and exact deadlines without any operating-system sleep.
#[test]
fn manual_clock_advances_exact_deadlines_and_fires_once() {
    let mut clock = ManualClock::new();
    let blink = clock.schedule_after_ms(530).unwrap();
    let idle = clock.schedule_after_ms(15_000).unwrap();
    let chord = clock.schedule_after_ms(1_500).unwrap();
    let recovery = clock.schedule_after_ms(350).unwrap();
    assert!(clock.advance_ms(349).unwrap().fired().is_empty());
    assert_eq!(clock.advance_ms(1).unwrap().fired(), &[recovery]);
    assert_eq!(clock.advance_ms(180).unwrap().fired(), &[blink]);
    assert_eq!(clock.advance_ms(970).unwrap().fired(), &[chord]);
    assert_eq!(clock.advance_ms(13_500).unwrap().fired(), &[idle]);
    assert_eq!(clock.now_ms(), 15_000);
    assert_eq!(clock.pending_timer_count(), 0);
    assert_eq!(clock.advance_ms(1).unwrap().fired().len(), 0);
    assert_eq!(
        clock.advance_to_ms(1).unwrap_err(),
        ClockError::TimeWentBackwards
    );
}

/// Confirms FIFO cascades settle cleanly and runaway effects fail with KUI012.
#[test]
fn settle_is_bounded_fifo_and_does_not_advance_virtual_time() {
    let mut finite = DeterministicEffectQueue::default();
    finite.set_handler(|effect| {
        if effect.tag() < 3 {
            vec![Effect::new(effect.tag() + 1, effect.payload())]
        } else {
            Vec::new()
        }
    });
    finite.enqueue(Effect::new(1, 8));
    finite.enqueue(Effect::new(2, 9));
    let settled = finite.settle(8).unwrap();
    assert_eq!(settled.executed(), 5);
    assert_eq!(settled.remaining(), 0);

    let mut host = crate::TestHost::new(TestConfig::default(), CounterApp::new(0, 0)).unwrap();
    host.settle(8).unwrap();
    let before = host.runtime().clock().now_ms();
    host.runtime_mut()
        .effects_mut()
        .set_handler(|effect| vec![effect]);
    host.runtime_mut().effects_mut().enqueue(Effect::new(99, 1));
    let error = host.settle(3).unwrap_err();
    let TestError::EffectLoop(error) = error else {
        panic!("expected bounded effect loop error");
    };
    assert_eq!(error.code(), DiagCode::IdleWakeupLeak);
    assert_eq!(error.max_steps(), 3);
    assert_eq!(error.remaining(), 1);
    assert_eq!(host.runtime().clock().now_ms(), before);
}

/// Checks seeded generation and binary delta debugging produce stable replay output.
#[test]
fn seeded_event_log_and_shrinker_are_deterministic() {
    let mut left = EventLog::new(77);
    let mut right = EventLog::new(77);
    for _ in 0..20 {
        assert_eq!(left.generate_next(), right.generate_next());
    }
    let mut long = vec![TestEvent::User { kind: 0, value: 1 }; 64];
    long[31] = TestEvent::User { kind: 99, value: 7 };
    let reduced = crate::shrinker::shrink_event_sequence(77, &long, |events| {
        events
            .iter()
            .any(|event| matches!(event, TestEvent::User { kind: 99, .. }))
    });
    let repeat = crate::shrinker::shrink_event_sequence(77, &long, |events| {
        events
            .iter()
            .any(|event| matches!(event, TestEvent::User { kind: 99, .. }))
    });
    assert!(reduced.failure_preserved());
    assert!(reduced.events().len() <= 6);
    assert_eq!(reduced, repeat);
    assert!(reduced.replay_printout().contains("seed=77"));
}
