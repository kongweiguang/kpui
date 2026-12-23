// @author kongweiguang

#![deny(unsafe_code)]

//! Bounded grayscale R8 nine-slice shadow masks with deterministic scalar convolution.

mod cache;
mod gaussian;
mod types;

pub use cache::{ShadowMaskCache, ShadowMaskLease};
pub use gaussian::is_nine_slice_valid;
pub use types::{
    MAX_SHADOW_MASK_BYTES, SHADOW_TILE_EDGE, ShadowCacheLookup, ShadowError, ShadowGeometry,
    ShadowMask, ShadowMemoryAccounting, ShadowSpec, ShadowTilePlan,
};

#[cfg(test)]
mod tests;
