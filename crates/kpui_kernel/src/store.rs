// @author kongweiguang

//! Explicit state checkpoints used by domain and component transactions.

/// State contract for independent transaction snapshots, rollback, and deterministic reconstruction.
pub trait StoreState: Sized + 'static {
    /// Snapshot type retained until the surrounding transaction commits or rolls back.
    type Checkpoint: Clone + 'static;

    /// Captures the state required to restore or reconstruct this value.
    fn checkpoint(&self) -> Self::Checkpoint;

    /// Restores this value from a previously captured checkpoint.
    fn rollback(&mut self, checkpoint: Self::Checkpoint);

    /// Builds a separate state value from an immutable checkpoint.
    fn reconstruct(checkpoint: &Self::Checkpoint) -> Self;
}

/// Opt-in snapshot contract for ordinary cloned value state.
#[repr(transparent)]
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ValueState<T: Clone + 'static>(pub T);

impl<T: Clone + 'static> StoreState for ValueState<T> {
    type Checkpoint = T;

    fn checkpoint(&self) -> Self::Checkpoint {
        self.0.clone()
    }

    fn rollback(&mut self, checkpoint: Self::Checkpoint) {
        self.0 = checkpoint;
    }

    fn reconstruct(checkpoint: &Self::Checkpoint) -> Self {
        Self(checkpoint.clone())
    }
}
