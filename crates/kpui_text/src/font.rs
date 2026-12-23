// @author kongweiguang

//! Stable identities and immutable owners for rasterizable font resources.

use core::fmt;
use std::any::Any;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

static NEXT_FONT_RESOURCE_ID: AtomicU64 = AtomicU64::new(1);

/// Process-stable identity for one immutable font resource allocation.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[repr(transparent)]
pub struct FontResourceId(u64);

impl FontResourceId {
    /// Reserved value used by incomplete compatibility bindings.
    pub const INVALID: Self = Self(0);

    /// Creates an identity from its raw serialized form.
    #[must_use]
    pub const fn from_raw(value: u64) -> Self {
        Self(value)
    }

    /// Returns the raw identity value.
    #[must_use]
    pub const fn get(self) -> u64 {
        self.0
    }

    /// Returns whether this identity names a resource.
    #[must_use]
    pub const fn is_valid(self) -> bool {
        self.0 != 0
    }
}

/// Cloneable ownership lease that keeps the exact font object alive outside descriptor caches.
#[derive(Clone)]
pub struct FontResourceLease {
    id: FontResourceId,
    payload: Arc<dyn Any + Send + Sync>,
}

impl FontResourceLease {
    /// Creates a font lease for an owned, thread-safe immutable resource.
    #[must_use]
    pub fn new<T: Any + Send + Sync>(resource: T) -> Self {
        Self::from_arc(Arc::new(resource))
    }

    /// Creates a font lease over a shared resource allocation.
    #[must_use]
    pub fn from_arc<T: Any + Send + Sync>(resource: Arc<T>) -> Self {
        let id = allocate_id();
        let payload: Arc<dyn Any + Send + Sync> = resource;
        Self { id, payload }
    }

    /// Returns the stable identity attached to this resource allocation.
    #[must_use]
    pub const fn resource_id(&self) -> FontResourceId {
        self.id
    }

    /// Borrows the exact typed resource retained by this lease.
    #[must_use]
    pub fn resource<T: Any>(&self) -> Option<&T> {
        self.payload.downcast_ref()
    }

    /// Returns the number of strong owners of this resource allocation.
    #[must_use]
    pub fn strong_count(&self) -> usize {
        Arc::strong_count(&self.payload)
    }

    /// Compares whether two leases keep the same resource allocation alive.
    #[must_use]
    pub fn ptr_eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.payload, &other.payload)
    }
}

impl fmt::Debug for FontResourceLease {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("FontResourceLease")
            .field("resource_id", &self.id)
            .field("strong_count", &self.strong_count())
            .finish_non_exhaustive()
    }
}

impl PartialEq for FontResourceLease {
    fn eq(&self, other: &Self) -> bool {
        self.id == other.id && self.ptr_eq(other)
    }
}

impl Eq for FontResourceLease {}

/// Complete per-run font identity needed to reconstruct a canonical glyph bitmap.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct RunFontBinding {
    resource: FontResourceId,
    resource_revision: u64,
    face_index: u32,
    variation_instance: crate::VariationInstanceId,
    raster_size_q6: u16,
    raster_flags: u16,
}

impl RunFontBinding {
    /// Creates a binding for one exact resource generation and variation instance.
    #[must_use]
    pub const fn new(
        resource: FontResourceId,
        resource_revision: u64,
        face_index: u32,
        variation_instance: crate::VariationInstanceId,
        raster_size_q6: u16,
        raster_flags: u16,
    ) -> Self {
        Self {
            resource,
            resource_revision,
            face_index,
            variation_instance,
            raster_size_q6,
            raster_flags,
        }
    }

    /// Returns the stable font resource identity.
    #[must_use]
    pub const fn resource(self) -> FontResourceId {
        self.resource
    }

    /// Returns the full 64-bit immutable resource generation.
    #[must_use]
    pub const fn resource_revision(self) -> u64 {
        self.resource_revision
    }

    /// Returns the face index within a collection resource.
    #[must_use]
    pub const fn face_index(self) -> u32 {
        self.face_index
    }

    /// Returns the interned structural variation identity.
    #[must_use]
    pub const fn variation_instance(self) -> crate::VariationInstanceId {
        self.variation_instance
    }

    /// Returns the physical Q6 raster size captured by shaping.
    #[must_use]
    pub const fn raster_size_q6(self) -> u16 {
        self.raster_size_q6
    }

    /// Returns backend-specific canonical raster flags.
    #[must_use]
    pub const fn raster_flags(self) -> u16 {
        self.raster_flags
    }

    /// Checks that this binding refers to the supplied live font lease.
    #[must_use]
    pub const fn matches(&self, lease: &FontResourceLease) -> bool {
        self.resource.get() == lease.resource_id().get() && self.resource.is_valid()
    }
}

fn allocate_id() -> FontResourceId {
    match NEXT_FONT_RESOURCE_ID.fetch_update(Ordering::Relaxed, Ordering::Relaxed, |current| {
        current.checked_add(1)
    }) {
        Ok(id) => FontResourceId(id),
        Err(_) => FontResourceId::INVALID,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Confirms clones preserve identity and keep the same resource payload alive.
    #[test]
    fn cloned_leases_keep_one_resource_identity() {
        let lease = FontResourceLease::new(String::from("font"));
        let clone = lease.clone();
        assert_eq!(lease.resource_id(), clone.resource_id());
        assert!(lease.ptr_eq(&clone));
        assert_eq!(clone.resource::<String>().map(String::as_str), Some("font"));
    }
}
