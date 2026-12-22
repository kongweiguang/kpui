// @author kongweiguang

//! Oracle 1 randomized, replay-isolation, and fault-injection acceptance coverage.

use super::support::CounterApp;
use crate::{TestConfig, TestEvent, TestHost};
use core::num::NonZeroU32;
use kpui_diagnostics::DiagCode;
use kpui_kernel::SubscriptionKey;
use kpui_types::TopicId;

/// Runs domain and mounted component transactions from a deterministic random stream.
#[test]
fn randomized_domain_and_component_transactions_pass_oracle_one() {
    let seed = 0x07a0_51ee;
    let mut host =
        TestHost::new(TestConfig::default().with_seed(seed), CounterApp::new(3, 7)).unwrap();
    let mut log = crate::EventLog::new(seed);
    for _ in 0..128 {
        let event = log.generate_next();
        host.dispatch(event).unwrap();
    }
    let report = host.assert_incremental_matches_full().unwrap();
    assert!(report.oracle1_logical_reconstruction());
    assert!(!report.oracle2_derived_recompute());
    assert!(!report.oracle3_pixel_parity());
    assert_eq!(report.scopes(), 1);
    assert!(report.slots() >= 4);
    assert!(report.subscriptions() > 0);
    assert!(report.actions() > 0);
    assert!(report.dynamic_payload_bytes() > 0);
    assert!(report.replay_suppressed_effects() > 0);
}

/// Proves an omitted committed topic edge is reported at a canonical path with KUI015.
#[test]
fn missing_topic_subscription_is_a_kui015_divergence() {
    let mut host = TestHost::new(TestConfig::default(), CounterApp::new(0, 0)).unwrap();
    host.runtime_mut()
        .drop_subscription_once(SubscriptionKey::new(0, NonZeroU32::MIN, TopicId(11)));
    host.dispatch(TestEvent::User { kind: 2, value: 4 })
        .unwrap();
    let divergence = host.assert_incremental_matches_full().unwrap_err();
    assert_eq!(divergence.code(), DiagCode::IncrementalDivergence);
    assert_eq!(divergence.kind(), crate::DivergenceKind::Subscription);
    assert!(divergence.path().contains("key:") || divergence.path().contains("row:"));
    assert_eq!(divergence.seed(), TestConfig::default().seed());
}

/// Proves a skipped candidate commit leaves stale row payload bytes that Oracle 1 catches.
#[test]
fn stale_committed_payload_is_a_row_path_kui015_divergence() {
    let mut host =
        TestHost::new(TestConfig::default().with_seed(8181), CounterApp::new(0, 0)).unwrap();
    host.runtime_mut().skip_next_commit();
    host.dispatch(TestEvent::User { kind: 0, value: 9 })
        .unwrap();
    let divergence = host.assert_incremental_matches_full().unwrap_err();
    assert_eq!(divergence.code(), DiagCode::IncrementalDivergence);
    assert_eq!(divergence.kind(), crate::DivergenceKind::SlotContent);
    assert!(divergence.path().contains("row:"));
    assert_eq!(divergence.seed(), 8181);
}
