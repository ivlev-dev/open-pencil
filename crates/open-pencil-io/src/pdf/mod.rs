//! PDF export for `Document` pages.

mod font;
mod geometry;
pub(crate) mod image;
mod render;
mod writer;

use open_pencil_graph::{Color, Document, NodeId, Rect};

use crate::{IoError, IoLimits};

/// Selects a page exported to PDF.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PdfPageSelector {
    /// Page node identifier.
    Id(NodeId),
    /// Zero-based page index.
    Index(usize),
    /// Exact page name.
    Name(String),
}

impl From<NodeId> for PdfPageSelector {
    fn from(id: NodeId) -> Self {
        Self::Id(id)
    }
}

/// Options controlling PDF export.
#[derive(Debug, Clone, PartialEq)]
pub struct PdfExportOptions {
    /// Single page to export; defaults to all document pages.
    pub page: Option<PdfPageSelector>,
    /// Ordered pages to export when `page` is unset; empty selects all pages.
    pub pages: Option<Vec<PdfPageSelector>>,
    /// Explicit page bounds in document coordinates; defaults to each page's content bounds.
    pub bounds: Option<Rect>,
    /// Padding added around computed bounds.
    pub padding: f32,
    /// Optional opaque page background.
    pub background: Option<Color>,
    /// Document title stored in the PDF info dictionary.
    pub title: Option<String>,
    /// Whether content streams are compressed with `FlateDecode`.
    pub compress: bool,
}

impl Default for PdfExportOptions {
    fn default() -> Self {
        Self {
            page: None,
            pages: None,
            bounds: None,
            padding: 0.0,
            background: None,
            title: None,
            compress: false,
        }
    }
}

/// Exports the selected pages of a document as PDF bytes with default limits.
pub fn export_pdf(document: &Document, options: &PdfExportOptions) -> Result<Vec<u8>, IoError> {
    export_pdf_with_limits(document, options, &IoLimits::default())
}

/// Exports the selected pages of a document as PDF bytes with explicit limits.
pub fn export_pdf_with_limits(
    document: &Document,
    options: &PdfExportOptions,
    limits: &IoLimits,
) -> Result<Vec<u8>, IoError> {
    render::export(document, options, limits)
}
