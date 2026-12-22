//! Editor state, commands, and undo history for the OpenPencil design editor.
//!
//! The editor layer owns user-facing state (current page, selection, viewport, active tool,
//! dirty/version counters), high-level commands over the transactional document graph, and a
//! data-only undo/redo history that restores selection context.
#![forbid(unsafe_code)]

mod commands;
mod editor;
mod error;
mod snapshot;
mod state;

#[cfg(test)]
mod tests;

pub use editor::Editor;
pub use error::EditorError;
pub use state::{
    DEFAULT_ZOOM, EditorEvent, EditorSnapshot, EditorState, MAX_ZOOM, MIN_ZOOM, SelectionContext,
    Tool, Viewport,
};
