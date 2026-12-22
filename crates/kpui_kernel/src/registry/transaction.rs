// @author kongweiguang

//! Atomic multi-domain reducer batches and reverse-order checkpoint rollback.

use super::Registry;
use crate::context::{Effect, ReduceError};
use crate::driver::DomainHandle;
use crate::store::StoreState;
use crate::subscription::DomainId;
use crate::tx::{CommittedDomainSnapshot, Tx};
use core::any::Any;
use core::num::NonZeroU64;
use kpui_types::TopicId;
use std::sync::Arc;

#[derive(Debug)]
struct StagedCommand {
    registry_id: NonZeroU64,
    domain_index: u32,
    domain_generation: core::num::NonZeroU32,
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

    /// Runs ordered reducers and restores each touched domain once on any failure.
    pub fn execute_transaction(
        &mut self,
        batch: TxBatch,
    ) -> Result<TransactionOutcome, ReduceError> {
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
        let mut checkpoints: Vec<(usize, Box<dyn Any>)> = Vec::new();

        for command in batch.commands {
            let index = command.domain_index as usize;
            if !checkpoints.iter().any(|(saved, _)| *saved == index) {
                let Some(model) = self.domains[index].model.as_deref() else {
                    self.rollback_checkpoints(checkpoints);
                    return Err(ReduceError::StaleDomain);
                };
                checkpoints.push((index, model.take_checkpoint()));
            }
            let Some(mut model) = self.domains[index].model.take() else {
                self.rollback_checkpoints(checkpoints);
                return Err(ReduceError::StaleDomain);
            };
            tx.begin_invocation(command.domain_index);
            let result = model.reduce_boxed(command.msg, &mut tx);
            self.domains[index].model = Some(model);
            if let Err(error) = result {
                self.rollback_checkpoints(checkpoints);
                return Err(error);
            }
            tx.finish_invocation();
        }

        self.publish_domain_snapshots(&checkpoints);
        self.mark_subscription_changes(&tx);
        let effects = tx.take_effects();
        Ok(TransactionOutcome { tx, effects })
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

    fn publish_domain_snapshots(&mut self, checkpoints: &[(usize, Box<dyn Any>)]) {
        for (index, _) in checkpoints {
            let snapshot = {
                let domain = &mut self.domains[*index];
                if let Some(model) = domain.model.as_deref_mut() {
                    let _ = model.bump_revision();
                    Some(model.committed_snapshot())
                } else {
                    None
                }
            };
            if let Some(snapshot) = snapshot {
                self.domains[*index].committed_arc = snapshot;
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

    fn rollback_checkpoints(&mut self, mut checkpoints: Vec<(usize, Box<dyn Any>)>) {
        while let Some((index, checkpoint)) = checkpoints.pop() {
            if let Some(model) = self.domains[index].model.as_deref_mut() {
                model.rollback_boxed(checkpoint);
            }
        }
    }
}
