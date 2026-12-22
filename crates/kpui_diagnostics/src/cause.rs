// @author kongweiguang

//! Typed, bounded root-cause chains and duplicate sibling identity evidence.

use core::fmt;
use kpui_types::{LocalNodeKey, NodeId, SourceSite};

/// Maximum number of retained causal records per diagnostic.
pub const MAX_CAUSES: usize = 8;

/// Transaction result attached to a rejected duplicate sibling block.
#[non_exhaustive]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum RollbackOutcome {
    /// The candidate state was discarded and the committed state remains active.
    #[default]
    RolledBackToCommitted,
    /// A caller retained the candidate for a later retry.
    RetryPending,
    /// The owner could not restore a committed snapshot.
    RollbackFailed,
}

/// Full evidence for a duplicate sibling key in its explicit static or row namespace.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DuplicateSibling {
    /// Parent whose sibling set contains the duplicate.
    pub parent: NodeId,
    /// Namespaced key shared by both declarations.
    pub local_key: LocalNodeKey,
    /// First declaration location.
    pub first_site: SourceSite,
    /// Conflicting declaration location.
    pub duplicate_site: SourceSite,
    /// Result of rejecting the candidate transaction.
    pub rollback: RollbackOutcome,
}

impl DuplicateSibling {
    /// Formats the persistent identity as `row:<hex>` or `key:<hex>`.
    #[must_use]
    pub fn namespaced_key(&self) -> String {
        let namespace = if self.local_key.is_row_keyed {
            "row"
        } else {
            "key"
        };
        format!("{namespace}:{:x}", self.local_key.key.0)
    }
}

impl fmt::Display for DuplicateSibling {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        let namespace = if self.local_key.is_row_keyed {
            "row"
        } else {
            "key"
        };
        write!(formatter, "{namespace}:{:x}", self.local_key.key.0)
    }
}

/// One structured upstream reason for a diagnostic.
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq)]
pub enum DiagnosticCause {
    /// Placeholder used only to keep the bounded chain inline.
    None,
    /// A fixed ancestor axis limited a descendant's geometry.
    FixedAxisConstraint {
        /// Human-readable ancestor path.
        ancestor_path: String,
        /// Axis name serialized through the shared JSON string writer.
        axis: &'static str,
        /// Fixed size cap in logical pixels.
        limit_px: f32,
        /// Source declaration for the constraint.
        site: SourceSite,
    },
    /// The first declaration of a conflicting sibling identity.
    ConflictingSibling {
        /// First declaration source location.
        first_site: SourceSite,
        /// Raw key value retained for compatibility.
        key_raw: u64,
    },
    /// Both sites and the rollback outcome for a namespaced duplicate.
    DuplicateSibling(DuplicateSibling),
    /// A stale generational handle was observed.
    StaleHandle {
        /// Handle category label.
        kind: &'static str,
        /// Physical slot index.
        index: u32,
        /// Generation encoded by the stale handle.
        expected_generation: u32,
        /// Generation currently stored in the slot.
        observed_generation: u32,
    },
    /// A scope emitted too many slots after a local change.
    BroadScopeInvalidation { emitted_slots: u32 },
    /// The first canonical field that diverged from a reference rebuild.
    CanonicalMismatch {
        /// Field identifier.
        field: &'static str,
        /// Incremental result.
        incremental: String,
        /// Reference rebuild result.
        full_rebuild: String,
    },
    /// A concise additional explanation.
    Message(String),
}

/// Fixed-capacity causal chain; overflow is reported instead of reallocating the chain.
#[derive(Clone, Debug, PartialEq)]
pub struct CausalChain {
    entries: [DiagnosticCause; MAX_CAUSES],
    len: usize,
    truncated: bool,
}

impl Default for CausalChain {
    fn default() -> Self {
        Self::new()
    }
}

impl CausalChain {
    /// Constructs an empty inline chain.
    #[must_use]
    pub fn new() -> Self {
        Self {
            entries: std::array::from_fn(|_| DiagnosticCause::None),
            len: 0,
            truncated: false,
        }
    }

    /// Appends a cause or marks the chain truncated when its fixed capacity is full.
    pub fn push(&mut self, cause: DiagnosticCause) -> bool {
        if self.len == MAX_CAUSES {
            self.truncated = true;
            return false;
        }
        self.entries[self.len] = cause;
        self.len += 1;
        true
    }

    /// Returns the retained causal records in order.
    #[must_use]
    pub fn as_slice(&self) -> &[DiagnosticCause] {
        &self.entries[..self.len]
    }

    /// Returns whether an additional cause exceeded the fixed chain capacity.
    #[must_use]
    pub const fn is_truncated(&self) -> bool {
        self.truncated
    }

    pub(crate) fn redact_sensitive_text(&mut self) {
        for cause in &mut self.entries[..self.len] {
            match cause {
                DiagnosticCause::FixedAxisConstraint { ancestor_path, .. } => {
                    *ancestor_path = "[REDACTED]".to_owned();
                }
                DiagnosticCause::CanonicalMismatch {
                    incremental,
                    full_rebuild,
                    ..
                } => {
                    *incremental = "[REDACTED]".to_owned();
                    *full_rebuild = "[REDACTED]".to_owned();
                }
                DiagnosticCause::Message(message) => *message = "[REDACTED]".to_owned(),
                _ => {}
            }
        }
    }
}

/// Deterministic location in a replayable input sequence.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct ReplayBookmark {
    /// Seed used to construct the input stream.
    pub seed: u64,
    /// Zero-based failing input step.
    pub step: u32,
}

#[cfg(test)]
mod tests {
    use super::{CausalChain, DiagnosticCause, MAX_CAUSES};

    /// Confirms cause insertion is bounded and preserves the truncation signal.
    #[test]
    fn chain_caps_at_eight_causes() {
        let mut chain = CausalChain::new();
        for index in 0..MAX_CAUSES {
            assert!(chain.push(DiagnosticCause::Message(index.to_string())));
        }
        assert!(!chain.push(DiagnosticCause::Message("overflow".to_owned())));
        assert_eq!(chain.as_slice().len(), 8);
        assert!(chain.is_truncated());
    }
}
