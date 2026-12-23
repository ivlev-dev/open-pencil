//! Document model and geometry for the OpenPencil design editor.
//!
//! This crate owns the canonical document graph: stable generational node identifiers, an arena
//! of compact node records, pages, transactional mutations, serializable change sets, undo/redo
//! history, and snapshots. Mutations go through [`Transaction`] or [`Document::apply`], producing
//! [`ChangeSet`] deltas that callers can store for undo/redo and cache invalidation.
#![forbid(unsafe_code)]

mod apply;
mod arena;
mod behavior;
mod change;
mod component_properties;
mod document;
mod document_api;
mod error;
mod geometry;
mod history;
mod id;
mod instances;
mod layout;
mod node;
mod paint;
mod props;
mod slots;
mod text;
mod transaction;
mod variable_ops;
mod variables;
mod variants;
mod vector;

#[cfg(test)]
mod component_tests;
#[cfg(test)]
mod instance_tests;
#[cfg(test)]
mod tests;
#[cfg(test)]
mod variable_tests;
#[cfg(test)]
mod vector_tests;

pub use behavior::Behavior;
pub use change::{Change, ChangeSet, FieldChange, NodeField, Patch};
pub use component_properties::{
    ComponentPropertyDefinition, ComponentPropertyId, ComponentPropertyType, ComponentPropertyValue,
};
pub use document::{
    Document, DocumentSnapshot, PreorderIter, SNAPSHOT_SCHEMA_VERSION, SlotSnapshot,
};
pub use error::{DocumentError, GraphError};
pub use geometry::{Point, Rect, Size, Transform};
pub use history::{DEFAULT_HISTORY_LIMIT, History, HistoryStep, UndoStack};
pub use id::{DocumentKind, NodeId};
pub use instances::{InstanceOverride, InstanceOverrides};
pub use layout::{
    AutoLayout, CounterAxisAlign, LayoutMode, MAX_GRID_TRACKS, Padding, PrimaryAxisAlign,
    SizingMode,
};
pub use node::{CornerRadii, DataValue, Node, NodeKind, PluginData, SourceMetadata};
pub use paint::{
    BlendMode, Blur, BoxShadow, Color, DitherEffect, DitherPattern, Effect, GlassEffect,
    GradientStop, ImageAdjustments, ImagePaint, ImageScaleMode, MAX_MESH_GRADIENT_POINTS,
    MAX_SHADER_PARAM_NAME_BYTES, MAX_SHADER_PARAMS, MAX_SHADER_SOURCE_BYTES, MaskType,
    MeshGradientPaint, MeshGradientPoint, NoiseEffect, Paint, PaintKind, ProgressiveBlur,
    ShaderLanguage, ShaderPaint, ShaderParam, Stroke, StrokeAlign, StrokeCap, StrokeJoin,
};
pub use text::{
    BaselineShift, InlineObject, LetterCase, ListKind, ListStyle, MAX_TEXT_INLINE_OBJECTS,
    MAX_TEXT_PATH_SEGMENTS, MAX_TEXT_RUNS, TextAlign, TextAutoResize, TextDecoration, TextOnPath,
    TextPathSegment, TextPayload, TextRun, TextWrap, VerticalAlign,
};
pub use transaction::Transaction;
pub use variables::{
    BINDING_CORNER_RADIUS, BINDING_HEIGHT, BINDING_OPACITY, BINDING_ROTATION, BINDING_VISIBLE,
    BINDING_WIDTH, BoundVariables, ModeId, ResolvedNodeState, Variable, VariableAlias,
    VariableBinding, VariableCollection, VariableCollectionId, VariableId, VariableMode,
    VariableType, VariableValue, binding_key_type, fill_color_key, fill_opacity_key,
    stroke_color_key, stroke_weight_key,
};
pub use variants::VariantPropertyDefinition;
pub use vector::{
    MAX_VECTOR_PATH_BYTES, MAX_VECTOR_SEGMENTS, MAX_VECTOR_VERTICES, SVG_PATH_PLUGIN_KEY,
    SegmentKind, VectorError, VectorHit, VectorHitKind, VectorNetwork, VectorPathCommand,
    VectorSegment, VectorSegmentControls, VectorSegmentHit, VectorVertex, VertexType,
};
