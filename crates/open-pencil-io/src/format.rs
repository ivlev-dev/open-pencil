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
    /// Sketch archive (`.sketch`).
    Sketch,
    /// draw.io diagram (`.drawio`).
    Drawio,
    /// Mermaid diagram (`.mmd`, `.mermaid`).
    Mermaid,
    /// SVG image (`.svg`).
    Svg,
    /// Adobe Photoshop document (`.psd` or `.psb`).
    Psd,
    /// PDF document (`.pdf`).
    Pdf,
    /// `PowerPoint` presentation (`.pptx`).
    Pptx,
    /// Lottie animation JSON (`.json`).
    Lottie,
    /// dotLottie animation package (`.lottie`).
    DotLottie,
    /// HTML document (`.html`, `.htm`).
    Html,
    /// JSX component source (`.jsx`, `.tsx`).
    Jsx,
    /// Markdown or DESIGN.md document (`.md`, `.markdown`, `.design-md`).
    Markdown,
    /// DTCG design tokens JSON (`.design-tokens`).
    DesignTokens,
    /// A format that has not been identified.
    Unknown,
}

/// Shorter alias matching the task's terminology.
pub type FigFormat = DocumentFormat;

impl DocumentFormat {
    /// Detects a format from a path or file name extension.
    #[must_use]
    pub fn from_path(path: impl AsRef<Path>) -> Option<Self> {
        let path = path.as_ref();
        if let Some(name) = path.file_name().and_then(|name| name.to_str()) {
            let lower = name.to_ascii_lowercase();
            if lower.ends_with(".drawio.png") || lower.ends_with(".drawio.svg") {
                return Some(Self::Drawio);
            }
        }
        path.extension()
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
            "drawio" | "dio" | "drawio.png" | "drawio.svg" => Self::Drawio,
            "mmd" | "mermaid" => Self::Mermaid,
            "svg" => Self::Svg,
            "psd" | "psb" => Self::Psd,
            "pdf" => Self::Pdf,
            "pptx" => Self::Pptx,
            "lottie" => Self::DotLottie,
            "html" | "htm" => Self::Html,
            "jsx" | "tsx" => Self::Jsx,
            "md" | "markdown" | "design-md" => Self::Markdown,
            "design-tokens" => Self::DesignTokens,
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
            Self::Mermaid => "mmd",
            Self::Svg => "svg",
            Self::Psd => "psd",
            Self::Pdf => "pdf",
            Self::Pptx => "pptx",
            Self::Lottie => "json",
            Self::DotLottie => "lottie",
            Self::Html => "html",
            Self::Jsx => "jsx",
            Self::Markdown => "md",
            Self::DesignTokens => "design-tokens",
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

    /// Whether this stage can read the format or write it as a `.fig` family container.
    #[must_use]
    pub const fn is_supported(self) -> bool {
        matches!(
            self,
            Self::Fig
                | Self::Jam
                | Self::Deck
                | Self::Svg
                | Self::Psd
                | Self::Pen
                | Self::Sketch
                | Self::Drawio
                | Self::Mermaid
                | Self::Markdown
                | Self::Pdf
                | Self::Pptx
                | Self::Lottie
                | Self::DotLottie
                | Self::DesignTokens
                | Self::Html
                | Self::Jsx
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
            if contains_near_ends(bytes, b"ppt/presentation.xml") {
                return Self::Pptx;
            }
            if contains_near_ends(bytes, b"animations/")
                && contains_near_ends(bytes, b"manifest.json")
            {
                return Self::DotLottie;
            }
            return Self::Unknown;
        }
        if bytes.starts_with(b"\x89PNG\r\n\x1a\n") && contains(bytes, b"mxfile") {
            return Self::Drawio;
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
                && contains_near_ends(bytes, b"<svg"))
        {
            if contains(bytes, b"mxfile") {
                return Self::Drawio;
            }
            return Self::Svg;
        }
        if bytes.starts_with(b"<mxfile") || contains(head, b"<mxfile") {
            return Self::Drawio;
        }
        if trimmed.starts_with(b"<!DOCTYPE html")
            || trimmed.starts_with(b"<!doctype html")
            || trimmed.starts_with(b"<html")
            || trimmed.starts_with(b"<HTML")
        {
            return Self::Html;
        }
        if let Ok(text) = std::str::from_utf8(trimmed)
            && (text.contains("className=")
                || text.contains("style={{")
                || text.starts_with("export ")
                || text.contains("export default function"))
        {
            return Self::Jsx;
        }
        if trimmed.starts_with(b"<")
            && let Ok(text) = std::str::from_utf8(trimmed)
            && text.contains('>')
        {
            return Self::Html;
        }
        if trimmed.starts_with(b"{")
            && contains_near_ends(bytes, b"\"$value\"")
            && (contains_near_ends(bytes, b"\"$type\"")
                || contains_near_ends(bytes, b"\"$description\""))
        {
            return Self::DesignTokens;
        }
        if trimmed.starts_with(b"{")
            && contains_near_ends(bytes, b"\"v\"")
            && contains_near_ends(bytes, b"\"layers\"")
            && (contains_near_ends(bytes, b"\"fr\"")
                || contains_near_ends(bytes, b"\"ip\"")
                || contains_near_ends(bytes, b"\"w\""))
        {
            return Self::Lottie;
        }
        if trimmed.starts_with(b"{")
            && contains(head, b"\"children\"")
            && contains(head, b"\"type\"")
            && (contains(head, b"\"version\"")
                || contains(head, b"\"variables\"")
                || contains(head, b"\"themes\"")
                || contains(head, b"\"fonts\""))
        {
            return Self::Pen;
        }
        if crate::mermaid::detect_bytes(bytes) {
            return Self::Mermaid;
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
            Self::Mermaid => "mermaid",
            Self::Svg => "svg",
            Self::Psd => "psd",
            Self::Pdf => "pdf",
            Self::Pptx => "pptx",
            Self::Lottie => "lottie",
            Self::DotLottie => "dotlottie",
            Self::Html => "html",
            Self::Jsx => "jsx",
            Self::Markdown => "markdown",
            Self::DesignTokens => "design-tokens",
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
