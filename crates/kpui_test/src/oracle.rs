// @author kongweiguang

//! Oracle 1 compares committed incremental state with a separately reconstructed runtime.

mod compare;
mod world;

use crate::clock::ManualClock;
use crate::config::TestConfig;
use crate::host::TestHost;
use crate::runtime::{InteractionState, TestApplication, TestRuntime};
use kpui_diagnostics::DiagCode;
use kpui_kernel::SubscriptionKey;
use kpui_types::{RouteId, StyleId};
use std::fmt;

/// One canonical committed slot with payload, child links, and action route targets.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CanonicalSlot {
    path: String,
    kind: u16,
    style: StyleId,
    flags: u16,
    payload_value: Option<u32>,
    children: Vec<String>,
    next_sibling: Option<String>,
    dynamic_payload: Option<Vec<u8>>,
    text: Option<String>,
    action_routes: Vec<RouteId>,
}

impl CanonicalSlot {
    /// Returns the dual-namespace canonical node path.
    #[must_use]
    pub fn path(&self) -> &str {
        &self.path
    }

    /// Returns the committed slot kind discriminant.
    #[must_use]
    pub const fn kind(&self) -> u16 {
        self.kind
    }

    /// Returns the shared style-table identity.
    #[must_use]
    pub const fn style(&self) -> StyleId {
        self.style
    }

    /// Returns orthogonal committed slot flags.
    #[must_use]
    pub const fn flags(&self) -> u16 {
        self.flags
    }

    /// Returns the non-text payload value whose meaning is not chunk-local.
    #[must_use]
    pub const fn payload_value(&self) -> Option<u32> {
        self.payload_value
    }

    /// Returns linked child paths in committed sibling order.
    #[must_use]
    pub fn children(&self) -> &[String] {
        &self.children
    }

    /// Returns the next sibling path, when one exists.
    #[must_use]
    pub fn next_sibling(&self) -> Option<&str> {
        self.next_sibling.as_deref()
    }

    /// Returns exact dynamic payload bytes owned by the committed chunk.
    #[must_use]
    pub fn dynamic_payload(&self) -> Option<&[u8]> {
        self.dynamic_payload.as_deref()
    }

    /// Returns committed text, including static text descriptors.
    #[must_use]
    pub fn text(&self) -> Option<&str> {
        self.text.as_deref()
    }

    /// Returns committed route handles in binding order.
    #[must_use]
    pub fn action_routes(&self) -> &[RouteId] {
        &self.action_routes
    }
}

/// One committed scope normalized to its mount path and subscription edges.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CanonicalScope {
    path: String,
    slots: Vec<CanonicalSlot>,
    subscriptions: Vec<SubscriptionKey>,
}

impl CanonicalScope {
    /// Returns the logical mount path of this scope.
    #[must_use]
    pub fn path(&self) -> &str {
        &self.path
    }

    /// Returns slots in the kernel's committed preorder.
    #[must_use]
    pub fn slots(&self) -> &[CanonicalSlot] {
        &self.slots
    }

    /// Returns the domain-scoped subscriptions committed for this scope.
    #[must_use]
    pub fn subscriptions(&self) -> &[SubscriptionKey] {
        &self.subscriptions
    }
}

/// Captured application and runtime state used to build the independent Oracle 1 world.
#[derive(Clone, Debug, PartialEq)]
pub struct AuthoritativeRuntimeSnapshot<S: Clone + 'static> {
    application: S,
    config: TestConfig,
    scopes: Vec<CanonicalScope>,
    interaction: InteractionState,
    clock: ManualClock,
    replay_seed: u64,
    replay_step: usize,
}

impl<S: Clone + 'static> AuthoritativeRuntimeSnapshot<S> {
    /// Returns the app's cloneable checkpoint bundle.
    #[must_use]
    pub const fn application(&self) -> &S {
        &self.application
    }

    /// Returns the viewport, scale, text profile, and seed configuration used by both worlds.
    #[must_use]
    pub const fn config(&self) -> &TestConfig {
        &self.config
    }

    /// Returns canonical committed scopes and their real kernel contents.
    #[must_use]
    pub fn scopes(&self) -> &[CanonicalScope] {
        &self.scopes
    }

    /// Returns focus, capture, hover, and active owners by canonical path.
    #[must_use]
    pub const fn interaction(&self) -> &InteractionState {
        &self.interaction
    }

    /// Returns the deterministic replay seed.
    #[must_use]
    pub const fn replay_seed(&self) -> u64 {
        self.replay_seed
    }

    /// Returns the event count at the captured replay point.
    #[must_use]
    pub const fn replay_step(&self) -> usize {
        self.replay_step
    }

    /// Returns deterministic virtual time and all scheduled timers captured at this point.
    #[must_use]
    pub const fn clock(&self) -> &ManualClock {
        &self.clock
    }
}

/// First-oracle success counts, with later oracle layers explicitly marked deferred.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct EquivalenceReport {
    oracle1_logical_reconstruction: bool,
    oracle2_derived_recompute: bool,
    oracle3_pixel_parity: bool,
    scopes: usize,
    slots: usize,
    subscriptions: usize,
    actions: usize,
    dynamic_payload_bytes: usize,
    replay_suppressed_effects: u64,
}

impl EquivalenceReport {
    /// Reports whether Oracle 1 completed successfully.
    #[must_use]
    pub const fn oracle1_logical_reconstruction(self) -> bool {
        self.oracle1_logical_reconstruction
    }

    /// Reports whether Oracle 2 ran; this is false in WP-07a.
    #[must_use]
    pub const fn oracle2_derived_recompute(self) -> bool {
        self.oracle2_derived_recompute
    }

    /// Reports whether Oracle 3 ran; this is false in WP-07a.
    #[must_use]
    pub const fn oracle3_pixel_parity(self) -> bool {
        self.oracle3_pixel_parity
    }

    /// Returns the number of canonical scopes compared.
    #[must_use]
    pub const fn scopes(self) -> usize {
        self.scopes
    }

    /// Returns the number of committed slots compared.
    #[must_use]
    pub const fn slots(self) -> usize {
        self.slots
    }

    /// Returns the number of topic subscriptions compared.
    #[must_use]
    pub const fn subscriptions(self) -> usize {
        self.subscriptions
    }

    /// Returns the number of action route bindings compared.
    #[must_use]
    pub const fn actions(self) -> usize {
        self.actions
    }

    /// Returns exact dynamic payload bytes included in the comparison.
    #[must_use]
    pub const fn dynamic_payload_bytes(self) -> usize {
        self.dynamic_payload_bytes
    }

    /// Returns effects discarded before reaching an external handler during replay.
    #[must_use]
    pub const fn replay_suppressed_effects(self) -> u64 {
        self.replay_suppressed_effects
    }
}

/// First observable logical difference between the committed and reconstructed worlds.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DivergenceReport {
    kind: DivergenceKind,
    path: String,
    seed: u64,
    step: usize,
    expected: String,
    actual: String,
}

impl DivergenceReport {
    /// Returns the required `KUI015` diagnostic code.
    #[must_use]
    pub const fn code(&self) -> DiagCode {
        DiagCode::IncrementalDivergence
    }

    /// Returns the first diverging logical comparison category.
    #[must_use]
    pub const fn kind(&self) -> DivergenceKind {
        self.kind
    }

    /// Returns the first diverging canonical node or scope path.
    #[must_use]
    pub fn path(&self) -> &str {
        &self.path
    }

    /// Returns the event log seed needed to reproduce the failure.
    #[must_use]
    pub const fn seed(&self) -> u64 {
        self.seed
    }

    /// Returns the number of events dispatched before this comparison.
    #[must_use]
    pub const fn step(&self) -> usize {
        self.step
    }

    /// Returns the reconstructed value observed by Oracle 1.
    #[must_use]
    pub fn expected(&self) -> &str {
        &self.expected
    }

    /// Returns the committed incremental value observed by Oracle 1.
    #[must_use]
    pub fn actual(&self) -> &str {
        &self.actual
    }
}

impl fmt::Display for DivergenceReport {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "{} at {} after step {} (seed {}): committed {}, reconstructed {}",
            self.code().as_str(),
            self.path,
            self.step,
            self.seed,
            self.actual,
            self.expected
        )
    }
}

impl core::error::Error for DivergenceReport {}

/// Oracle comparison category used to identify the first divergence.
#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DivergenceKind {
    /// A committed scope exists in only one world.
    ScopeTopology,
    /// A slot exists in only one world.
    SlotTopology,
    /// Slot content, payload, binding, or child links disagree.
    SlotContent,
    /// A scope's domain-topic subscription edges disagree.
    Subscription,
    /// A focus, capture, hover, or active path is absent from a reconstructed tree.
    InteractionOwner,
    /// Read-only replay executed an external effect.
    ReplaySideEffect,
    /// App reconstruction or fresh runtime initialization failed.
    Reconstruction,
}

/// Reconstructs a fresh app, registry, kernel, host, and text backend, then compares Oracle 1.
impl<A: TestApplication> TestHost<A> {
    pub fn assert_incremental_matches_full(&self) -> Result<EquivalenceReport, DivergenceReport> {
        let seed = self.event_log().seed();
        let step = self.event_log().events().len();
        let runtime = self.runtime();
        let view = runtime.view();
        let application = runtime.app().checkpoint(&view);
        let scopes =
            world::capture_world(runtime.kernel(), runtime.registry(), runtime.root_scope());
        let snapshot = AuthoritativeRuntimeSnapshot {
            application,
            config: self.config().clone(),
            scopes,
            interaction: runtime.interaction().clone(),
            clock: runtime.clock().clone(),
            replay_seed: seed,
            replay_step: step,
        };
        let seed = snapshot.replay_seed();
        let step = snapshot.replay_step();
        let replay_app = A::reconstruct(snapshot.application()).map_err(|error| {
            divergence(
                DivergenceKind::Reconstruction,
                "root",
                seed,
                step,
                "successful app reconstruction",
                &format!("{error}"),
            )
        })?;
        let replay = TestRuntime::replay(
            snapshot.config().clone(),
            replay_app,
            snapshot.clock().clone(),
            snapshot.interaction().clone(),
        )
        .map_err(|error| {
            divergence(
                DivergenceKind::Reconstruction,
                "root",
                seed,
                step,
                "successful runtime reconstruction",
                &format!("{error}"),
            )
        })?;
        let reconstructed =
            world::capture_world(replay.kernel(), replay.registry(), replay.root_scope());
        if replay.effects().executed_total() != 0 {
            return Err(divergence(
                DivergenceKind::ReplaySideEffect,
                "root",
                seed,
                step,
                "zero external effects executed",
                &replay.effects().executed_total().to_string(),
            ));
        }
        compare::compare_snapshots(
            &snapshot,
            &reconstructed,
            seed,
            step,
            replay.effects().suppressed_total(),
        )
    }
}

/// Creates a compact first-difference report with the stable replay bookmark.
pub(crate) fn divergence(
    kind: DivergenceKind,
    path: &str,
    seed: u64,
    step: usize,
    expected: &str,
    actual: &str,
) -> DivergenceReport {
    DivergenceReport {
        kind,
        path: path.to_owned(),
        seed,
        step,
        expected: expected.to_owned(),
        actual: actual.to_owned(),
    }
}

/// Returns the first root scope path, or a stable fallback when no committed scopes exist.
pub(crate) fn first_path(scopes: &[CanonicalScope], fallback: &str) -> String {
    scopes
        .iter()
        .find_map(|scope| scope.slots.first().map(|slot| slot.path.clone()))
        .unwrap_or_else(|| fallback.to_owned())
}
