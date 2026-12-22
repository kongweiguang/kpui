// @author kongweiguang

//! 2D vector canvas component family retaining geometry paths in content space (pan and zoom update only the viewport transform, with zero re-triangulation).

/// Handle to a retained vector path resource.
#[repr(transparent)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct RetainedPathId(pub u32);
