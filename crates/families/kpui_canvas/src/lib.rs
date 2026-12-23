// @author kongweiguang

//! Zero-feature retained 2D vector canvas family for charts, graphs, and diagrams.

mod camera;
mod canvas;
mod path;
mod picking;

pub use camera::CanvasCamera;
pub use canvas::{CanvasLimits, RetainedCanvas};
pub use path::{CanvasPath, GridSpec, PathSegment};
pub use picking::HitResult;

/// Handle to one retained vector path, packed as a 20-bit slot and 12-bit generation.
#[repr(transparent)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct RetainedPathId(pub u32);

impl RetainedPathId {
    /// Sentinel handle that never identifies a live retained path.
    pub const INVALID: Self = Self(0);

    /// Returns the 20-bit arena slot index.
    #[must_use]
    pub const fn index(self) -> u32 {
        self.0 & ((1 << 20) - 1)
    }

    /// Returns the 12-bit generation, where zero is reserved for `INVALID`.
    #[must_use]
    pub const fn generation(self) -> u16 {
        (self.0 >> 20) as u16
    }

    /// Returns whether this handle carries a non-zero generation.
    #[must_use]
    pub const fn is_valid(self) -> bool {
        self.generation() != 0
    }

    /// Packs a validated arena slot and generation into the public tuple handle.
    pub(crate) const fn from_parts(index: u32, generation: u16) -> Self {
        Self(((generation as u32) << 20) | (index & ((1 << 20) - 1)))
    }
}

#[cfg(test)]
mod tests;
