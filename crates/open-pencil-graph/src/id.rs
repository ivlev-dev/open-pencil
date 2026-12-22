//! Stable identifiers and document kinds.

use std::fmt;

use serde::{Deserialize, Serialize};

/// Stable generational identifier of a node inside a document.
///
/// The index selects the arena slot and the generation distinguishes a reused slot from the node
/// that previously occupied it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct NodeId {
    /// Slot index in the document's node arena.
    pub index: u32,
    /// Generation of the slot when this identifier was handed out.
    pub generation: u32,
}

impl NodeId {
    /// Creates a node identifier from its slot index and generation.
    #[must_use]
    pub const fn new(index: u32, generation: u32) -> Self {
        Self { index, generation }
    }

    /// Returns the arena slot index.
    #[must_use]
    pub const fn index(self) -> u32 {
        self.index
    }

    /// Returns the slot generation.
    #[must_use]
    pub const fn generation(self) -> u32 {
        self.generation
    }
}

impl fmt::Display for NodeId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "n{}(g{})", self.index, self.generation)
    }
}

/// The product surface a document belongs to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DocumentKind {
    /// Design documents (`.fig`).
    #[default]
    Design,
    /// FigJam-style boards (`.jam`).
    Board,
    /// Presentation decks (`.deck`).
    Slides,
}
