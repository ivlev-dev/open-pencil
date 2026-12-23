//! Figma-compatible document API for tools, scripts, and plugins in OpenPencil.
//!
//! [`OpenPencilApi`] is a Rust facade over an `open-pencil-editor` editor and its document
//! graph. It exposes page, node, property, variable, component, history, and JSON query
//! operations with one unified [`ApiError`].
#![forbid(unsafe_code)]

mod api;
mod components;
mod error;
mod history;
mod nodes;
mod pages;
mod properties;
mod query;
mod variables;

pub use api::OpenPencilApi;
pub use error::ApiError;
pub use nodes::NodeUpdate;
pub use pages::PageInfo;
pub use properties::TextStyle;
pub use query::NodeQuery;

pub use open_pencil_editor::{Editor, EditorError, EditorSnapshot, EditorState, Tool, Viewport};
pub use open_pencil_graph::{
    Behavior, Color, ComponentPropertyDefinition, ComponentPropertyId, ComponentPropertyType,
    ComponentPropertyValue, CornerRadii, Document, DocumentError, DocumentKind, DocumentSnapshot,
    Node, NodeId, NodeKind, Paint, PaintKind, Point, Rect, ResolvedNodeState, Size, Stroke,
    TextPayload, Transform, Variable, VariableCollection, VariableCollectionId, VariableId,
    VariableMode, VariableType, VariableValue, VariantPropertyDefinition,
};
pub use open_pencil_io::{DocumentFormat, IoError};
pub use open_pencil_tools::ToolError;
