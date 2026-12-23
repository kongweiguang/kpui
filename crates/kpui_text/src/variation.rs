// @author kongweiguang

//! Exact interning for normalized variable-font axis coordinates.

use crate::TextError;
use core::num::NonZeroU64;
use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};

static NEXT_VARIATION_NAMESPACE: AtomicU64 = AtomicU64::new(1);

/// Interned identity namespaced to the registry that canonicalized its axis coordinates.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct VariationInstanceId {
    namespace: u64,
    value: u64,
}

impl VariationInstanceId {
    /// Empty variation instance used by static fonts and compatibility callers.
    pub const NONE: Self = Self {
        namespace: 0,
        value: 0,
    };

    /// Returns the namespace assigned to the variation registry.
    #[must_use]
    pub const fn namespace(self) -> u64 {
        self.namespace
    }

    /// Returns the monotonic value within its registry namespace.
    #[must_use]
    pub const fn value(self) -> u64 {
        self.value
    }

    /// Returns whether this ID contains a non-empty axis instance.
    #[must_use]
    pub const fn is_empty(self) -> bool {
        self.value == 0
    }
}

/// OpenType axis tag and normalized coordinate in the inclusive range `[-1, 1]`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct VariationAxisCoordinate {
    tag: u32,
    value: f32,
}

impl VariationAxisCoordinate {
    /// Creates one tagged normalized axis coordinate.
    #[must_use]
    pub const fn new(tag: u32, value: f32) -> Self {
        Self { tag, value }
    }

    /// Returns the big-endian OpenType axis tag.
    #[must_use]
    pub const fn tag(self) -> u32 {
        self.tag
    }

    /// Returns the normalized coordinate.
    #[must_use]
    pub const fn value(self) -> f32 {
        self.value
    }
}

#[derive(Debug)]
struct VariationState {
    next: Option<NonZeroU64>,
    by_coordinates: HashMap<Vec<(u32, u32)>, VariationInstanceId>,
    by_id: HashMap<VariationInstanceId, Vec<(u32, u32)>>,
}

#[derive(Debug)]
struct VariationInner {
    namespace: u64,
    state: Mutex<VariationState>,
}

/// Thread-safe axis interner using full normalized-coordinate equality after hashing.
#[derive(Clone, Debug)]
pub struct VariationInstanceRegistry {
    inner: Arc<VariationInner>,
}

impl Default for VariationInstanceRegistry {
    /// Creates an empty variation namespace.
    fn default() -> Self {
        let namespace = NEXT_VARIATION_NAMESPACE
            .fetch_update(Ordering::Relaxed, Ordering::Relaxed, |current| {
                current.checked_add(1)
            })
            .unwrap_or(u64::MAX);
        Self {
            inner: Arc::new(VariationInner {
                namespace,
                state: Mutex::new(VariationState {
                    next: NonZeroU64::new(1),
                    by_coordinates: HashMap::new(),
                    by_id: HashMap::new(),
                }),
            }),
        }
    }
}

impl VariationInstanceRegistry {
    /// Interns sorted axes after finite-range validation and signed-zero normalization.
    pub fn intern(
        &self,
        coordinates: &[VariationAxisCoordinate],
    ) -> Result<VariationInstanceId, TextError> {
        if coordinates.is_empty() {
            return Ok(VariationInstanceId::NONE);
        }
        let mut canonical = Vec::with_capacity(coordinates.len());
        for coordinate in coordinates {
            if !coordinate.value.is_finite() || !(-1.0..=1.0).contains(&coordinate.value) {
                return Err(TextError::InvalidVariation);
            }
            let value = if coordinate.value == 0.0 {
                0.0f32
            } else {
                coordinate.value
            };
            canonical.push((coordinate.tag, value.to_bits()));
        }
        canonical.sort_unstable_by_key(|axis| axis.0);
        if canonical.windows(2).any(|pair| pair[0].0 == pair[1].0) {
            return Err(TextError::InvalidVariation);
        }
        let mut state = self.lock_state();
        if let Some(id) = state.by_coordinates.get(&canonical) {
            return Ok(*id);
        }
        let Some(value) = state.next else {
            return Err(TextError::BudgetExhausted);
        };
        let id = VariationInstanceId {
            namespace: self.inner.namespace,
            value: value.get(),
        };
        state.next = value.get().checked_add(1).and_then(NonZeroU64::new);
        state.by_coordinates.insert(canonical.clone(), id);
        state.by_id.insert(id, canonical);
        Ok(id)
    }

    /// Returns the canonical coordinate record for an ID in this registry.
    #[must_use]
    pub fn coordinates(&self, id: VariationInstanceId) -> Option<Vec<VariationAxisCoordinate>> {
        if id.is_empty() {
            return Some(Vec::new());
        }
        if id.namespace != self.inner.namespace {
            return None;
        }
        self.lock_state().by_id.get(&id).map(|axes| {
            axes.iter()
                .map(|(tag, bits)| VariationAxisCoordinate {
                    tag: *tag,
                    value: f32::from_bits(*bits),
                })
                .collect()
        })
    }

    /// Returns the unique namespace for this registry instance.
    #[must_use]
    pub fn namespace(&self) -> u64 {
        self.inner.namespace
    }

    fn lock_state(&self) -> MutexGuard<'_, VariationState> {
        self.inner
            .state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }
}

/// Returns the process-wide variation interner used by shaping backends.
pub fn global_variation_registry() -> &'static VariationInstanceRegistry {
    static REGISTRY: std::sync::OnceLock<VariationInstanceRegistry> = std::sync::OnceLock::new();
    REGISTRY.get_or_init(VariationInstanceRegistry::default)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Confirms structurally distinct axis values receive different interned identities.
    #[test]
    fn distinct_normalized_axis_coordinates_do_not_alias() {
        let registry = VariationInstanceRegistry::default();
        let regular = registry
            .intern(&[VariationAxisCoordinate::new(
                u32::from_be_bytes(*b"wght"),
                0.0,
            )])
            .unwrap();
        let bold = registry
            .intern(&[VariationAxisCoordinate::new(
                u32::from_be_bytes(*b"wght"),
                0.75,
            )])
            .unwrap();
        assert_ne!(regular, bold);
        assert_eq!(
            registry
                .intern(&[VariationAxisCoordinate::new(
                    u32::from_be_bytes(*b"wght"),
                    -0.0,
                )])
                .unwrap(),
            regular
        );
        assert!(registry.coordinates(bold).is_some());
    }
}
