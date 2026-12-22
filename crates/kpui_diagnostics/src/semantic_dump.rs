// @author kongweiguang

//! Redacted compact semantic snapshots and deterministic revision diffs.

mod diff;
mod history;
mod redact;

pub use diff::{SemanticChange, SemanticDiff};
pub use history::{FullResetRequired, MAX_RETAINED_SEMANTIC_REVISIONS, SemanticHistory};
pub use redact::{SemanticFlags, SemanticNode, SemanticRole, SemanticSnapshot};
