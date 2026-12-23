// @author kongweiguang

//! Three-oracle equivalence verification and stable `KUI015` divergence records.

pub(crate) mod derived;
mod logical;
pub(crate) mod pixels;
mod report;
pub(crate) mod world;

use crate::clock::ManualClock;
use crate::config::TestConfig;
use crate::host::TestHost;
use crate::runtime::{InteractionState, TestApplication};
use kpui_diagnostics::{DiagCode, Diagnostic};
use kpui_kernel::SubscriptionKey;
use kpui_renderer_cpu::ScalarRenderError;
use kpui_types::StyleId;
use std::fmt;

/// Canonical action target identity independent of its owning registry instance.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LogicalRouteRegistration {
    ordinal: u32,
    generation: u32,
}

impl LogicalRouteRegistration {
    /// Returns the route registration ordinal within its registry.
    #[must_use]
    pub const fn ordinal(self) -> u32 {
        self.ordinal
    }

    /// Returns the registration generation used to distinguish retired and reused slots.
    #[must_use]
    pub const fn generation(self) -> u32 {
        self.generation
    }
}

/// Exact committed action registration and payload for one logical slot.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CanonicalAction {
    registration: LogicalRouteRegistration,
    payload: u64,
}

impl CanonicalAction {
    /// Returns the normalized logical route registration.
    #[must_use]
    pub const fn registration(self) -> LogicalRouteRegistration {
        self.registration
    }

    /// Returns the exact committed action payload bits.
    #[must_use]
    pub const fn payload(self) -> u64 {
        self.payload
    }
}

/// One canonical committed slot with payload, child links, and normalized action bindings.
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
    actions: Vec<CanonicalAction>,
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

    /// Returns normalized action registrations and their exact payloads.
    #[must_use]
    pub fn actions(&self) -> &[CanonicalAction] {
        &self.actions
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

/// Captured app and runtime state used to build the independent logical reconstruction.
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

/// Successful counts from the logical, derived-state, and scalar-pixel oracles.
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

    /// Reports whether Oracle 2 completed successfully.
    #[must_use]
    pub const fn oracle2_derived_recompute(self) -> bool {
        self.oracle2_derived_recompute
    }

    /// Reports whether Oracle 3 completed successfully.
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

    /// Returns the number of action bindings compared.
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

/// Oracle identity attached to every deterministic divergence record.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OracleLabel {
    /// Independent logical reconstruction and read-only replay.
    LogicalReconstruction,
    /// Fresh layout, scene, interaction, and IME derivation.
    DerivedState,
    /// Damaged incremental framebuffer versus scalar declaration-order rendering.
    Rendering,
}

impl OracleLabel {
    /// Returns the stable numeric oracle label used in `KUI015` details.
    #[must_use]
    pub const fn number(self) -> u8 {
        match self {
            Self::LogicalReconstruction => 1,
            Self::DerivedState => 2,
            Self::Rendering => 3,
        }
    }
}

/// First divergence with a canonical path and deterministic replay metadata.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DivergenceReport {
    oracle: OracleLabel,
    kind: DivergenceKind,
    path: Box<str>,
    seed: u64,
    step: usize,
    last_event: Option<Box<str>>,
    dirty_cause: Box<str>,
    expected: Box<str>,
    actual: Box<str>,
    scalar_render_error: Option<ScalarRenderError>,
}

impl DivergenceReport {
    /// Returns the recorded KUI015 diagnostic code.
    #[must_use]
    pub const fn code(&self) -> DiagCode {
        DiagCode::IncrementalDivergence
    }

    /// Returns the oracle number that found the first difference.
    #[must_use]
    pub const fn oracle(&self) -> OracleLabel {
        self.oracle
    }

    /// Returns the first diverging comparison category.
    #[must_use]
    pub const fn kind(&self) -> DivergenceKind {
        self.kind
    }

    /// Returns the canonical node, scope, or pixel coordinate path.
    #[must_use]
    pub fn path(&self) -> &str {
        &self.path
    }

    /// Returns the event-log seed needed to reproduce the failure.
    #[must_use]
    pub const fn seed(&self) -> u64 {
        self.seed
    }

    /// Returns the number of logged events dispatched before this comparison.
    #[must_use]
    pub const fn step(&self) -> usize {
        self.step
    }

    /// Returns the last logged event, when one exists.
    #[must_use]
    pub fn last_event(&self) -> Option<&str> {
        self.last_event.as_deref()
    }

    /// Returns the event-derived invalidation cause recorded for this comparison.
    #[must_use]
    pub fn dirty_cause(&self) -> &str {
        &self.dirty_cause
    }

    /// Returns the independent oracle's expected summary.
    #[must_use]
    pub fn expected(&self) -> &str {
        &self.expected
    }

    /// Returns the retained or reconstructed value that differed.
    #[must_use]
    pub fn actual(&self) -> &str {
        &self.actual
    }

    /// Returns the exact strict scalar rendering error when Oracle 3 could not render its reference.
    #[must_use]
    pub const fn scalar_render_error(&self) -> Option<ScalarRenderError> {
        self.scalar_render_error
    }

    /// Builds the structured KUI015 diagnostic represented by this report.
    #[must_use]
    pub fn diagnostic(&self) -> Diagnostic {
        Diagnostic::capture(self.code(), self.path.to_string(), self.to_string())
            .with_frame(self.step as u64)
    }
}

impl fmt::Display for DivergenceReport {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            formatter,
            "{} oracle {} at {} after step {} (seed {}): expected {}, actual {}",
            self.code().as_str(),
            self.oracle.number(),
            self.path,
            self.step,
            self.seed,
            self.expected,
            self.actual
        )
    }
}

impl core::error::Error for DivergenceReport {}

/// Comparison category used to identify the first divergence.
#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DivergenceKind {
    /// A committed scope exists in only one world.
    ScopeTopology,
    /// A slot exists in only one world.
    SlotTopology,
    /// Slot content, payload, action registration, or child links disagree.
    SlotContent,
    /// A scope's domain-topic subscription edges disagree.
    Subscription,
    /// Reconstructed focus, hover, active, or capture differs from committed state.
    InteractionOwner,
    /// Read-only replay executed an external effect.
    ReplaySideEffect,
    /// App reconstruction or fresh runtime initialization failed.
    Reconstruction,
    /// Logical layout boxes differ or contain invalid coordinates.
    Layout,
    /// Shared-edge snapped physical bounds differ.
    SnappedBounds,
    /// A deterministic hit-test sample resolves to a different node.
    HitTest,
    /// Input method session or target geometry differs.
    ImeTarget,
    /// Painter primitives, clips, layers, or draw operations differ.
    FramePlan,
    /// Premultiplied framebuffer dimensions or channels differ.
    Pixel,
    /// Strict scalar rendering rejected an operation or resource.
    ScalarRender,
}

/// Compares the live host against all three independent equivalence paths.
impl<A: TestApplication> TestHost<A> {
    /// Runs read-only logical reconstruction, cold derivation, and declaration-order pixel parity.
    pub fn assert_incremental_matches_full(&self) -> Result<EquivalenceReport, DivergenceReport> {
        let context = report::context(self);
        let logical = logical::compare(self, &context)?;
        derived::compare(self.runtime(), &context)?;
        pixels::compare(self.runtime(), &context)?;
        Ok(EquivalenceReport {
            oracle1_logical_reconstruction: true,
            oracle2_derived_recompute: true,
            oracle3_pixel_parity: true,
            ..logical
        })
    }
}
