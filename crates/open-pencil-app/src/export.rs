//! Document export used by the IPC server and interactive export commands.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use open_pencil_graph::{Color, Document, NodeId};
use open_pencil_io::DocumentFormat;
use open_pencil_tools::{
    DEFAULT_MAX_RENDER_PIXELS, PathPolicy, RenderOptions, ToolError, render_document_png,
    resolve_page_arg, write_atomic,
};

use crate::error::AppError;

static EXPORT_COUNTER: AtomicU64 = AtomicU64::new(1);

/// Result of one export.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExportOutput {
    /// Resolved path written to disk.
    pub path: PathBuf,
    /// Canonical format name.
    pub format: String,
    /// Number of bytes written.
    pub bytes: usize,
}

/// Supported export format descriptor.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExportFormat {
    /// `PNG` raster image.
    Png,
    /// `SVG` vector markup.
    Svg,
    /// `PDF` document.
    Pdf,
    /// Lottie JSON animation.
    Lottie,
    /// dotLottie archive.
    DotLottie,
    /// `PowerPoint` presentation.
    Pptx,
    /// Markdown or DESIGN.md specification.
    Markdown,
    /// `FigJam` board.
    Jam,
    /// Figma Slides deck.
    Deck,
    /// Figma design file.
    Fig,
    /// DTCG design tokens JSON.
    DesignTokens,
    /// Standalone HTML document.
    Html,
    /// CSS stylesheet for class-based HTML.
    Css,
    /// HTML using Tailwind utility classes.
    Tailwind,
    /// JSX components with inline styles.
    Jsx,
    /// JSX components using Tailwind utility classes.
    TailwindJsx,
}

impl ExportFormat {
    /// Parses a format name or alias.
    pub fn parse(value: &str) -> Option<Self> {
        let normalized = value.trim().to_ascii_lowercase();
        match normalized.as_str() {
            "png" => Some(Self::Png),
            "svg" => Some(Self::Svg),
            "pdf" => Some(Self::Pdf),
            "lottie" | "json" => Some(Self::Lottie),
            "dotlottie" | "lottie-package" => Some(Self::DotLottie),
            "pptx" => Some(Self::Pptx),
            "markdown" | "md" | "design-md" => Some(Self::Markdown),
            "jam" => Some(Self::Jam),
            "deck" => Some(Self::Deck),
            "fig" => Some(Self::Fig),
            "dtcg" | "design-tokens" | "tokens" => Some(Self::DesignTokens),
            "html" => Some(Self::Html),
            "css" => Some(Self::Css),
            "tailwind" => Some(Self::Tailwind),
            "jsx" => Some(Self::Jsx),
            "tailwind-jsx" => Some(Self::TailwindJsx),
            _ => None,
        }
    }

    /// Canonical lowercase format name.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::Png => "png",
            Self::Svg => "svg",
            Self::Pdf => "pdf",
            Self::Lottie => "lottie",
            Self::DotLottie => "dotlottie",
            Self::Pptx => "pptx",
            Self::Markdown => "markdown",
            Self::Jam => "jam",
            Self::Deck => "deck",
            Self::Fig => "fig",
            Self::DesignTokens => "dtcg",
            Self::Html => "html",
            Self::Css => "css",
            Self::Tailwind => "tailwind",
            Self::Jsx => "jsx",
            Self::TailwindJsx => "tailwind-jsx",
        }
    }

    /// File extension used for default output names.
    #[must_use]
    pub const fn extension(self) -> &'static str {
        match self {
            Self::Png => "png",
            Self::Svg => "svg",
            Self::Pdf => "pdf",
            Self::Lottie => "json",
            Self::DotLottie => "lottie",
            Self::Pptx => "pptx",
            Self::Markdown => "md",
            Self::Jam => "jam",
            Self::Deck => "deck",
            Self::Fig => "fig",
            Self::DesignTokens => "design-tokens",
            Self::Html => "html",
            Self::Css => "css",
            Self::Tailwind => "html",
            Self::Jsx => "jsx",
            Self::TailwindJsx => "jsx",
        }
    }

    /// Document format used by the IO layer, when not raster.
    #[must_use]
    pub const fn document_format(self) -> Option<DocumentFormat> {
        match self {
            Self::Png => None,
            Self::Svg => Some(DocumentFormat::Svg),
            Self::Pdf => Some(DocumentFormat::Pdf),
            Self::Lottie => Some(DocumentFormat::Lottie),
            Self::DotLottie => Some(DocumentFormat::DotLottie),
            Self::Pptx => Some(DocumentFormat::Pptx),
            Self::Markdown => Some(DocumentFormat::Markdown),
            Self::Jam => Some(DocumentFormat::Jam),
            Self::Deck => Some(DocumentFormat::Deck),
            Self::Fig => Some(DocumentFormat::Fig),
            Self::DesignTokens => Some(DocumentFormat::DesignTokens),
            Self::Html => Some(DocumentFormat::Html),
            Self::Css | Self::Tailwind | Self::Jsx | Self::TailwindJsx => None,
        }
    }
}

/// Exports a document to `path`, or to a fresh temporary path when omitted.
pub fn export_document(
    document: &Document,
    format: &str,
    path: Option<&Path>,
    current_page: Option<NodeId>,
    page: Option<&str>,
) -> Result<ExportOutput, AppError> {
    let format = ExportFormat::parse(format)
        .ok_or_else(|| AppError::Message(format!("Unsupported export format: {format}")))?;
    let resolved = match path {
        Some(path) => PathPolicy::explicit()
            .resolve_write(&path.to_string_lossy())
            .map_err(|error| tool_error(&error))?,
        None => default_export_path(&format),
    };
    let page_id =
        resolve_page_arg(document, current_page, page).map_err(|error| tool_error(&error))?;
    let bytes = encode_export(document, format, page_id)?;
    write_atomic(&resolved, &bytes).map_err(|error| tool_error(&error))?;
    Ok(ExportOutput {
        path: resolved,
        format: format.name().to_owned(),
        bytes: bytes.len(),
    })
}

fn encode_export(
    document: &Document,
    format: ExportFormat,
    page: NodeId,
) -> Result<Vec<u8>, AppError> {
    if format == ExportFormat::Png {
        let options = RenderOptions {
            page,
            node: None,
            scale: 1.0,
            background: Color::TRANSPARENT,
            max_pixels: DEFAULT_MAX_RENDER_PIXELS,
        };
        return render_document_png(document, &options)
            .map(|rendered| rendered.png)
            .map_err(|error| tool_error(&error));
    }
    if format == ExportFormat::Svg {
        let options = open_pencil_io::SvgExportOptions {
            page: Some(open_pencil_io::SvgPageSelector::Id(page)),
            ..open_pencil_io::SvgExportOptions::default()
        };
        return open_pencil_io::export_svg(document, &options)
            .map(String::into_bytes)
            .map_err(AppError::from);
    }
    match format {
        ExportFormat::Css => {
            return open_pencil_io::export_css(document)
                .map(String::into_bytes)
                .map_err(AppError::from);
        }
        ExportFormat::Tailwind => {
            return open_pencil_io::export_tailwind(document)
                .map(String::into_bytes)
                .map_err(AppError::from);
        }
        ExportFormat::Jsx => {
            return open_pencil_io::export_jsx(document)
                .map(String::into_bytes)
                .map_err(AppError::from);
        }
        ExportFormat::TailwindJsx => {
            return open_pencil_io::export_tailwind_jsx(document)
                .map(String::into_bytes)
                .map_err(AppError::from);
        }
        _ => {}
    }
    let document_format = format.document_format().ok_or_else(|| {
        AppError::Message(format!("Unsupported export format: {}", format.name()))
    })?;
    open_pencil_io::write_document_as(document, document_format).map_err(AppError::from)
}

fn default_export_path(format: &ExportFormat) -> PathBuf {
    let counter = EXPORT_COUNTER.fetch_add(1, Ordering::Relaxed);
    std::env::temp_dir().join(format!(
        "open-pencil-export-{}-{counter}.{}",
        std::process::id(),
        format.extension()
    ))
}

fn tool_error(error: &ToolError) -> AppError {
    AppError::Message(error.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use open_pencil_graph::{DocumentKind, NodeKind, Paint, Transform};

    fn sample() -> Document {
        let mut document = Document::new_named(DocumentKind::Design, "Export");
        let page = document.default_page().unwrap();
        let mut tx = document.transaction();
        let id = tx
            .create_node(Some(page), NodeKind::Rectangle, "Box")
            .unwrap();
        tx.set_transform(id, Transform::new(0.0, 0.0, 40.0, 30.0))
            .unwrap();
        tx.set_fills(id, vec![Paint::solid(Color::from_rgb8(255, 0, 0))])
            .unwrap();
        tx.commit().unwrap();
        document
    }

    #[test]
    fn parses_supported_formats_and_aliases() {
        for name in [
            "png",
            "svg",
            "pdf",
            "lottie",
            "lottie-package",
            "pptx",
            "md",
            "markdown",
            "jam",
            "html",
            "css",
            "tailwind",
            "jsx",
            "tailwind-jsx",
            "deck",
            "fig",
            "dtcg",
            "tokens",
            "design-tokens",
        ] {
            assert!(ExportFormat::parse(name).is_some(), "missing {name}");
        }
        assert!(ExportFormat::parse("bmp").is_none());
    }

    #[test]
    fn exports_png_and_svg_to_explicit_paths() {
        let document = sample();
        let dir = tempfile::tempdir().unwrap();
        let png = dir.path().join("out.png");
        let result = export_document(&document, "png", Some(&png), None, None).unwrap();
        assert_eq!(
            result.bytes,
            usize::try_from(std::fs::metadata(&png).unwrap().len()).unwrap()
        );
        assert!(std::fs::read(&png).unwrap().starts_with(b"\x89PNG"));
        let svg = dir.path().join("out.svg");
        let result = export_document(&document, "svg", Some(&svg), None, None).unwrap();
        assert!(result.bytes > 0);
        let text = std::fs::read_to_string(&svg).unwrap();
        assert!(text.contains("<svg"));
    }

    #[test]
    fn rejects_unknown_formats_and_missing_parents() {
        let document = sample();
        assert!(export_document(&document, "bmp", None, None, None).is_err());
        let missing = Path::new("/definitely/missing/export.png");
        assert!(export_document(&document, "png", Some(missing), None, None).is_err());
    }
}
