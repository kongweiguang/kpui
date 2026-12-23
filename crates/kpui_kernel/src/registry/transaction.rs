// @author kongweiguang

//! Atomic multi-domain reducer batches and reverse-order checkpoint rollback.

use super::{ActionDispatchError, Registry};
use crate::context::{Effect, ReduceError};
use crate::driver::DomainHandle;
use crate::reconcile::Kernel;
use crate::store::StoreState;
use crate::subscription::DomainId;
use crate::transaction_journal::{JournalOwner, TransactionJournal};
use crate::tx::{CommittedDomainSnapshot, Tx};
use core::any::Any;
use core::num::{NonZeroU32, NonZeroU64};
use kpui_types::{ScopeId, TopicId};
use std::sync::Arc;

#[derive(Debug)]
struct StagedCommand {
    registry_id: NonZeroU64,
    domain_index: u32,
    domain_generation: NonZeroU32,
    msg: Box<dyn Any>,
}

/// Ordered commands executed as one atomic multi-domain transaction.
#[derive(Debug, Default)]
pub struct TxBatch {
    commands: Vec<StagedCommand>,
}

impl TxBatch {
    /// Creates an empty transaction batch.
    #[must_use]
    pub const fn new() -> Self {
        Self {
            commands: Vec::new(),
        }
    }

    /// Appends a typed message for one domain.
    pub fn push<S: StoreState, M: 'static>(&mut self, domain: DomainHandle<S, M>, msg: M) {
        self.commands.push(StagedCommand {
            registry_id: domain.registry_id,
            domain_index: domain.index,
            domain_generation: domain.generation,
            msg: Box::new(msg),
        });
    }

    /// Appends an already decoded message after its route and domain generations were checked.
    fn push_erased(
        &mut self,
        registry_id: NonZeroU64,
        domain_index: u32,
        domain_generation: NonZeroU32,
        msg: Box<dyn Any>,
    ) {
        self.commands.push(StagedCommand {
            registry_id,
            domain_index,
            domain_generation,
            msg,
        });
    }

    /// Returns the number of staged messages.
    #[must_use]
    pub fn len(&self) -> usize {
        self.commands.len()
    }

    /// Reports whether the batch contains no messages.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.commands.is_empty()
    }
}

/// Effects and invalidation data from one successful transaction.
#[derive(Debug)]
pub struct TransactionOutcome {
    tx: Tx,
    effects: Vec<Effect>,
}

impl TransactionOutcome {
    /// Returns committed effects in their original enqueue order.
    #[must_use]
    pub fn effects(&self) -> &[Effect] {
        &self.effects
    }

    /// Replaces the returned effect list after a committed runtime frame drains its delivery queue.
    pub fn with_effects(mut self, effects: Vec<Effect>) -> Self {
        self.effects = effects;
        self
    }

    /// Reports whether a topic subscriber is invalidated by this commit.
    #[must_use]
    pub fn invalidates_subscription(&self, domain_index: u32, sub_topic: TopicId) -> bool {
        self.tx.invalidates_subscription(domain_index, sub_topic)
    }

    /// Reports whether one domain had a successful unannotated reducer invocation.
    #[must_use]
    pub fn has_unannotated_mutation(&self, domain_index: u32) -> bool {
        self.tx.has_unannotated_mutation(domain_index)
    }

    /// Returns the precise declared topic list for one domain.
    #[must_use]
    pub fn topics_for_domain(&self, domain_index: u32) -> &[TopicId] {
        self.tx.topics_for_domain(domain_index)
    }
}

/// Reducer state and effects held until all logical scope candidates pass validation.
pub struct PendingTransaction {
    registry_id: NonZeroU64,
    tx: Tx,
    journal: TransactionJournal,
}

impl core::fmt::Debug for PendingTransaction {
    fn fmt(&self, formatter: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        formatter
            .debug_struct("PendingTransaction")
            .field("registry_id", &self.registry_id)
            .field("journal", &self.journal)
            .finish_non_exhaustive()
    }
}

impl PendingTransaction {
    /// Returns the shared bounded journal for additional candidate scope records.
    pub fn journal_mut(&mut self) -> &mut TransactionJournal {
        &mut self.journal
    }
}

impl Registry {
    /// Executes one typed message as an atomic transaction.
    pub fn dispatch<S: StoreState, M: 'static>(
        &mut self,
        domain: DomainHandle<S, M>,
        msg: M,
    ) -> Result<TransactionOutcome, ReduceError> {
        let mut batch = TxBatch::new();
        batch.push(domain, msg);
        self.execute_transaction(batch)
    }

    /// Dispatches one committed slot binding and publishes its reducer transaction immediately.
    pub fn dispatch_committed_slot(
        &mut self,
        kernel: &Kernel,
        scope: ScopeId,
        slot_index: usize,
        binding_index: usize,
    ) -> Result<TransactionOutcome, ActionDispatchError> {
        let pending = self.prepare_committed_slot(kernel, scope, slot_index, binding_index)?;
        self.commit_transaction(pending)
            .map_err(ActionDispatchError::Reduce)
    }

    /// Prepares one committed slot binding while retaining its rollback checkpoints.
    pub fn prepare_committed_slot(
        &mut self,
        kernel: &Kernel,
        scope: ScopeId,
        slot_index: usize,
        binding_index: usize,
    ) -> Result<PendingTransaction, ActionDispatchError> {
        let slots = kernel
            .committed_scope_slots(scope)
            .ok_or(ActionDispatchError::StaleScope)?;
        if slots.get(slot_index).is_none() {
            return Err(ActionDispatchError::InvalidSlot);
        }
        let (scope_registry, route_id, raw_payload) = kernel
            .committed_action_binding(scope, slot_index, binding_index)
            .ok_or(ActionDispatchError::MissingBinding)?;
        if scope_registry != Some(self.registry_id) {
            return Err(ActionDispatchError::ForeignRegistry);
        }

        let (domain_index, domain_generation, message) = {
            let route = self
                .routes
                .get(route_id)
                .ok_or(ActionDispatchError::StaleRoute)?;
            let domain = self
                .domains
                .get(route.target_domain as usize)
                .ok_or(ActionDispatchError::StaleRoute)?;
            if domain.generation != route.target_generation
                || domain.msg_type != route.target_message_type
            {
                return Err(ActionDispatchError::StaleRoute);
            }
            let message = (route.decode)(route.decoder.as_ref(), raw_payload)
                .ok_or(ActionDispatchError::InvalidPayload)?;
            (route.target_domain, route.target_generation, message)
        };

        let mut batch = TxBatch::new();
        batch.push_erased(self.registry_id, domain_index, domain_generation, message);
        self.prepare_transaction(batch)
            .map_err(ActionDispatchError::Reduce)
    }

    /// Executes a reducer batch and commits it immediately when no scope transaction follows.
    pub fn execute_transaction(
        &mut self,
        batch: TxBatch,
    ) -> Result<TransactionOutcome, ReduceError> {
        let pending = self.prepare_transaction(batch)?;
        self.commit_transaction(pending)
    }

    /// Runs reducers while retaining checkpoints and effects for a later cross-scope commit.
    pub fn prepare_transaction(
        &mut self,
        batch: TxBatch,
    ) -> Result<PendingTransaction, ReduceError> {
        self.validate_batch(&batch)?;
        let snapshots = self
            .domains
            .iter()
            .map(|domain| CommittedDomainSnapshot {
                generation: domain.generation,
                msg_type: domain.msg_type,
                snapshot: Arc::clone(&domain.committed_arc),
            })
            .collect();
        let mut tx = Tx::with_committed_snapshots(self.registry_id, snapshots);
        let mut journal = TransactionJournal::new();

        for command in batch.commands {
            let index = command.domain_index as usize;
            if !journal.has_domain_checkpoint(command.domain_index) {
                let Some(model) = self.domains[index].model.as_deref() else {
                    self.rollback_checkpoints(journal.take_domain_checkpoints());
                    return Err(ReduceError::StaleDomain);
                };
                let checkpoint = model.take_checkpoint();
                let owner = JournalOwner::Domain {
                    index: command.domain_index,
                    generation: command.domain_generation.get(),
                };
                if journal.record_checkpoint(owner, checkpoint).is_err() {
                    self.rollback_checkpoints(journal.take_domain_checkpoints());
                    return Err(ReduceError::JournalBudgetExhausted);
                }
            }
            let Some(mut model) = self.domains[index].model.take() else {
                self.rollback_checkpoints(journal.take_domain_checkpoints());
                return Err(ReduceError::StaleDomain);
            };
            tx.begin_invocation(command.domain_index);
            let result = model.reduce_boxed(command.msg, &mut tx);
            self.domains[index].model = Some(model);
            if let Err(error) = result {
                self.rollback_checkpoints(journal.take_domain_checkpoints());
                return Err(error);
            }
            tx.finish_invocation();
        }

        let effects = tx.take_effects();
        if journal.stage_effects(&effects).is_err() {
            self.rollback_checkpoints(journal.take_domain_checkpoints());
            return Err(ReduceError::JournalBudgetExhausted);
        }
        Ok(PendingTransaction {
            registry_id: self.registry_id,
            tx,
            journal,
        })
    }

    /// Publishes a prepared transaction after the associated scope candidates commit.
    pub fn commit_transaction(
        &mut self,
        mut pending: PendingTransaction,
    ) -> Result<TransactionOutcome, ReduceError> {
        if pending.registry_id != self.registry_id {
            self.rollback_transaction(pending);
            return Err(ReduceError::ForeignRegistry);
        }
        let checkpoints = pending.journal.take_domain_checkpoints();
        self.publish_domain_snapshots(&checkpoints);
        self.mark_subscription_changes(&pending.tx);
        let effects = pending.journal.take_effects();
        Ok(TransactionOutcome {
            tx: pending.tx,
            effects,
        })
    }

    /// Restores every prepared domain checkpoint and drops staged effects.
    pub fn rollback_transaction(&mut self, mut pending: PendingTransaction) {
        let checkpoints = pending.journal.take_domain_checkpoints();
        self.rollback_checkpoints(checkpoints);
    }

    fn validate_batch(&self, batch: &TxBatch) -> Result<(), ReduceError> {
        for command in &batch.commands {
            if command.registry_id != self.registry_id {
                return Err(ReduceError::ForeignRegistry);
            }
            let entry = self
                .domains
                .get(command.domain_index as usize)
                .ok_or(ReduceError::StaleDomain)?;
            if entry.generation != command.domain_generation {
                return Err(ReduceError::StaleDomain);
            }
        }
        Ok(())
    }

    fn publish_domain_snapshots(&mut self, checkpoints: &[(JournalOwner, Box<dyn Any>)]) {
        for (owner, _) in checkpoints {
            let JournalOwner::Domain { index, .. } = owner else {
                continue;
            };
            let index = *index as usize;
            let snapshot = {
                let domain = &mut self.domains[index];
                if let Some(model) = domain.model.as_deref_mut() {
                    let _ = model.bump_revision();
                    Some(model.committed_snapshot())
                } else {
                    None
                }
            };
            if let Some(snapshot) = snapshot {
                self.domains[index].committed_arc = snapshot;
            }
        }
    }

    fn mark_subscription_changes(&mut self, tx: &Tx) {
        for index in 0..self.domains.len() {
            let Ok(domain_index) = u32::try_from(index) else {
                continue;
            };
            let topics = tx.topics_for_domain(domain_index);
            let unannotated = tx.has_unannotated_mutation(domain_index);
            if unannotated || !topics.is_empty() {
                let generation = self.domains[index].generation;
                self.subscriptions.mark_changes(
                    DomainId::new(domain_index, generation),
                    topics,
                    unannotated,
                );
            }
        }
    }

    fn rollback_checkpoints(&mut self, mut checkpoints: Vec<(JournalOwner, Box<dyn Any>)>) {
        while let Some((owner, checkpoint)) = checkpoints.pop() {
            let JournalOwner::Domain { index, .. } = owner else {
                continue;
            };
            if let Some(model) = self.domains[index as usize].model.as_deref_mut() {
                model.rollback_boxed(checkpoint);
            }
        }
    }
}
