//! Errors returned by the layout engine and measurers.

use thiserror::Error;

use open_pencil_text::TextError;

/// Error returned when a text measurer cannot measure a request.
#[derive(Debug, Error)]
pub enum MeasureError {
    /// The underlying text engine rejected the style, width, or text request.
    #[error(transparent)]
    Text(#[from] TextError),
    /// A custom measurer failed for another reason.
    #[error("text measurement failed: {0}")]
    Other(String),
}

/// Error returned by [`LayoutTree`](crate::LayoutTree) operations and layout computation.
#[derive(Debug, Error)]
pub enum LayoutError {
    /// A node with this identifier is already present in the tree.
    #[error("layout node {0:?} already exists")]
    DuplicateNode(crate::LayoutNodeId),
    /// The referenced node does not exist in the tree.
    #[error("layout node {0:?} was not found")]
    UnknownNode(crate::LayoutNodeId),
    /// A child identifier was listed more than once.
    #[error("layout node {0:?} was listed as a child more than once")]
    DuplicateChild(crate::LayoutNodeId),
    /// Adding the children would create a cycle in the tree.
    #[error("adding child {child:?} to {parent:?} would create a cycle")]
    Cycle {
        /// The prospective parent node.
        parent: crate::LayoutNodeId,
        /// The child that is an ancestor of the parent.
        child: crate::LayoutNodeId,
    },
    /// A style value could not be represented in Taffy.
    #[error("invalid layout style: {0}")]
    InvalidStyle(&'static str),
    /// The available space passed to layout computation was invalid.
    #[error("invalid available space: {0}")]
    InvalidAvailableSpace(&'static str),
    /// A text measurer returned a non-finite or negative measurement.
    #[error("invalid text measurement: {0}")]
    InvalidMeasurement(&'static str),
    /// A text measurer failed.
    #[error(transparent)]
    Measure(#[from] MeasureError),
    /// Taffy rejected a tree operation.
    #[error("taffy layout error: {0}")]
    Taffy(#[from] taffy::TaffyError),
}
