//! Auto layout for the OpenPencil design editor, built on the workspace `open-pencil/taffy` fork.
//!
//! [`LayoutTree`] keeps stable [`LayoutNodeId`] values mapped to persistent Taffy nodes, converts
//! [`LayoutStyle`] values to Taffy styles (flex, grid, absolute positioning, and design-editor
//! sizing), measures text leaves through a [`TextMeasure`] implementation such as
//! [`open_pencil_text::TextEngine`], and returns absolute geometry for every laid-out node.
#![forbid(unsafe_code)]

mod constraints;
mod error;
mod style;
mod tree;

pub use constraints::{ConstraintRect, Constraints, HorizontalConstraint, VerticalConstraint};
pub use error::{LayoutError, MeasureError};
pub use style::{
    AlignContent, AlignItems, AutoLength, Display, Edges, FlexDirection, FlexWrap, Gap,
    GridAutoFlow, GridLine, GridPlacement, JustifyContent, LayoutDimension, LayoutLength,
    LayoutStyle, Position, RepeatCount, Track, TrackMax, TrackMin,
};
pub use tree::{
    CallbackMeasurer, LayoutNode, LayoutNodeId, LayoutRequest, LayoutResult, LayoutTree,
    NodeLayout, TextContent, TextMeasure, TextMeasureRequest, TextMeasurement, ZeroMeasurer,
};

#[cfg(test)]
mod tests;
