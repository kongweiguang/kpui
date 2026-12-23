// @author kongweiguang

//! Public grouping for external surface descriptors and acquisition guards.

#![deny(unsafe_code)]

mod descriptor;
mod guard;

pub use descriptor::{
    ChromaSiting, ExternalAlphaMode, ExternalColorSpace, ExternalSurfaceCapabilities,
    ExternalSurfaceDesc, ExternalSurfaceFormat, Nv12Matrix, Nv12Params, Nv12Range,
};
pub use guard::{
    AcquireSync, AcquiredSurfaceGuard, ReleaseReason, ReleaseTicket, SurfaceFenceTicket,
};

#[cfg(test)]
mod tests;
