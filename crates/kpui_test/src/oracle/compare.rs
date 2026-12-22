// @author kongweiguang

//! Stable first-difference checks for Oracle 1 snapshots.

use super::{
    AuthoritativeRuntimeSnapshot, CanonicalScope, DivergenceKind, DivergenceReport,
    EquivalenceReport, divergence, first_path,
};
use std::collections::{BTreeMap, BTreeSet};

/// Compares one captured committed world with independently reconstructed scopes.
pub(super) fn compare_snapshots<S: Clone + 'static>(
    snapshot: &AuthoritativeRuntimeSnapshot<S>,
    reconstructed: &[CanonicalScope],
    seed: u64,
    step: usize,
    suppressed_effects: u64,
) -> Result<EquivalenceReport, DivergenceReport> {
    compare_scope_sets(snapshot.scopes(), reconstructed, seed, step)?;
    check_interaction_owners(snapshot, reconstructed, seed, step)?;
    Ok(report(snapshot.scopes(), suppressed_effects))
}

/// Finds missing scopes, slots, subscriptions, or committed slot contents in stable path order.
fn compare_scope_sets(
    committed: &[CanonicalScope],
    rebuilt: &[CanonicalScope],
    seed: u64,
    step: usize,
) -> Result<(), DivergenceReport> {
    let committed_by_path = committed
        .iter()
        .map(|scope| (scope.path.as_str(), scope))
        .collect::<BTreeMap<_, _>>();
    let rebuilt_by_path = rebuilt
        .iter()
        .map(|scope| (scope.path.as_str(), scope))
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
            let scope = committed_by_path
                .get(path)
                .or_else(|| rebuilt_by_path.get(path));
            let node_path = scope
                .and_then(|entry| entry.slots.first())
                .map_or_else(|| path.to_owned(), |slot| slot.path.clone());
            return Err(divergence(
                DivergenceKind::ScopeTopology,
                &node_path,
                seed,
                step,
                "scope present in both worlds",
                "scope missing from one world",
            ));
        };
        compare_slots(committed_scope, rebuilt_scope, seed, step)?;
        if committed_scope.subscriptions != rebuilt_scope.subscriptions {
            let node_path = first_scope_node(committed_scope, rebuilt_scope);
            return Err(divergence(
                DivergenceKind::Subscription,
                &node_path,
                seed,
                step,
                &format!("{:?}", rebuilt_scope.subscriptions),
                &format!("{:?}", committed_scope.subscriptions),
            ));
        }
    }
    Ok(())
}

/// Compares canonical slot membership and all committed logical fields.
fn compare_slots(
    committed_scope: &CanonicalScope,
    rebuilt_scope: &CanonicalScope,
    seed: u64,
    step: usize,
) -> Result<(), DivergenceReport> {
    let committed = committed_scope
        .slots
        .iter()
        .map(|slot| (slot.path.as_str(), slot))
        .collect::<BTreeMap<_, _>>();
    let rebuilt = rebuilt_scope
        .slots
        .iter()
        .map(|slot| (slot.path.as_str(), slot))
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
                return Err(divergence(
                    DivergenceKind::SlotContent,
                    path,
                    seed,
                    step,
                    &format!("{expected:?}"),
                    &format!("{actual:?}"),
                ));
            }
            (Some(_), None) => {
                return Err(divergence(
                    DivergenceKind::SlotTopology,
                    path,
                    seed,
                    step,
                    "slot present in reconstructed world",
                    "committed slot is absent after reconstruction",
                ));
            }
            (None, Some(_)) => {
                return Err(divergence(
                    DivergenceKind::SlotTopology,
                    path,
                    seed,
                    step,
                    "slot absent from committed world",
                    "reconstructed slot is present",
                ));
            }
            (None, None) => {}
        }
    }
    Ok(())
}

/// Rejects interaction owners that do not resolve in both logical trees.
fn check_interaction_owners<S: Clone + 'static>(
    snapshot: &AuthoritativeRuntimeSnapshot<S>,
    rebuilt: &[CanonicalScope],
    seed: u64,
    step: usize,
) -> Result<(), DivergenceReport> {
    let paths = snapshot
        .scopes
        .iter()
        .chain(rebuilt)
        .flat_map(|scope| scope.slots.iter().map(|slot| slot.path.as_str()))
        .collect::<BTreeSet<_>>();
    let interaction = snapshot.interaction();
    let owners = interaction
        .focus()
        .into_iter()
        .chain(interaction.capture())
        .chain(interaction.hover())
        .chain(interaction.active());
    for owner in owners {
        if !paths.contains(owner) {
            return Err(divergence(
                DivergenceKind::InteractionOwner,
                owner,
                seed,
                step,
                "interaction owner resolves in both worlds",
                "canonical owner path is not committed",
            ));
        }
    }
    Ok(())
}

/// Counts compared committed records and marks the two future oracles as unexecuted.
fn report(scopes: &[CanonicalScope], suppressed_effects: u64) -> EquivalenceReport {
    let slots = scopes.iter().map(|scope| scope.slots.len()).sum();
    let subscriptions = scopes.iter().map(|scope| scope.subscriptions.len()).sum();
    let actions = scopes
        .iter()
        .flat_map(|scope| &scope.slots)
        .map(|slot| slot.action_routes.len())
        .sum();
    let dynamic_payload_bytes = scopes
        .iter()
        .flat_map(|scope| &scope.slots)
        .filter_map(|slot| slot.dynamic_payload.as_ref())
        .map(Vec::len)
        .sum();
    EquivalenceReport {
        oracle1_logical_reconstruction: true,
        oracle2_derived_recompute: false,
        oracle3_pixel_parity: false,
        scopes: scopes.len(),
        slots,
        subscriptions,
        actions,
        dynamic_payload_bytes,
        replay_suppressed_effects: suppressed_effects,
    }
}

/// Chooses a useful node path for scope-level differences.
fn first_scope_node(committed: &CanonicalScope, rebuilt: &CanonicalScope) -> String {
    first_path(&[committed.clone(), rebuilt.clone()], &committed.path)
}
