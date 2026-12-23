// @author kongweiguang

//! Fallible copies performed under an already acquired allocation reservation.

/// Copies a slice after its caller has reserved the destination capacity.
pub(super) fn copy_reserved<T: Copy>(source: &[T]) -> Result<Vec<T>, crate::TextError> {
    let mut copy = Vec::new();
    copy.try_reserve_exact(source.len())
        .map_err(|_| crate::TextError::BudgetExhausted)?;
    copy.extend_from_slice(source);
    Ok(copy)
}
