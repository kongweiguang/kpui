// @author kongweiguang

//! Bounded ownership journal shared by logical scope and domain transactions.

use crate::context::Effect;
use core::any::Any;
use core::mem::{size_of, size_of_val};
use kpui_types::{NodeId, ScopeId};

/// Default upper bound for retained candidates, checkpoints, and effects in one logical commit.
pub const MAX_TRANSACTION_JOURNAL_BYTES: usize = 64 * 1024 * 1024;

/// Identity of an owner whose state checkpoint is held until transaction publication.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum JournalOwner {
    /// Domain state checkpoint indexed by the registry's generational domain slot.
    Domain { index: u32, generation: u32 },
    /// Component state checkpoint tied to its live node identity.
    Component { scope: ScopeId, node: NodeId },
}

/// One scope's candidate or unchanged committed-chunk reference in the journal.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ScopeJournalEntry {
    scope: ScopeId,
    committed_generation: u32,
    candidate_bytes: usize,
    reused_committed_chunk: bool,
}

impl ScopeJournalEntry {
    /// Returns the scope represented by this journal entry.
    #[must_use]
    pub const fn scope(self) -> ScopeId {
        self.scope
    }

    /// Returns the committed generation observed before candidate validation.
    #[must_use]
    pub const fn committed_generation(self) -> u32 {
        self.committed_generation
    }

    /// Returns bytes admitted for candidate and rollback ownership.
    #[must_use]
    pub const fn candidate_bytes(self) -> usize {
        self.candidate_bytes
    }

    /// Reports whether this entry reuses the unchanged committed chunk.
    #[must_use]
    pub const fn reused_committed_chunk(self) -> bool {
        self.reused_committed_chunk
    }
}

struct CheckpointEntry {
    owner: JournalOwner,
    state: Box<dyn Any>,
    accounted_bytes: usize,
}

/// Quota failure raised before a journal entry can be admitted.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct JournalBudgetExhausted {
    /// Current journal usage before the rejected reservation.
    pub used_bytes: usize,
    /// Requested reservation that did not fit.
    pub requested_bytes: usize,
    /// Configured hard capacity.
    pub budget_bytes: usize,
}

/// Bounded transaction ownership log for scope candidates, state checkpoints, and effects.
pub struct TransactionJournal {
    budget_bytes: usize,
    used_bytes: usize,
    scope_inline: Option<ScopeJournalEntry>,
    scopes: Vec<ScopeJournalEntry>,
    checkpoints: Vec<CheckpointEntry>,
    effects: Vec<Effect>,
}

impl core::fmt::Debug for TransactionJournal {
    fn fmt(&self, formatter: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        formatter
            .debug_struct("TransactionJournal")
            .field("budget_bytes", &self.budget_bytes)
            .field("used_bytes", &self.used_bytes)
            .field("scope_entries", &self.scope_count())
            .field("checkpoint_entries", &self.checkpoints.len())
            .field("staged_effects", &self.effects.len())
            .finish()
    }
}

impl Default for TransactionJournal {
    fn default() -> Self {
        Self::new()
    }
}

impl TransactionJournal {
    /// Creates an empty journal with the framework's fixed bounded transaction quota.
    #[must_use]
    pub const fn new() -> Self {
        Self::with_budget(MAX_TRANSACTION_JOURNAL_BYTES)
    }

    /// Creates an empty journal with a caller supplied hard quota for deterministic admission.
    #[must_use]
    pub const fn with_budget(budget_bytes: usize) -> Self {
        Self {
            budget_bytes,
            used_bytes: 0,
            scope_inline: None,
            scopes: Vec::new(),
            checkpoints: Vec::new(),
            effects: Vec::new(),
        }
    }

    /// Returns the configured transaction budget.
    #[must_use]
    pub const fn budget_bytes(&self) -> usize {
        self.budget_bytes
    }

    /// Returns the current admitted byte count.
    #[must_use]
    pub const fn used_bytes(&self) -> usize {
        self.used_bytes
    }

    /// Returns scope records in their original candidate order.
    #[must_use]
    pub fn scope_entries(&self) -> &[ScopeJournalEntry] {
        if self.scopes.is_empty() {
            self.scope_inline.as_slice()
        } else {
            &self.scopes
        }
    }

    /// Records an unchanged committed chunk reference without copying its contents.
    pub fn record_reused_scope(
        &mut self,
        scope: ScopeId,
        committed_generation: u32,
    ) -> Result<(), JournalBudgetExhausted> {
        let accounted_bytes = size_of::<ScopeJournalEntry>();
        self.reserve(accounted_bytes)?;
        self.push_scope(ScopeJournalEntry {
            scope,
            committed_generation,
            candidate_bytes: 0,
            reused_committed_chunk: true,
        });
        Ok(())
    }

    /// Records a candidate chunk and the bytes held for validation and rollback.
    pub fn record_candidate_scope(
        &mut self,
        scope: ScopeId,
        committed_generation: u32,
        candidate_bytes: usize,
    ) -> Result<(), JournalBudgetExhausted> {
        let accounted_bytes = size_of::<ScopeJournalEntry>()
            .checked_add(candidate_bytes)
            .ok_or_else(|| self.budget_error(usize::MAX))?;
        self.reserve(accounted_bytes)?;
        self.push_scope(ScopeJournalEntry {
            scope,
            committed_generation,
            candidate_bytes,
            reused_committed_chunk: false,
        });
        Ok(())
    }

    /// Stores one domain or component checkpoint before the associated mutable callback runs.
    pub fn record_checkpoint(
        &mut self,
        owner: JournalOwner,
        state: Box<dyn Any>,
    ) -> Result<(), JournalBudgetExhausted> {
        let accounted_bytes = size_of::<JournalOwner>()
            .checked_add(size_of_val(state.as_ref()))
            .ok_or_else(|| self.budget_error(usize::MAX))?;
        self.reserve(accounted_bytes)?;
        self.checkpoints.push(CheckpointEntry {
            owner,
            state,
            accounted_bytes,
        });
        Ok(())
    }

    /// Stages reducer effects until the authoritative logical commit succeeds.
    pub fn stage_effects(&mut self, effects: &[Effect]) -> Result<(), JournalBudgetExhausted> {
        let accounted_bytes = effects
            .len()
            .checked_mul(size_of::<Effect>())
            .ok_or_else(|| self.budget_error(usize::MAX))?;
        self.reserve(accounted_bytes)?;
        self.effects.extend_from_slice(effects);
        Ok(())
    }

    /// Reports whether a domain checkpoint is already held for this transaction.
    pub(crate) fn has_domain_checkpoint(&self, index: u32) -> bool {
        self.checkpoints.iter().any(|checkpoint| {
            matches!(checkpoint.owner, JournalOwner::Domain { index: saved, .. } if saved == index)
        })
    }

    /// Removes and returns domain checkpoints in their original order for rollback or commit.
    pub(crate) fn take_domain_checkpoints(&mut self) -> Vec<(JournalOwner, Box<dyn Any>)> {
        let mut taken = Vec::new();
        let mut retained = Vec::with_capacity(self.checkpoints.len());
        for checkpoint in self.checkpoints.drain(..) {
            if matches!(checkpoint.owner, JournalOwner::Domain { .. }) {
                self.used_bytes = self.used_bytes.saturating_sub(checkpoint.accounted_bytes);
                taken.push((checkpoint.owner, checkpoint.state));
            } else {
                retained.push(checkpoint);
            }
        }
        self.checkpoints = retained;
        taken
    }

    /// Returns staged effects once and empties their journal ownership.
    pub fn take_effects(&mut self) -> Vec<Effect> {
        let count = self.effects.len();
        self.used_bytes = self
            .used_bytes
            .saturating_sub(count.saturating_mul(size_of::<Effect>()));
        core::mem::take(&mut self.effects)
    }

    /// Marks the current journal lengths before a nested scope batch appends ownership records.
    pub(crate) fn mark(&self) -> JournalMark {
        JournalMark {
            used_bytes: self.used_bytes,
            scope_inline: self.scope_inline,
            scopes_len: self.scopes.len(),
            checkpoints_len: self.checkpoints.len(),
            effects_len: self.effects.len(),
        }
    }

    /// Truncates only ownership added after a failed nested batch.
    pub(crate) fn rollback_to(&mut self, mark: JournalMark) {
        self.scope_inline = mark.scope_inline;
        self.scopes.truncate(mark.scopes_len);
        self.checkpoints.truncate(mark.checkpoints_len);
        self.effects.truncate(mark.effects_len);
        self.used_bytes = mark.used_bytes;
    }

    /// Returns staged effects before commit or rollback consumes their ownership.
    #[must_use]
    pub fn staged_effects(&self) -> &[Effect] {
        &self.effects
    }

    /// Returns the number of retained scope records without allocating.
    fn scope_count(&self) -> usize {
        if self.scopes.is_empty() {
            usize::from(self.scope_inline.is_some())
        } else {
            self.scopes.len()
        }
    }

    /// Keeps the common single-scope journal record inline and promotes only multi-scope batches.
    fn push_scope(&mut self, entry: ScopeJournalEntry) {
        if let Some(first) = self.scope_inline.take() {
            self.scopes.push(first);
            self.scopes.push(entry);
        } else if self.scopes.is_empty() {
            self.scope_inline = Some(entry);
        } else {
            self.scopes.push(entry);
        }
    }

    fn reserve(&mut self, bytes: usize) -> Result<(), JournalBudgetExhausted> {
        let Some(next) = self.used_bytes.checked_add(bytes) else {
            return Err(self.budget_error(bytes));
        };
        if next > self.budget_bytes {
            return Err(self.budget_error(bytes));
        }
        self.used_bytes = next;
        Ok(())
    }

    fn budget_error(&self, requested_bytes: usize) -> JournalBudgetExhausted {
        JournalBudgetExhausted {
            used_bytes: self.used_bytes,
            requested_bytes,
            budget_bytes: self.budget_bytes,
        }
    }
}

pub(crate) struct JournalMark {
    used_bytes: usize,
    scope_inline: Option<ScopeJournalEntry>,
    scopes_len: usize,
    checkpoints_len: usize,
    effects_len: usize,
}
