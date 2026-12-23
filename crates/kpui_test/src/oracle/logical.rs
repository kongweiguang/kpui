// @author kongweiguang

//! Oracle 1 independently reconstructs committed logical state and component instances.

use super::report::{self, ReportContext};
use super::world;
use super::{
    AuthoritativeRuntimeSnapshot, CanonicalScope, DivergenceKind, DivergenceReport,
    EquivalenceReport, OracleLabel,
};
use crate::effects::ExecutionMode;
use crate::host::TestHost;
use crate::runtime::{TestApplication, TestRuntime};
use std::collections::{BTreeMap, BTreeSet};

/// Reconstructs a fresh app, registry, kernel, and component states, then compares logical state.
pub(super) fn compare<A: TestApplication>(
    host: &TestHost<A>,
    context: &ReportContext,
) -> Result<EquivalenceReport, DivergenceReport> {
    let runtime = host.runtime();
    let snapshot = AuthoritativeRuntimeSnapshot {
        application: runtime.app().checkpoint(&runtime.view()),
        config: runtime.config().clone(),
        scopes: world::capture_world(runtime.kernel(), runtime.registry(), runtime.root_scope()),
        interaction: runtime.interaction().clone(),
        clock: runtime.clock().clone(),
        replay_seed: context.seed,
        replay_step: context.step,
    };
    let replay_app = A::reconstruct(snapshot.application()).map_err(|error| {
        report::divergence(
            OracleLabel::LogicalReconstruction,
            DivergenceKind::Reconstruction,
            "root",
            context,
            "successful app reconstruction",
            error.to_string(),
        )
    })?;
    let replay = TestRuntime::replay(
        snapshot.config().clone(),
        replay_app,
        snapshot.clock().clone(),
        snapshot.interaction().clone(),
    )
    .map_err(|error| {
        report::divergence(
            OracleLabel::LogicalReconstruction,
            DivergenceKind::Reconstruction,
            "root",
            context,
            "successful runtime reconstruction",
            error.to_string(),
        )
    })?;
    if replay.mode() != ExecutionMode::ReadOnlyReplay {
        return Err(report::divergence(
            OracleLabel::LogicalReconstruction,
            DivergenceKind::Reconstruction,
            "root",
            context,
            "ReadOnlyReplay mode",
            format!("{:?}", replay.mode()),
        ));
    }
    if replay.effects().executed_total() != 0 {
        return Err(report::divergence(
            OracleLabel::LogicalReconstruction,
            DivergenceKind::ReplaySideEffect,
            "root",
            context,
            "zero replay effects executed",
            replay.effects().executed_total().to_string(),
        ));
    }
    let rebuilt = world::capture_world(replay.kernel(), replay.registry(), replay.root_scope());
    compare_scope_sets(snapshot.scopes(), &rebuilt, context)?;
    compare_interaction(snapshot.interaction(), replay.interaction(), context)?;
    Ok(logical_report(
        snapshot.scopes(),
        replay.effects().suppressed_total(),
    ))
}

/// Compares scope and slot topology, subscriptions, action identities, and payloads by path.
fn compare_scope_sets(
    committed: &[CanonicalScope],
    rebuilt: &[CanonicalScope],
    context: &ReportContext,
) -> Result<(), DivergenceReport> {
    let committed_by_path = committed
        .iter()
        .map(|scope| (scope.path(), scope))
        .collect::<BTreeMap<_, _>>();
    let rebuilt_by_path = rebuilt
        .iter()
        .map(|scope| (scope.path(), scope))
        .collect::<BTreeMap<_, _>>();
    let paths = committed_by_path
        .keys()
        .chain(rebuilt_by_path.keys())
        .copied()
        .collect::<BTreeSet<_>>();
    for path in paths {
        let (Some(committed_scope), Some(rebuilt_scope)) =
            (committed_by_path.get(path), rebuilt_by_path.get(path))
        else {
            return Err(report::divergence(
                OracleLabel::LogicalReconstruction,
                DivergenceKind::ScopeTopology,
                path,
                context,
                "scope present in both worlds",
                "scope missing from one world",
            ));
        };
        compare_slots(committed_scope, rebuilt_scope, context)?;
        if committed_scope.subscriptions != rebuilt_scope.subscriptions {
            return Err(report::divergence(
                OracleLabel::LogicalReconstruction,
                DivergenceKind::Subscription,
                first_scope_node(committed_scope, rebuilt_scope),
                context,
                format!("{:?}", rebuilt_scope.subscriptions),
                format!("{:?}", committed_scope.subscriptions),
            ));
        }
    }
    Ok(())
}

/// Compares all canonical slot fields, including logical action registration and exact payload.
fn compare_slots(
    committed_scope: &CanonicalScope,
    rebuilt_scope: &CanonicalScope,
    context: &ReportContext,
) -> Result<(), DivergenceReport> {
    let committed = committed_scope
        .slots
        .iter()
        .map(|slot| (slot.path(), slot))
        .collect::<BTreeMap<_, _>>();
    let rebuilt = rebuilt_scope
        .slots
        .iter()
        .map(|slot| (slot.path(), slot))
        .collect::<BTreeMap<_, _>>();
    let paths = committed
        .keys()
        .chain(rebuilt.keys())
        .copied()
        .collect::<BTreeSet<_>>();
    for path in paths {
        match (committed.get(path), rebuilt.get(path)) {
            (Some(actual), Some(expected)) if *actual == *expected => {}
            (Some(actual), Some(expected)) => {
                return Err(report::divergence(
                    OracleLabel::LogicalReconstruction,
                    DivergenceKind::SlotContent,
                    path,
                    context,
                    format!("{expected:?}"),
                    format!("{actual:?}"),
                ));
            }
            (Some(_), None) => {
                return Err(report::divergence(
                    OracleLabel::LogicalReconstruction,
                    DivergenceKind::SlotTopology,
                    path,
                    context,
                    "slot present in reconstructed world",
                    "committed slot absent after reconstruction",
                ));
            }
            (None, Some(_)) => {
                return Err(report::divergence(
                    OracleLabel::LogicalReconstruction,
                    DivergenceKind::SlotTopology,
                    path,
                    context,
                    "slot absent from committed world",
                    "reconstructed slot is present",
                ));
            }
            (None, None) => {}
        }
    }
    Ok(())
}

/// Compares every interaction owner directly instead of accepting a shared union of paths.
fn compare_interaction(
    committed: &crate::runtime::InteractionState,
    rebuilt: &crate::runtime::InteractionState,
    context: &ReportContext,
) -> Result<(), DivergenceReport> {
    if committed == rebuilt {
        return Ok(());
    }
    let path = interaction_difference_path(committed, rebuilt);
    Err(report::divergence(
        OracleLabel::LogicalReconstruction,
        DivergenceKind::InteractionOwner,
        path,
        context,
        format!("{rebuilt:?}"),
        format!("{committed:?}"),
    ))
}

/// Finds the first differing focus, capture, hover, or active owner for a useful path.
fn interaction_difference_path(
    committed: &crate::runtime::InteractionState,
    rebuilt: &crate::runtime::InteractionState,
) -> String {
    for (actual, expected) in [
        (committed.focus(), rebuilt.focus()),
        (committed.capture(), rebuilt.capture()),
        (committed.hover(), rebuilt.hover()),
    ] {
        if actual != expected {
            return actual.or(expected).unwrap_or("root").to_owned();
        }
    }
    committed
        .active()
        .chain(rebuilt.active())
        .next()
        .unwrap_or("root")
        .to_owned()
}

/// Chooses a stable node path for scope-level differences.
fn first_scope_node(committed: &CanonicalScope, rebuilt: &CanonicalScope) -> String {
    committed
        .slots
        .first()
        .or_else(|| rebuilt.slots.first())
        .map_or_else(|| committed.path.clone(), |slot| slot.path.clone())
}

/// Counts Oracle 1 records and suppressed effects for the final three-oracle summary.
fn logical_report(scopes: &[CanonicalScope], suppressed_effects: u64) -> EquivalenceReport {
    let slots = scopes.iter().map(|scope| scope.slots.len()).sum();
    let subscriptions = scopes.iter().map(|scope| scope.subscriptions.len()).sum();
    let actions = scopes
        .iter()
        .flat_map(|scope| &scope.slots)
        .map(|slot| slot.actions.len())
        .sum();
    let dynamic_payload_bytes = scopes
        .iter()
        .flat_map(|scope| &scope.slots)
        .filter_map(|slot| slot.dynamic_payload.as_ref())
        .map(Vec::len)
        .sum();
    EquivalenceReport {
        oracle1_logical_reconstruction: true,
        scopes: scopes.len(),
        slots,
        subscriptions,
        actions,
        dynamic_payload_bytes,
        replay_suppressed_effects: suppressed_effects,
        ..EquivalenceReport::default()
    }
}
