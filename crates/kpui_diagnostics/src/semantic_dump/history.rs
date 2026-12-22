// @author kongweiguang

//! Bounded 64-revision semantic history with explicit reset responses.

use kpui_types::Revision;
use std::collections::VecDeque;

use super::{SemanticDiff, SemanticSnapshot};

/// Number of semantic revisions retained for deterministic incremental sync.
pub const MAX_RETAINED_SEMANTIC_REVISIONS: usize = 64;

/// Structured reset response for missing, expired, or future revisions.
#[derive(Clone, Debug, PartialEq)]
pub struct FullResetRequired {
    /// Requested source revision that could not be diffed.
    pub requested_rev: Revision,
    /// Oldest revision still present in the ring.
    pub oldest_retained_rev: Revision,
    /// Current retained revision.
    pub current_rev: Revision,
    /// Full redacted compact semantic snapshot.
    pub full_snapshot: String,
}

/// Recent immutable semantic snapshots in chronological order.
#[derive(Clone, Debug, Default)]
pub struct SemanticHistory {
    snapshots: VecDeque<SemanticSnapshot>,
}

impl SemanticHistory {
    /// Creates an empty history ring.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Retains a redacted snapshot and evicts the oldest revision beyond the fixed history window.
    pub fn push(&mut self, snapshot: SemanticSnapshot) {
        if self
            .snapshots
            .back()
            .is_some_and(|last| snapshot.revision() == last.revision())
        {
            if let Some(last) = self.snapshots.back_mut() {
                *last = snapshot;
            }
            return;
        }
        if self
            .snapshots
            .back()
            .is_some_and(|last| snapshot.revision() < last.revision())
        {
            self.snapshots.clear();
        }
        self.snapshots.push_back(snapshot);
        while self.snapshots.len() > MAX_RETAINED_SEMANTIC_REVISIONS {
            self.snapshots.pop_front();
        }
    }

    /// Returns the newest retained snapshot.
    #[must_use]
    pub fn current(&self) -> Option<&SemanticSnapshot> {
        self.snapshots.back()
    }

    /// Returns the number of retained revisions.
    #[must_use]
    pub fn len(&self) -> usize {
        self.snapshots.len()
    }

    /// Returns whether the history has no snapshots.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.snapshots.is_empty()
    }

    /// Diffs two retained revisions or requests a full reset when either revision is unavailable.
    pub fn diff(
        &self,
        requested_rev: Revision,
        target_rev: Revision,
    ) -> Result<SemanticDiff, FullResetRequired> {
        let Some(current) = self.snapshots.back() else {
            return Err(self.reset(requested_rev));
        };
        let oldest = self
            .snapshots
            .front()
            .map_or(current.revision(), SemanticSnapshot::revision);
        let from = self
            .snapshots
            .iter()
            .find(|item| item.revision() == requested_rev);
        let to = self
            .snapshots
            .iter()
            .find(|item| item.revision() == target_rev);
        let missing_revision = if from.is_none() {
            requested_rev
        } else {
            target_rev
        };
        match (from, to) {
            (Some(from), Some(to)) => Ok(SemanticDiff::between(from, to)),
            _ => Err(FullResetRequired {
                requested_rev: missing_revision,
                oldest_retained_rev: oldest,
                current_rev: current.revision(),
                full_snapshot: current.to_compact_string(),
            }),
        }
    }

    /// Diffs a retained source revision to the current snapshot.
    pub fn diff_to_current(
        &self,
        requested_rev: Revision,
    ) -> Result<SemanticDiff, FullResetRequired> {
        let target = self
            .current()
            .map_or(Revision::ZERO, SemanticSnapshot::revision);
        self.diff(requested_rev, target)
    }

    fn reset(&self, requested_rev: Revision) -> FullResetRequired {
        let current = self.current();
        FullResetRequired {
            requested_rev,
            oldest_retained_rev: self
                .snapshots
                .front()
                .map_or(Revision::ZERO, SemanticSnapshot::revision),
            current_rev: current.map_or(Revision::ZERO, SemanticSnapshot::revision),
            full_snapshot: current.map_or_else(String::new, SemanticSnapshot::to_compact_string),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{MAX_RETAINED_SEMANTIC_REVISIONS, SemanticHistory};
    use crate::semantic_dump::{SemanticNode, SemanticRole, SemanticSnapshot};
    use kpui_types::{NodeId, Rect, Revision};

    fn snapshot(revision: u64, nodes: Vec<SemanticNode>) -> SemanticSnapshot {
        SemanticSnapshot::new(Revision(revision), nodes)
    }

    fn node(id: u32, parent: u32, index: u32, path: &str) -> SemanticNode {
        SemanticNode::new(
            NodeId::from_raw((1_u64 << 32) | u64::from(id)),
            if parent == 0 {
                NodeId::INVALID
            } else {
                NodeId::from_raw((1_u64 << 32) | u64::from(parent))
            },
            index,
            SemanticRole::Button,
            path,
            Rect::from_xywh(0.0, 0.0, 20.0, 20.0),
        )
    }

    /// Checks delta categories and reset behavior for overflow and future requests.
    #[test]
    fn history_diff_categories_overflow_and_future_revision_reset() {
        let mut history = SemanticHistory::new();
        history.push(snapshot(
            1,
            vec![node(1, 0, 0, "root/old"), node(2, 1, 0, "root/remove")],
        ));
        history.push(snapshot(
            2,
            vec![node(1, 0, 0, "root/new"), node(3, 1, 0, "root/add")],
        ));
        history.push(snapshot(
            3,
            vec![node(1, 0, 1, "root/new"), node(3, 1, 0, "root/add")],
        ));
        let diff = history
            .diff(Revision(1), Revision(3))
            .expect("retained snapshots must diff");
        let text = diff.to_compact_string();
        assert!(text.contains("@1->3"));
        assert!(
            text.contains("+ #")
                && text.contains("~ #")
                && text.contains("^ #")
                && text.contains("- #")
        );

        for requested in [Revision(0), Revision(4)] {
            let reset = history
                .diff_to_current(requested)
                .expect_err("missing and future revisions require reset");
            assert_eq!(reset.requested_rev, requested);
            assert_eq!(reset.current_rev, Revision(3));
            assert!(reset.full_snapshot.starts_with("@3"));
        }

        let future_target = history
            .diff(Revision(1), Revision(4))
            .expect_err("future target requires a reset");
        assert_eq!(future_target.requested_rev, Revision(4));

        for revision in 4..=80 {
            history.push(snapshot(revision, vec![node(1, 0, 0, "root")]));
        }
        assert_eq!(history.len(), MAX_RETAINED_SEMANTIC_REVISIONS);
        let expired = history
            .diff_to_current(Revision(3))
            .expect_err("expired revisions require reset");
        assert_eq!(expired.oldest_retained_rev, Revision(17));
    }
}
