//! Adobe Photoshop PSD/PSB import and export.
//!
//! Reading uses `ag-psd` for the RGB, grayscale, indexed and bitmap modes and falls back to
//! `effectcraft-psd` for CMYK, Lab, multichannel and duotone documents. Writing produces an
//! 8-bit RGB PSD (or PSB for canvases larger than 30 000 pixels) with editable text and shape
//! layers where the document allows it.

#![expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    clippy::needless_pass_by_value,
    clippy::type_complexity,
    clippy::collapsible_if,
    reason = "PSD coordinates and sample values are validated, clamped, or narrowed after bounds checks"
)]

mod adjustment_meta;
mod assets;
mod convert;
mod effects_meta;
mod placed_meta;
mod read;
mod text_meta;
mod write;

use open_pencil_graph::{Color, Document, NodeId};

use crate::{IoError, IoLimits};

/// Compression used for layer channels in an exported PSD.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum PsdCompression {
    /// `PackBits` RLE channel compression.
    #[default]
    Rle,
    /// ZIP channel compression.
    Zip,
}

/// Selects the page exported as PSD.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PsdPageSelector {
    /// Page node identifier.
    Id(NodeId),
    /// Zero-based page index.
    Index(usize),
    /// Exact page name.
    Name(String),
}

impl From<NodeId> for PsdPageSelector {
    fn from(id: NodeId) -> Self {
        Self::Id(id)
    }
}

/// Options controlling PSD/PSB export.
#[derive(Debug, Clone, PartialEq)]
pub struct PsdExportOptions {
    /// Page to export; defaults to the first page.
    pub page: Option<PsdPageSelector>,
    /// Pixel scale applied to the canvas and layers.
    pub scale: f32,
    /// Write PSB instead of PSD.
    pub psb: bool,
    /// Layer channel compression.
    pub compression: PsdCompression,
    /// Include layers hidden in the document.
    pub include_hidden: bool,
    /// Keep text and vector layers editable instead of flattening them to pixels.
    pub preserve_editability: bool,
    /// Optional opaque background composited below the document.
    pub background: Option<Color>,
}

impl Default for PsdExportOptions {
    fn default() -> Self {
        Self {
            page: None,
            scale: 1.0,
            psb: false,
            compression: PsdCompression::Rle,
            include_hidden: true,
            preserve_editability: true,
            background: None,
        }
    }
}

/// Reads a PSD/PSB document into a single-page design document with default limits.
pub(crate) fn read_psd(bytes: &[u8], limits: &IoLimits) -> Result<Document, IoError> {
    read::read_psd(bytes, limits)
}

/// Exports one page as PSD/PSB with default options and limits.
pub fn export_psd(document: &Document, options: &PsdExportOptions) -> Result<Vec<u8>, IoError> {
    export_psd_with_limits(document, options, &IoLimits::default())
}

/// Exports one page as PSD/PSB with explicit limits.
pub fn export_psd_with_limits(
    document: &Document,
    options: &PsdExportOptions,
    limits: &IoLimits,
) -> Result<Vec<u8>, IoError> {
    write::export_psd(document, options, limits)
}
