//! Document formats, import, and export for OpenPencil.
//!
//! Supports the `.fig`, `.jam`, and `.deck` archive family over `open-pencil-graph::Document`,
//! the `open-pencil-fig` Kiwi/archive codec, `.pen` JSON import, `.sketch` archive import,
//! HTML/CSS/Tailwind/JSX import and export, SVG import and export, PSD/PSB import and export,
//! draw.io `.drawio`/`.dio`/`.drawio.png`/`.drawio.svg` import and export, and Mermaid
//! `.mmd`/`.mermaid` flowchart and sequence diagram import. Every other format is recognized by
//! extension or magic and rejected with [`IoError::UnsupportedFormat`].
//!
//! The public surface is built around [`IORegistry`] plus free functions for the common cases:
//!
//! ```
//! # fn run(bytes: &[u8]) -> Result<(), open_pencil_io::IoError> {
//! let document = open_pencil_io::from_fig_bytes(bytes)?;
//! let written = open_pencil_io::to_fig_bytes(&document)?;
//! # let _ = written;
//! # Ok(())
//! # }
//! ```
#![forbid(unsafe_code)]

mod drawio;
mod dtcg;
mod error;
mod fig;
mod format;
mod html;
mod limits;
mod lottie;
mod mermaid;
mod pdf;
mod pen;
mod pptx;
mod psd;
mod sketch;
mod spec;
mod svg;

use std::io::Read;
use std::path::Path;

use open_pencil_fig::Error as FigError;
use open_pencil_fig::archive::FigArchive;
use open_pencil_graph::Document;

pub use dtcg::{
    export_dtcg_tokens, export_dtcg_tokens_with_limits, import_dtcg_tokens,
    import_dtcg_tokens_with_limits, read_dtcg_tokens_bytes, read_dtcg_tokens_bytes_with_limits,
};
pub use error::{IOError, IoError};
pub use format::{DocumentFormat, FigFormat};
pub use html::{
    export_css, export_css_with_limits, export_html, export_html_document,
    export_html_document_with_limits, export_html_with_limits, export_jsx, export_jsx_with_limits,
    export_tailwind, export_tailwind_jsx, export_tailwind_jsx_with_limits,
    export_tailwind_with_limits, from_html, from_html_bytes, from_html_bytes_with_limits,
    from_html_with_limits, from_jsx_bytes, html_to_document, html_to_document_with_css,
    html_to_document_with_css_and_limits, html_to_document_with_limits, import_html,
    import_html_with_limits, jsx_to_document, jsx_to_document_with_limits, read_html_bytes,
    read_html_bytes_with_limits, read_html_document_bytes, read_html_document_bytes_with_limits,
    read_jsx_bytes, read_jsx_bytes_with_limits, tailwind_html_to_document,
    tailwind_html_to_document_with_limits, tailwind_jsx_to_document,
    tailwind_jsx_to_document_with_limits, to_html_bytes, write_css_bytes,
    write_css_bytes_with_limits, write_html_bytes, write_html_bytes_with_limits, write_jsx_bytes,
    write_jsx_bytes_with_limits, write_tailwind_bytes, write_tailwind_bytes_with_limits,
    write_tailwind_jsx_bytes, write_tailwind_jsx_bytes_with_limits,
};
pub use limits::IoLimits;
pub use lottie::{
    LOTTIE_COMPOSITION_PLUGIN_KEY, LOTTIE_MOTION_ACTION, LOTTIE_MOTION_BEHAVIOR_ID,
    export_dotlottie, export_dotlottie_with_limits, export_lottie_bytes,
    export_lottie_bytes_with_limits, export_lottie_json, export_lottie_json_with_limits,
    read_dotlottie_bytes, read_dotlottie_bytes_with_limits, read_lottie_bytes,
    read_lottie_bytes_with_limits,
};
pub use pdf::{PdfExportOptions, PdfPageSelector, export_pdf, export_pdf_with_limits};
pub use pptx::{export_pptx, export_pptx_with_limits};
pub use psd::{
    PsdCompression, PsdExportOptions, PsdPageSelector, export_psd, export_psd_with_limits,
};
pub use spec::{
    DesignMarkdown, DesignTokenSections, MarkdownBlock, SPEC_BUNDLE_ARCHIVE_FORMAT,
    SPEC_BUNDLE_FORMAT, SpecBundle, SpecBundleArchive, SpecBundleRow, SpecBundleTable,
    SpecBundleValue, design_markdown_to_document, design_markdown_to_document_with_limits,
    export_design_markdown, export_design_markdown_with_limits, export_spec_bundle,
    export_spec_bundle_json, export_spec_bundle_json_with_limits, export_spec_bundle_with_limits,
    export_spec_bundle_with_preview, parse_design_markdown, parse_design_markdown_with_limits,
    read_design_markdown_bytes, read_design_markdown_bytes_with_limits, read_spec_bundle,
    read_spec_bundle_archive, read_spec_bundle_with_limits, spec_bundle_to_document,
    spec_bundle_to_document_with_limits,
};
pub use svg::{
    SVG_FILL_RULE_PLUGIN_KEY, SVG_PATH_PLUGIN_KEY, SvgExportOptions, SvgPageSelector, export_svg,
    export_svg_with_limits,
};

/// Reads a document from bytes of any supported `.fig` family archive with default limits.
pub fn read_document(bytes: &[u8]) -> Result<Document, IoError> {
    read_document_with_limits(bytes, &IoLimits::default())
}

/// Reads a document from bytes with explicit limits, detecting the format from magic bytes.
pub fn read_document_with_limits(bytes: &[u8], limits: &IoLimits) -> Result<Document, IoError> {
    check_input(bytes, limits)?;
    let detected = DocumentFormat::detect(bytes);
    if detected.is_supported() {
        return read_archive_bytes(bytes, detected, limits);
    }
    if detected != DocumentFormat::Unknown {
        return Err(IoError::UnsupportedFormat(detected));
    }
    // A zip archive may store a compressed canvas, hiding its header from simple magic checks.
    match FigArchive::read(bytes) {
        Ok(archive) => fig::fig_archive_to_document(&archive, limits),
        Err(FigError::NotFig | FigError::NoCanvas) => Err(IoError::UnknownFormat),
        Err(error) => Err(IoError::Fig(error)),
    }
}

/// Reads a document of an explicit format with default limits.
pub fn read_document_with_format(
    bytes: &[u8],
    format: DocumentFormat,
) -> Result<Document, IoError> {
    read_document_with_format_and_limits(bytes, format, &IoLimits::default())
}

/// Reads a document of an explicit format with explicit limits.
pub fn read_document_with_format_and_limits(
    bytes: &[u8],
    format: DocumentFormat,
    limits: &IoLimits,
) -> Result<Document, IoError> {
    if !format.is_supported() {
        return Err(IoError::UnsupportedFormat(format));
    }
    check_input(bytes, limits)?;
    read_archive_bytes(bytes, format, limits)
}

/// Alias for [`read_document`].
pub fn from_fig_bytes(bytes: &[u8]) -> Result<Document, IoError> {
    read_document(bytes)
}

/// Alias for [`read_document_with_limits`].
pub fn from_fig_bytes_with_limits(bytes: &[u8], limits: &IoLimits) -> Result<Document, IoError> {
    read_document_with_limits(bytes, limits)
}

/// Reads a `.pen` JSON document with default limits.
pub fn read_pen_bytes(bytes: &[u8]) -> Result<Document, IoError> {
    read_pen_bytes_with_limits(bytes, &IoLimits::default())
}

/// Reads a `.pen` JSON document with explicit limits.
pub fn read_pen_bytes_with_limits(bytes: &[u8], limits: &IoLimits) -> Result<Document, IoError> {
    check_input(bytes, limits)?;
    pen::read_pen(bytes, limits)
}

/// Reads a `.pen` JSON document from text with default limits.
pub fn pen_json_to_document(json: &str) -> Result<Document, IoError> {
    pen_json_to_document_with_limits(json, &IoLimits::default())
}

/// Reads a `.pen` JSON document from text with explicit limits.
pub fn pen_json_to_document_with_limits(
    json: &str,
    limits: &IoLimits,
) -> Result<Document, IoError> {
    read_pen_bytes_with_limits(json.as_bytes(), limits)
}

/// Alias for [`read_pen_bytes`].
pub fn from_pen_bytes(bytes: &[u8]) -> Result<Document, IoError> {
    read_pen_bytes(bytes)
}

/// Alias for [`read_pen_bytes_with_limits`].
pub fn from_pen_bytes_with_limits(bytes: &[u8], limits: &IoLimits) -> Result<Document, IoError> {
    read_pen_bytes_with_limits(bytes, limits)
}

/// Reads a `.sketch` archive with default limits.
pub fn read_sketch_bytes(bytes: &[u8]) -> Result<Document, IoError> {
    read_sketch_bytes_with_limits(bytes, &IoLimits::default())
}

/// Reads a `.sketch` archive with explicit limits.
pub fn read_sketch_bytes_with_limits(bytes: &[u8], limits: &IoLimits) -> Result<Document, IoError> {
    check_input(bytes, limits)?;
    sketch::read_sketch(bytes, limits)
}

/// Alias for [`read_sketch_bytes`].
pub fn from_sketch_bytes(bytes: &[u8]) -> Result<Document, IoError> {
    read_sketch_bytes(bytes)
}

/// Alias for [`read_sketch_bytes_with_limits`].
pub fn from_sketch_bytes_with_limits(bytes: &[u8], limits: &IoLimits) -> Result<Document, IoError> {
    read_sketch_bytes_with_limits(bytes, limits)
}

/// Reads a `.drawio`, `.dio`, `.drawio.png`, or `.drawio.svg` diagram with default limits.
pub fn read_drawio_bytes(bytes: &[u8]) -> Result<Document, IoError> {
    read_drawio_bytes_with_limits(bytes, &IoLimits::default())
}

/// Reads a draw.io diagram with explicit limits.
pub fn read_drawio_bytes_with_limits(bytes: &[u8], limits: &IoLimits) -> Result<Document, IoError> {
    check_input(bytes, limits)?;
    drawio::read_drawio(bytes, limits)
}

/// Alias for [`read_drawio_bytes`].
pub fn from_drawio_bytes(bytes: &[u8]) -> Result<Document, IoError> {
    read_drawio_bytes(bytes)
}

/// Alias for [`read_drawio_bytes_with_limits`].
pub fn from_drawio_bytes_with_limits(bytes: &[u8], limits: &IoLimits) -> Result<Document, IoError> {
    read_drawio_bytes_with_limits(bytes, limits)
}

/// Reads a Mermaid diagram (`.mmd`/`.mermaid`) with default limits.
pub fn read_mermaid_bytes(bytes: &[u8]) -> Result<Document, IoError> {
    read_mermaid_bytes_with_limits(bytes, &IoLimits::default())
}

/// Reads a Mermaid diagram with explicit limits.
pub fn read_mermaid_bytes_with_limits(
    bytes: &[u8],
    limits: &IoLimits,
) -> Result<Document, IoError> {
    check_input(bytes, limits)?;
    mermaid::read_mermaid(bytes, limits)
}

/// Reads a Mermaid diagram from text with default limits.
pub fn from_mermaid_text(text: &str) -> Result<Document, IoError> {
    from_mermaid_text_with_limits(text, &IoLimits::default())
}

/// Reads a Mermaid diagram from text with explicit limits.
pub fn from_mermaid_text_with_limits(text: &str, limits: &IoLimits) -> Result<Document, IoError> {
    read_mermaid_bytes_with_limits(text.as_bytes(), limits)
}

/// Converts Mermaid diagram text into a document.
pub fn mermaid_to_document(text: &str) -> Result<Document, IoError> {
    from_mermaid_text(text)
}

/// Alias for [`read_mermaid_bytes`].
pub fn from_mermaid_bytes(bytes: &[u8]) -> Result<Document, IoError> {
    read_mermaid_bytes(bytes)
}

/// Alias for [`read_mermaid_bytes_with_limits`].
pub fn from_mermaid_bytes_with_limits(
    bytes: &[u8],
    limits: &IoLimits,
) -> Result<Document, IoError> {
    read_mermaid_bytes_with_limits(bytes, limits)
}

/// Writes a document as a minimal uncompressed `.drawio` XML file with default limits.
pub fn write_drawio_bytes(document: &Document) -> Result<Vec<u8>, IoError> {
    write_drawio_bytes_with_limits(document, &IoLimits::default())
}

/// Writes a document as a minimal uncompressed `.drawio` XML file with explicit limits.
pub fn write_drawio_bytes_with_limits(
    document: &Document,
    limits: &IoLimits,
) -> Result<Vec<u8>, IoError> {
    drawio::write_drawio(document, limits)
}

/// Alias for [`write_drawio_bytes`].
pub fn to_drawio_bytes(document: &Document) -> Result<Vec<u8>, IoError> {
    write_drawio_bytes(document)
}

/// Converts an already-read archive into a document with default limits.
pub fn fig_archive_to_document(archive: &FigArchive) -> Result<Document, IoError> {
    fig_archive_to_document_with_limits(archive, &IoLimits::default())
}

/// Converts an already-read archive into a document with explicit limits.
pub fn fig_archive_to_document_with_limits(
    archive: &FigArchive,
    limits: &IoLimits,
) -> Result<Document, IoError> {
    fig::fig_archive_to_document(archive, limits)
}

/// Serializes a document to bytes of its own kind with default limits.
pub fn write_document(document: &Document) -> Result<Vec<u8>, IoError> {
    write_document_with_limits(document, &IoLimits::default())
}

/// Serializes a document to bytes of its own kind with explicit limits.
pub fn write_document_with_limits(
    document: &Document,
    limits: &IoLimits,
) -> Result<Vec<u8>, IoError> {
    let archive = document_to_fig_archive_with_limits(document, None, limits)?;
    fig::write_archive_bytes(&archive, limits)
}

/// Serializes a document to bytes of an explicit format with default limits.
pub fn write_document_as(document: &Document, format: DocumentFormat) -> Result<Vec<u8>, IoError> {
    write_document_as_with_limits(document, format, &IoLimits::default())
}

/// Serializes a document to bytes of an explicit format with explicit limits.
pub fn write_document_as_with_limits(
    document: &Document,
    format: DocumentFormat,
    limits: &IoLimits,
) -> Result<Vec<u8>, IoError> {
    if format == DocumentFormat::Svg {
        let markup = svg::export_svg_with_limits(document, &SvgExportOptions::default(), limits)?;
        return Ok(markup.into_bytes());
    }
    if format == DocumentFormat::Drawio {
        return drawio::write_drawio(document, limits);
    }
    if format == DocumentFormat::Markdown {
        return spec::write_markdown(document, limits);
    }
    if format == DocumentFormat::Pdf {
        return pdf::export_pdf_with_limits(document, &PdfExportOptions::default(), limits);
    }
    if format == DocumentFormat::Pptx {
        return pptx::export_pptx_with_limits(document, limits);
    }
    if format == DocumentFormat::Psd {
        return psd::export_psd_with_limits(document, &PsdExportOptions::default(), limits);
    }
    if format == DocumentFormat::Lottie {
        return lottie::write_lottie(document, limits);
    }
    if format == DocumentFormat::DotLottie {
        return lottie::export_dotlottie_with_limits(document, limits);
    }
    if format == DocumentFormat::DesignTokens {
        return dtcg::write(document, limits);
    }
    if format == DocumentFormat::Html {
        return html::write_html_bytes_with_limits(document, limits);
    }
    if format == DocumentFormat::Jsx {
        return html::write_jsx_bytes_with_limits(document, limits);
    }
    let archive = document_to_fig_archive_with_limits(document, Some(format), limits)?;
    fig::write_archive_bytes(&archive, limits)
}

/// Alias for [`write_document`].
pub fn to_fig_bytes(document: &Document) -> Result<Vec<u8>, IoError> {
    write_document(document)
}

/// Alias for [`write_document_as`].
pub fn to_fig_bytes_as(document: &Document, format: DocumentFormat) -> Result<Vec<u8>, IoError> {
    write_document_as(document, format)
}

/// Builds an archive for a document of its own kind with default limits.
pub fn document_to_fig_archive(document: &Document) -> Result<FigArchive, IoError> {
    document_to_fig_archive_with_limits(document, None, &IoLimits::default())
}

/// Builds an archive for a document, optionally overriding its container kind.
pub fn document_to_fig_archive_with_limits(
    document: &Document,
    format: Option<DocumentFormat>,
    limits: &IoLimits,
) -> Result<FigArchive, IoError> {
    fig::document_to_fig_archive(document, format, limits)
}

/// The registry of supported formats and the limits applied to every read and write.
#[derive(Debug, Clone, Default)]
pub struct IoRegistry {
    limits: IoLimits,
}

impl IoRegistry {
    /// Creates a registry with default limits.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Creates a registry with explicit limits.
    #[must_use]
    pub fn with_limits(limits: IoLimits) -> Self {
        Self { limits }
    }

    /// Returns the limits this registry applies.
    #[must_use]
    pub fn limits(&self) -> &IoLimits {
        &self.limits
    }

    /// Reads a document, detecting its format from magic bytes.
    pub fn read_document(&self, bytes: &[u8]) -> Result<Document, IoError> {
        read_document_with_limits(bytes, &self.limits)
    }

    /// Reads a document of an explicit format.
    pub fn read_document_with_format(
        &self,
        bytes: &[u8],
        format: DocumentFormat,
    ) -> Result<Document, IoError> {
        read_document_with_format_and_limits(bytes, format, &self.limits)
    }

    /// Reads a document from a stream, bounded by the input limit.
    pub fn read_reader<R: Read>(
        &self,
        mut reader: R,
        format: Option<DocumentFormat>,
    ) -> Result<Document, IoError> {
        if let Some(format) = format
            && !format.is_supported()
        {
            return Err(IoError::UnsupportedFormat(format));
        }
        let read_limit = self.limits.max_input_bytes.saturating_add(1);
        let mut bytes = Vec::new();
        reader.by_ref().take(read_limit).read_to_end(&mut bytes)?;
        let actual = u64::try_from(bytes.len()).unwrap_or(u64::MAX);
        if actual > self.limits.max_input_bytes {
            return Err(IoError::InputTooLarge {
                actual,
                limit: self.limits.max_input_bytes,
            });
        }
        if bytes.is_empty() {
            return Err(IoError::EmptyInput);
        }
        match format {
            Some(format) => read_document_with_format_and_limits(&bytes, format, &self.limits),
            None => read_document_with_limits(&bytes, &self.limits),
        }
    }

    /// Reads a document using a path only to determine the expected extension.
    pub fn read_path_bytes(
        &self,
        path: impl AsRef<Path>,
        bytes: &[u8],
    ) -> Result<Document, IoError> {
        match DocumentFormat::from_path(path) {
            Some(format) => self.read_document_with_format(bytes, format),
            None => self.read_document(bytes),
        }
    }

    /// Writes a document using the container kind matching its [`DocumentKind`].
    ///
    /// [`DocumentKind`]: open_pencil_graph::DocumentKind
    pub fn write_document(&self, document: &Document) -> Result<Vec<u8>, IoError> {
        write_document_with_limits(document, &self.limits)
    }

    /// Writes a document as an explicit format.
    pub fn write_document_as(
        &self,
        document: &Document,
        format: DocumentFormat,
    ) -> Result<Vec<u8>, IoError> {
        write_document_as_with_limits(document, format, &self.limits)
    }

    /// Builds the archive for a document of its own kind.
    pub fn write_archive(&self, document: &Document) -> Result<FigArchive, IoError> {
        document_to_fig_archive_with_limits(document, None, &self.limits)
    }

    /// Builds the archive for a document as an explicit format.
    pub fn write_archive_as(
        &self,
        document: &Document,
        format: DocumentFormat,
    ) -> Result<FigArchive, IoError> {
        document_to_fig_archive_with_limits(document, Some(format), &self.limits)
    }
}

fn check_input(bytes: &[u8], limits: &IoLimits) -> Result<(), IoError> {
    if bytes.is_empty() {
        return Err(IoError::EmptyInput);
    }
    let actual = u64::try_from(bytes.len()).unwrap_or(u64::MAX);
    if actual > limits.max_input_bytes {
        return Err(IoError::InputTooLarge {
            actual,
            limit: limits.max_input_bytes,
        });
    }
    Ok(())
}

fn read_archive_bytes(
    bytes: &[u8],
    format: DocumentFormat,
    limits: &IoLimits,
) -> Result<Document, IoError> {
    if format == DocumentFormat::Svg {
        return svg::read_svg(bytes, limits);
    }
    if format == DocumentFormat::Psd {
        return psd::read_psd(bytes, limits);
    }
    if format == DocumentFormat::Pen {
        return pen::read_pen(bytes, limits);
    }
    if format == DocumentFormat::Sketch {
        return sketch::read_sketch(bytes, limits);
    }
    if format == DocumentFormat::Drawio {
        return drawio::read_drawio(bytes, limits);
    }
    if format == DocumentFormat::Mermaid {
        return mermaid::read_mermaid(bytes, limits);
    }
    if format == DocumentFormat::Markdown {
        return spec::read_markdown(bytes, limits);
    }
    if format == DocumentFormat::Pdf || format == DocumentFormat::Pptx {
        return Err(IoError::UnsupportedFormat(format));
    }
    if format == DocumentFormat::Lottie {
        return lottie::read_lottie(bytes, limits);
    }
    if format == DocumentFormat::DotLottie {
        return lottie::read_dotlottie_bytes_with_limits(bytes, limits);
    }
    if format == DocumentFormat::DesignTokens {
        return dtcg::read(bytes, limits);
    }
    if format == DocumentFormat::Html {
        return html::read_html(bytes, limits);
    }
    if format == DocumentFormat::Jsx {
        return html::read_jsx_bytes_with_limits(bytes, limits);
    }
    let archive = FigArchive::read(bytes)?;
    fig::fig_archive_to_document(&archive, limits)
}
