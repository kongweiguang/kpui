// @author kongweiguang

//! Deterministic semantic add, update, move, and delete deltas by persistent `NodeId`.

use std::collections::HashMap;

use super::redact::SemanticNode;
use kpui_types::Revision;

/// One row-level semantic delta operation.
#[derive(Clone, Debug, PartialEq)]
pub enum SemanticChange {
    /// Node did not exist in the previous snapshot.
    Add(SemanticNode),
    /// Non-positional semantic fields changed.
    Update {
        node: SemanticNode,
        fields: Vec<&'static str>,
    },
    /// Persistent node moved to a different parent or sibling index.
    Move {
        id: kpui_types::NodeId,
        parent: kpui_types::NodeId,
        index: u32,
    },
    /// Node no longer exists in the target snapshot.
    Delete { id: kpui_types::NodeId },
}

/// Incremental diff between two redacted semantic snapshots.
#[derive(Clone, Debug, PartialEq)]
pub struct SemanticDiff {
    from: Revision,
    to: Revision,
    changes: Vec<SemanticChange>,
}

impl SemanticDiff {
    /// Computes a deterministic ordered diff keyed by persistent generational node identity.
    #[must_use]
    pub fn between(from: &super::SemanticSnapshot, to: &super::SemanticSnapshot) -> Self {
        let previous_by_id: HashMap<_, _> =
            from.nodes().iter().map(|node| (node.id(), node)).collect();
        let target_ids: HashMap<_, _> = to.nodes().iter().map(|node| (node.id(), ())).collect();
        let mut adds = Vec::new();
        let mut updates = Vec::new();
        let mut moves = Vec::new();
        let mut deletes = Vec::new();
        for target in to.nodes() {
            let Some(previous) = previous_by_id.get(&target.id()).copied() else {
                adds.push(SemanticChange::Add(target.clone()));
                continue;
            };
            if previous.parent() != target.parent() || previous.index() != target.index() {
                moves.push(SemanticChange::Move {
                    id: target.id(),
                    parent: target.parent(),
                    index: target.index(),
                });
            }
            let changed = changed_fields(previous, target);
            if !changed.is_empty() {
                updates.push(SemanticChange::Update {
                    node: target.clone(),
                    fields: changed,
                });
            }
        }
        for previous in from.nodes() {
            if !target_ids.contains_key(&previous.id()) {
                deletes.push(SemanticChange::Delete { id: previous.id() });
            }
        }
        let changes = adds
            .into_iter()
            .chain(updates)
            .chain(moves)
            .chain(deletes)
            .collect();
        Self {
            from: from.revision(),
            to: to.revision(),
            changes,
        }
    }

    /// Returns the starting revision.
    #[must_use]
    pub const fn from_revision(&self) -> Revision {
        self.from
    }

    /// Returns the target revision.
    #[must_use]
    pub const fn to_revision(&self) -> Revision {
        self.to
    }

    /// Returns changes in `+`, `~`, `^`, `-` category order.
    #[must_use]
    pub fn changes(&self) -> &[SemanticChange] {
        &self.changes
    }

    /// Encodes the deterministic `@rev_a->rev_b` line format.
    #[must_use]
    pub fn to_compact_string(&self) -> String {
        let mut output = format!("@{}->{}", self.from.0, self.to.0);
        for change in &self.changes {
            match change {
                SemanticChange::Add(node) => output.push_str(&format!(
                    "\n+ #{} {} {:?}",
                    node.id().raw(),
                    node.role().as_str(),
                    node.path()
                )),
                SemanticChange::Update { node, fields } => {
                    output.push_str(&format!("\n~ #{} {}", node.id().raw(), fields.join(",")));
                }
                SemanticChange::Move { id, parent, index } => output.push_str(&format!(
                    "\n^ #{} parent=#{} index={index}",
                    id.raw(),
                    parent.raw()
                )),
                SemanticChange::Delete { id } => output.push_str(&format!("\n- #{}", id.raw())),
            }
        }
        output
    }
}

fn changed_fields(before: &SemanticNode, after: &SemanticNode) -> Vec<&'static str> {
    let mut fields = Vec::new();
    if before.role() != after.role() {
        fields.push("role");
    }
    if before.path() != after.path() {
        fields.push("path");
    }
    if before.rect() != after.rect() {
        fields.push("rect");
    }
    if before.label() != after.label() {
        fields.push("label");
    }
    if before.text() != after.text() {
        fields.push("text");
    }
    if before.value() != after.value() {
        fields.push("value");
    }
    fields
}
