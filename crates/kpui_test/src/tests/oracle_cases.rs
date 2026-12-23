// @author kongweiguang

//! Oracle 1 randomized, replay-isolation, and fault-injection acceptance coverage.

use super::support::CounterApp;
use crate::{TestConfig, TestEvent, TestHost};
use core::num::NonZeroU32;
use kpui_diagnostics::DiagCode;
use kpui_kernel::SubscriptionKey;
use kpui_types::{NodeKey, RowKey, TopicId};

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
    assert!(report.oracle2_derived_recompute());
    assert!(report.oracle3_pixel_parity());
    assert_eq!(report.scopes(), 1);
    assert!(report.slots() >= 4);
    assert!(report.subscriptions() > 0);
    assert!(report.actions() > 0);
    assert!(report.dynamic_payload_bytes() > 0);
    assert!(report.replay_suppressed_effects() > 0);
}

/// Compares normalized route registration and exact bound payload across separate registries.
#[test]
fn normalized_route_registration_preserves_exact_row_payloads() {
    let left = TestHost::new(TestConfig::default(), CounterApp::new(0, 0)).unwrap();
    let right = TestHost::new(TestConfig::default(), CounterApp::new(0, 0)).unwrap();
    assert_ne!(
        left.runtime().registry().registry_id(),
        right.runtime().registry().registry_id()
    );
    let left_world = crate::oracle::world::capture_world(
        left.runtime().kernel(),
        left.runtime().registry(),
        left.runtime().root_scope(),
    );
    let right_world = crate::oracle::world::capture_world(
        right.runtime().kernel(),
        right.runtime().registry(),
        right.runtime().root_scope(),
    );
    let left_actions = row_actions(&left_world);
    let right_actions = row_actions(&right_world);
    assert_eq!(left_actions, right_actions);
    assert_eq!(left_actions.len(), 3);
    let mut payloads = Vec::with_capacity(left_actions.len());
    for (path, action) in left_actions {
        let row_node = path
            .split('/')
            .find_map(|part| part.strip_prefix("row:"))
            .and_then(|value| u64::from_str_radix(value, 16).ok())
            .map(NodeKey)
            .expect("row action path has a canonical row ancestor");
        let payload = action.payload();
        let row_key = RowKey::new(payload).expect("bound row payload is nonzero");
        assert_eq!(row_node, NodeKey::from_row(row_key));
        payloads.push(payload);
        assert_eq!(action.registration().ordinal(), 0);
        assert_eq!(action.registration().generation(), 1);
    }
    assert_eq!(payloads, vec![7, 20, 21]);
}

/// Returns canonical action records paired with their stable logical row paths.
fn row_actions(scopes: &[crate::CanonicalScope]) -> Vec<(String, crate::oracle::CanonicalAction)> {
    scopes
        .iter()
        .flat_map(crate::CanonicalScope::slots)
        .filter(|slot| slot.path().contains("/row:"))
        .flat_map(|slot| {
            slot.actions()
                .iter()
                .copied()
                .map(|action| (slot.path().to_owned(), action))
                .collect::<Vec<_>>()
        })
        .collect()
}

/// Confirms two stateful instances of one driver restore their own checkpoint values.
#[test]
fn same_driver_instances_reconstruct_independently_at_live_nodes() {
    let mut host = TestHost::new(TestConfig::default(), CounterApp::new(0, 10)).unwrap();
    host.dispatch(TestEvent::ComponentMutation {
        instance: 0,
        amount: 3,
    })
    .unwrap();
    host.dispatch(TestEvent::ComponentMutation {
        instance: 1,
        amount: 9,
    })
    .unwrap();
    let report = host.assert_incremental_matches_full().unwrap();
    assert!(report.oracle1_logical_reconstruction());
    assert!(report.replay_suppressed_effects() > 0);
    let values = [13, 20];
    for (index, expected) in values.into_iter().enumerate() {
        let (driver, node) = host
            .runtime()
            .app()
            .component_mount(index)
            .expect("each counter driver instance has a live node");
        let state = host
            .runtime()
            .registry()
            .component_state(driver, node)
            .expect("the live node retains its typed counter state");
        assert_eq!(state.0, expected);
    }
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
