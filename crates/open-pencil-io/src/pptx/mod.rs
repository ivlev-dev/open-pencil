//! `PowerPoint` Open XML (`.pptx`) export.

mod package;
mod write;
mod xml;

use open_pencil_graph::Document;

use crate::{IoError, IoLimits};

/// Exports every document page as a slide in a `.pptx` package with default limits.
pub fn export_pptx(document: &Document) -> Result<Vec<u8>, IoError> {
    export_pptx_with_limits(document, &IoLimits::default())
}

/// Exports every document page as a slide in a `.pptx` package with explicit limits.
pub fn export_pptx_with_limits(document: &Document, limits: &IoLimits) -> Result<Vec<u8>, IoError> {
    write::export(document, limits)
}
