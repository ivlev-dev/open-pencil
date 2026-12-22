//! Document model and geometry for the OpenPencil design editor.
//!
//! This crate owns the canonical document graph: stable generational node identifiers, an arena
//! of compact node records, pages, transactional mutations, serializable change sets, undo/redo
//! history, and snapshots. Mutations go through [`Transaction`] or [`Document::apply`], producing
//! [`ChangeSet`] deltas that callers can store for undo/redo and cache invalidation.
#![forbid(unsafe_code)]

mod apply;
mod arena;
mod change;
mod document;
mod document_api;
mod error;
mod geometry;
mod history;
mod id;
mod layout;
mod node;
mod paint;
mod props;
mod text;
mod transaction;

#[cfg(test)]
mod tests;

pub use change::{Change, ChangeSet, FieldChange, NodeField, Patch};
pub use document::{
    Document, DocumentSnapshot, PreorderIter, SNAPSHOT_SCHEMA_VERSION, SlotSnapshot,
};
pub use error::{DocumentError, GraphError};
pub use geometry::{Point, Rect, Size, Transform};
pub use history::{DEFAULT_HISTORY_LIMIT, History, HistoryStep, UndoStack};
pub use id::{DocumentKind, NodeId};
pub use layout::{
    AutoLayout, CounterAxisAlign, LayoutMode, MAX_GRID_TRACKS, Padding, PrimaryAxisAlign,
    SizingMode,
};
pub use node::{CornerRadii, DataValue, Node, NodeKind, PluginData, SourceMetadata};
pub use paint::{
    BlendMode, Blur, BoxShadow, Color, Effect, GradientStop, ImagePaint, ImageScaleMode, Paint,
    PaintKind, Stroke, StrokeAlign, StrokeCap, StrokeJoin,
};
pub use text::{TextAlign, TextAutoResize, TextPayload, TextWrap, VerticalAlign};
pub use transaction::Transaction;
