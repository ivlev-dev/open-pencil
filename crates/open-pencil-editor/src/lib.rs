//! Editor state, commands, and undo history for the OpenPencil design editor.
//!
//! The editor layer owns user-facing state (current page, selection, viewport, active tool,
//! dirty/version counters), high-level commands over the transactional document graph, and a
//! data-only undo/redo history that restores selection context.
#![forbid(unsafe_code)]

mod commands;
mod components;
mod editor;
mod error;
mod pages;
mod properties;
mod shapes;
mod snapshot;
mod state;
mod variables;
mod vector;

#[cfg(test)]
mod command_tests;
#[cfg(test)]
mod component_feature_tests;
#[cfg(test)]
mod feature_tests;
#[cfg(test)]
mod tests;
#[cfg(test)]
mod vector_tests;

pub use editor::Editor;
pub use error::EditorError;
pub use state::{
    DEFAULT_ZOOM, EditorEvent, EditorSnapshot, EditorState, MAX_ZOOM, MIN_ZOOM, SelectionContext,
    Tool, Viewport,
};
pub use vector::PenState;
