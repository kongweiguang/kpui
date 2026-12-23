// @author kongweiguang

//! Private-field limits for retained canvas storage and per-frame recording.

/// Safety limits for retained path storage and each recorded frame.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CanvasLimits {
    max_paths: usize,
    max_total_vertices: usize,
    max_commands_per_frame: usize,
}

impl Default for CanvasLimits {
    /// Returns limits sized for interactive diagrams and charts.
    fn default() -> Self {
        Self {
            max_paths: 65_536,
            max_total_vertices: 1_000_000,
            max_commands_per_frame: 250_000,
        }
    }
}

impl CanvasLimits {
    /// Creates limits using the documented defaults.
    #[must_use]
    pub const fn new() -> Self {
        Self {
            max_paths: 65_536,
            max_total_vertices: 1_000_000,
            max_commands_per_frame: 250_000,
        }
    }

    /// Sets the maximum number of live paths.
    #[must_use]
    pub const fn with_max_paths(mut self, value: usize) -> Self {
        self.max_paths = value;
        self
    }

    /// Sets the maximum total number of retained path vertices.
    #[must_use]
    pub const fn with_max_total_vertices(mut self, value: usize) -> Self {
        self.max_total_vertices = value;
        self
    }

    /// Sets the maximum commands this canvas may append to one frame.
    #[must_use]
    pub const fn with_max_commands_per_frame(mut self, value: usize) -> Self {
        self.max_commands_per_frame = value;
        self
    }

    /// Returns the live path limit.
    #[must_use]
    pub const fn max_paths(&self) -> usize {
        self.max_paths
    }

    /// Returns the total vertex limit.
    #[must_use]
    pub const fn max_total_vertices(&self) -> usize {
        self.max_total_vertices
    }

    /// Returns the per-frame command limit.
    #[must_use]
    pub const fn max_commands_per_frame(&self) -> usize {
        self.max_commands_per_frame
    }
}
