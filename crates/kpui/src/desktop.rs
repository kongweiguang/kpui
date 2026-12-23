// @author kongweiguang

//! Multi-window desktop runtime and its application-wide engine core.

#![deny(unsafe_code)]

mod close;
mod engine;
mod runtime;

pub use engine::EngineCore;
pub use runtime::{
    DesktopRuntime, DesktopRuntimeError, ExitPolicy, WindowCloseState, WindowRole, WindowState,
};

#[cfg(test)]
#[path = "desktop/tests.rs"]
mod desktop_tests;
