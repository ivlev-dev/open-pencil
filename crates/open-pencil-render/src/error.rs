//! Renderer error types.

use open_pencil_graph::NodeId;
use open_pencil_text::TextError;
use thiserror::Error;

/// Errors returned by scene building, CPU rendering, PNG export, and GPU rendering.
#[derive(Debug, Error)]
pub enum RenderError {
    /// The requested page does not exist in the document or is not a page root.
    #[error("page {0} not found")]
    PageNotFound(NodeId),
    /// The requested node does not exist in the document or is not on the requested page.
    #[error("node {0} not found")]
    NodeNotFound(NodeId),
    /// The viewport dimensions, scale, or origin are invalid or exceed render limits.
    #[error("invalid viewport: {0}")]
    InvalidViewport(&'static str),
    /// A pixel buffer has invalid dimensions or a mismatched byte length.
    #[error("invalid image {width}x{height}: {reason}")]
    InvalidImage {
        /// Image width.
        width: u32,
        /// Image height.
        height: u32,
        /// Why the image was rejected.
        reason: &'static str,
    },
    /// An image asset could not be resolved, decoded, or allocated.
    #[error("image error: {0}")]
    Image(String),
    /// A render target does not match the scene's pixel dimensions.
    #[error(
        "render target {actual_width}x{actual_height} does not match scene {expected_width}x{expected_height}"
    )]
    SizeMismatch {
        /// Expected width in pixels.
        expected_width: u32,
        /// Expected height in pixels.
        expected_height: u32,
        /// Actual target width in pixels.
        actual_width: u32,
        /// Actual target height in pixels.
        actual_height: u32,
    },
    /// Text shaping or layout failed while building a scene.
    #[error("text layout failed: {0}")]
    Text(#[from] TextError),
    /// PNG encoding or writing failed.
    #[error("PNG encoding failed: {0}")]
    Png(String),
    /// No usable GPU adapter is available.
    #[error("no GPU adapter available")]
    NoAdapter,
    /// Requesting a GPU adapter or device failed.
    #[error("GPU device request failed: {0}")]
    GpuRequest(String),
    /// Submitting or reading back GPU work failed.
    #[error("GPU readback failed: {0}")]
    Readback(String),
    /// A GPU operation was given a resource it cannot use.
    #[error("GPU resource mismatch: {0}")]
    GpuResource(&'static str),
}
