//! Sandboxed scripting runtime for eval and design JSX in OpenPencil.
//!
//! This crate is the reserved entry point for the optional embedded JavaScript runtime behind
//! `open-pencil-api`. The runtime is not implemented yet; until it lands, callers should treat
//! scripting as unavailable.
#![forbid(unsafe_code)]

/// Reports whether the optional embedded JavaScript runtime is compiled in.
#[must_use]
pub const fn runtime_available() -> bool {
    false
}
