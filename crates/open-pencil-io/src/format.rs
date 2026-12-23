//! Document format identification and detection.

use core::fmt;
use std::path::Path;

use open_pencil_fig::Kind;
use open_pencil_graph::DocumentKind;

/// A document container format understood or reserved by the IO layer.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum DocumentFormat {
    /// Figma design file (`.fig`).
    Fig,
    /// `FigJam` board (`.jam`).
    Jam,
    /// Figma Slides deck (`.deck`).
    Deck,
    /// Pencil.dev document (`.pen`), reserved for a later stage.
    Pen,
    /// Sketch archive (`.sketch`), reserved for a later stage.
    Sketch,
    /// draw.io diagram (`.drawio`), reserved for a later stage.
    Drawio,
    /// SVG image (`.svg`).
    Svg,
    /// Adobe Photoshop document (`.psd` or `.psb`).
    Psd,
    /// PDF document (`.pdf`), reserved for a later stage.
    Pdf,
    /// `PowerPoint` presentation (`.pptx`), reserved for a later stage.
    Pptx,
    /// Lottie animation (`.json`/`.lottie`), reserved for a later stage.
    Lottie,
    /// HTML document (`.html`), reserved for a later stage.
    Html,
    /// Markdown document (`.md`), reserved for a later stage.
    Markdown,
    /// A format that has not been identified.
    Unknown,
}

/// Shorter alias matching the task's terminology.
pub type FigFormat = DocumentFormat;

impl DocumentFormat {
    /// Detects a format from a path or file name extension.
    #[must_use]
    pub fn from_path(path: impl AsRef<Path>) -> Option<Self> {
        path.as_ref()
            .extension()
            .and_then(|extension| extension.to_str())
            .and_then(Self::from_extension)
    }

    /// Detects a format from an extension without the leading dot, case-insensitively.
    #[must_use]
    pub fn from_extension(extension: &str) -> Option<Self> {
        let extension = extension.trim_start_matches('.').to_ascii_lowercase();
        let format = match extension.as_str() {
            "fig" => Self::Fig,
            "jam" => Self::Jam,
            "deck" => Self::Deck,
            "pen" => Self::Pen,
            "sketch" => Self::Sketch,
            "drawio" | "dio" => Self::Drawio,
            "svg" => Self::Svg,
            "psd" | "psb" => Self::Psd,
            "pdf" => Self::Pdf,
            "pptx" => Self::Pptx,
            "lottie" => Self::Lottie,
            "html" | "htm" => Self::Html,
            "md" | "markdown" | "design-md" | "design-tokens" => Self::Markdown,
            _ => return None,
        };
        Some(format)
    }

    /// The canonical extension for this format.
    #[must_use]
    pub const fn extension(self) -> &'static str {
        match self {
            Self::Fig => "fig",
            Self::Jam => "jam",
            Self::Deck => "deck",
            Self::Pen => "pen",
            Self::Sketch => "sketch",
            Self::Drawio => "drawio",
            Self::Svg => "svg",
            Self::Psd => "psd",
            Self::Pdf => "pdf",
            Self::Pptx => "pptx",
            Self::Lottie => "lottie",
            Self::Html => "html",
            Self::Markdown => "md",
            Self::Unknown => "bin",
        }
    }

    /// The `.fig` family canvas kind for this format, if it belongs to that family.
    #[must_use]
    pub const fn fig_kind(self) -> Option<Kind> {
        match self {
            Self::Fig => Some(Kind::Design),
            Self::Jam => Some(Kind::Board),
            Self::Deck => Some(Kind::Slides),
            _ => None,
        }
    }

    /// The format for a `.fig` family canvas kind.
    #[must_use]
    pub const fn from_fig_kind(kind: Kind) -> Self {
        match kind {
            Kind::Design => Self::Fig,
            Kind::Board => Self::Jam,
            Kind::Slides => Self::Deck,
        }
    }

    /// The document kind carried by this format, if it is a supported document container.
    #[must_use]
    pub const fn document_kind(self) -> Option<DocumentKind> {
        match self {
            Self::Fig => Some(DocumentKind::Design),
            Self::Jam => Some(DocumentKind::Board),
            Self::Deck => Some(DocumentKind::Slides),
            _ => None,
        }
    }

    /// The format matching a document kind.
    #[must_use]
    pub const fn from_document_kind(kind: DocumentKind) -> Self {
        match kind {
            DocumentKind::Design => Self::Fig,
            DocumentKind::Board => Self::Jam,
            DocumentKind::Slides => Self::Deck,
        }
    }

    /// Whether this stage can read and write the format.
    #[must_use]
    pub const fn is_supported(self) -> bool {
        matches!(
            self,
            Self::Fig | Self::Jam | Self::Deck | Self::Svg | Self::Psd
        )
    }

    /// Detects the format from magic bytes: a bare `fig-kiwi`/`fig-jam.`/`fig-deck` canvas header,
    /// a zip archive holding one of them, or a few unmistakable foreign signatures.
    ///
    /// The detection is best-effort and never panics or allocates.
    #[must_use]
    pub fn detect(bytes: &[u8]) -> Self {
        if let Some(kind) = bare_canvas_kind(bytes) {
            return Self::from_fig_kind(kind);
        }
        if bytes.starts_with(b"PK\x03\x04") || bytes.starts_with(b"PK\x05\x06") {
            // A bare canvas inside a zipped archive is stored uncompressed by our writer and by
            // Figma's; look for its header near the entry headers or the central directory so a
            // huge hostile input cannot make detection scan the whole buffer repeatedly.
            for (needle, format) in [
                (b"fig-kiwi".as_slice(), Self::Fig),
                (b"fig-jam.".as_slice(), Self::Jam),
                (b"fig-deck".as_slice(), Self::Deck),
            ] {
                if contains_near_ends(bytes, needle) {
                    return format;
                }
            }
            if contains_near_ends(bytes, b"sketch/") || contains_near_ends(bytes, b"document.json")
            {
                return Self::Sketch;
            }
            return Self::Unknown;
        }
        let head = bytes.get(..bytes.len().min(4096)).unwrap_or(bytes);
        if bytes.starts_with(b"8BPS")
            && bytes
                .get(4..6)
                .is_some_and(|version| matches!(version, [0, 1] | [0, 2]))
        {
            return Self::Psd;
        }
        if bytes.starts_with(b"%PDF-") {
            return Self::Pdf;
        }
        let trimmed = trim_xml_prefix(head);
        if trimmed.starts_with(b"<svg")
            || ((trimmed.starts_with(b"<?xml")
                || trimmed.starts_with(b"<!--")
                || trimmed.starts_with(b"<!DOCTYPE svg"))
                && contains(head, b"<svg"))
        {
            return Self::Svg;
        }
        if bytes.starts_with(b"<mxfile") || contains(head, b"<mxfile") {
            return Self::Drawio;
        }
        if bytes.starts_with(b"<!DOCTYPE html") || bytes.starts_with(b"<html") {
            return Self::Html;
        }
        Self::Unknown
    }
}

impl fmt::Display for DocumentFormat {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(match self {
            Self::Fig => "fig",
            Self::Jam => "jam",
            Self::Deck => "deck",
            Self::Pen => "pen",
            Self::Sketch => "sketch",
            Self::Drawio => "drawio",
            Self::Svg => "svg",
            Self::Psd => "psd",
            Self::Pdf => "pdf",
            Self::Pptx => "pptx",
            Self::Lottie => "lottie",
            Self::Html => "html",
            Self::Markdown => "markdown",
            Self::Unknown => "unknown",
        })
    }
}

fn bare_canvas_kind(bytes: &[u8]) -> Option<Kind> {
    match bytes.get(..8)? {
        b"fig-kiwi" => Some(Kind::Design),
        b"fig-jam." => Some(Kind::Board),
        b"fig-deck" => Some(Kind::Slides),
        _ => None,
    }
}

fn contains(haystack: &[u8], needle: &[u8]) -> bool {
    !needle.is_empty()
        && haystack.len() >= needle.len()
        && haystack
            .windows(needle.len())
            .any(|window| window == needle)
}

fn trim_xml_prefix(bytes: &[u8]) -> &[u8] {
    let mut bytes = bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(bytes);
    while let Some((first, rest)) = bytes.split_first()
        && first.is_ascii_whitespace()
    {
        bytes = rest;
    }
    bytes
}

fn contains_near_ends(bytes: &[u8], needle: &[u8]) -> bool {
    const WINDOW: usize = 64 * 1024;
    let head = bytes.get(..bytes.len().min(WINDOW)).unwrap_or(bytes);
    if contains(head, needle) {
        return true;
    }
    if bytes.len() > WINDOW
        && let Some(tail) = bytes.get(bytes.len() - WINDOW..)
        && contains(tail, needle)
    {
        return true;
    }
    false
}
