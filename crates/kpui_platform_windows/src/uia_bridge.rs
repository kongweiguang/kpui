// @author kongweiguang

//! Native UI Automation bridge with safe semantic state available on every target.

mod registry;
mod semantic;
mod tree;

#[cfg(windows)]
#[allow(
    unsafe_code,
    reason = "This module is the isolated Windows UI Automation COM ABI boundary"
)]
mod com;

pub use registry::{UiaRegistry, UiaRegistryError, UiaWindowState};
pub use semantic::{
    REDACTED_VALUE, UiaFlags, UiaRole, UiaSemanticNode, UiaSemanticTree, UiaTreeError,
};
pub use tree::UiaSemanticTreeBuilder;
