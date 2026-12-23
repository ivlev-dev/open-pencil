//! HTML, CSS, Tailwind, and JSX import and export.

mod capture;
mod export;
mod import;
mod jsx;
mod style;
mod tailwind;

use open_pencil_graph::Document;

use crate::{IoError, IoLimits};

pub(crate) use import::{HtmlImportOptions, read_html};

/// Exports the default page as an HTML fragment with inline styles.
pub fn export_html(document: &Document) -> Result<String, IoError> {
    export_html_with_limits(document, &IoLimits::default())
}

/// Exports the default page as an HTML fragment with explicit limits.
pub fn export_html_with_limits(document: &Document, limits: &IoLimits) -> Result<String, IoError> {
    export::export_html(document, limits)
}

/// Exports the default page as a CSS stylesheet for class-based HTML.
pub fn export_css(document: &Document) -> Result<String, IoError> {
    export_css_with_limits(document, &IoLimits::default())
}

/// Exports the default page as a CSS stylesheet with explicit limits.
pub fn export_css_with_limits(document: &Document, limits: &IoLimits) -> Result<String, IoError> {
    export::export_css(document, limits)
}

/// Exports the default page as a standalone HTML document with a `<style>` block.
pub fn export_html_document(document: &Document) -> Result<String, IoError> {
    export_html_document_with_limits(document, &IoLimits::default())
}

/// Exports the default page as a standalone HTML document with explicit limits.
pub fn export_html_document_with_limits(
    document: &Document,
    limits: &IoLimits,
) -> Result<String, IoError> {
    export::export_html_document(document, limits)
}

/// Exports the default page as HTML using Tailwind utility classes.
pub fn export_tailwind(document: &Document) -> Result<String, IoError> {
    export_tailwind_with_limits(document, &IoLimits::default())
}

/// Exports the default page as Tailwind-classed HTML with explicit limits.
pub fn export_tailwind_with_limits(
    document: &Document,
    limits: &IoLimits,
) -> Result<String, IoError> {
    export::export_tailwind(document, limits)
}

/// Exports the default page as JSX components and a design root.
pub fn export_jsx(document: &Document) -> Result<String, IoError> {
    export_jsx_with_limits(document, &IoLimits::default())
}

/// Exports the default page as JSX with explicit limits.
pub fn export_jsx_with_limits(document: &Document, limits: &IoLimits) -> Result<String, IoError> {
    export::export_jsx(document, limits)
}

/// Exports the default page as JSX using Tailwind utility classes.
pub fn export_tailwind_jsx(document: &Document) -> Result<String, IoError> {
    export_tailwind_jsx_with_limits(document, &IoLimits::default())
}

/// Exports the default page as Tailwind-classed JSX with explicit limits.
pub fn export_tailwind_jsx_with_limits(
    document: &Document,
    limits: &IoLimits,
) -> Result<String, IoError> {
    export::export_tailwind_jsx(document, limits)
}

/// Reads an HTML document into a design document.
pub fn read_html_bytes(bytes: &[u8]) -> Result<Document, IoError> {
    read_html_bytes_with_limits(bytes, &IoLimits::default())
}

/// Reads an HTML document with explicit limits.
pub fn read_html_bytes_with_limits(bytes: &[u8], limits: &IoLimits) -> Result<Document, IoError> {
    crate::check_input(bytes, limits)?;
    read_html(bytes, limits)
}

/// Alias for [`read_html_bytes`].
pub fn from_html_bytes(bytes: &[u8]) -> Result<Document, IoError> {
    read_html_bytes(bytes)
}

/// Alias for [`read_html_bytes_with_limits`].
pub fn from_html_bytes_with_limits(bytes: &[u8], limits: &IoLimits) -> Result<Document, IoError> {
    read_html_bytes_with_limits(bytes, limits)
}

/// Converts HTML text into a design document.
pub fn html_to_document(html: &str) -> Result<Document, IoError> {
    import::import_html(html, &IoLimits::default())
}

/// Imports HTML text into a design document.
pub fn import_html(html: &str) -> Result<Document, IoError> {
    html_to_document(html)
}

/// Imports HTML text into a design document with explicit limits.
pub fn import_html_with_limits(html: &str, limits: &IoLimits) -> Result<Document, IoError> {
    import::import_html(html, limits)
}

/// Alias for [`import_html`].
pub fn from_html(html: &str) -> Result<Document, IoError> {
    html_to_document(html)
}

/// Alias for [`import_html_with_limits`].
pub fn from_html_with_limits(html: &str, limits: &IoLimits) -> Result<Document, IoError> {
    import::import_html(html, limits)
}

/// Reads HTML bytes into a design document.
pub fn read_html_document_bytes(bytes: &[u8]) -> Result<Document, IoError> {
    read_html_bytes(bytes)
}

/// Reads HTML bytes into a design document with explicit limits.
pub fn read_html_document_bytes_with_limits(
    bytes: &[u8],
    limits: &IoLimits,
) -> Result<Document, IoError> {
    read_html_bytes_with_limits(bytes, limits)
}

/// Converts HTML text into a design document with explicit limits.
pub fn html_to_document_with_css(html: &str, css: &str) -> Result<Document, IoError> {
    html_to_document_with_css_and_limits(html, css, &IoLimits::default())
}

/// Converts HTML text and CSS into a design document with explicit limits.
pub fn html_to_document_with_css_and_limits(
    html: &str,
    css: &str,
    limits: &IoLimits,
) -> Result<Document, IoError> {
    let options = HtmlImportOptions {
        css_text: Some(css),
        ..HtmlImportOptions::default()
    };
    import::import_html_with_options(html, limits, &options)
}

/// Converts HTML text into a design document with explicit limits.
pub fn html_to_document_with_limits(html: &str, limits: &IoLimits) -> Result<Document, IoError> {
    import::import_html(html, limits)
}

/// Converts HTML with Tailwind utility classes into a design document.
pub fn tailwind_html_to_document(html: &str, classes: &[String]) -> Result<Document, IoError> {
    tailwind_html_to_document_with_limits(html, classes, &IoLimits::default())
}

/// Converts HTML with Tailwind utility classes using explicit limits.
pub fn tailwind_html_to_document_with_limits(
    html: &str,
    classes: &[String],
    limits: &IoLimits,
) -> Result<Document, IoError> {
    import::import_tailwind_html(html, classes, limits)
}

/// Converts JSX text into a design document.
pub fn jsx_to_document(jsx: &str) -> Result<Document, IoError> {
    jsx_to_document_with_limits(jsx, &IoLimits::default())
}

/// Converts JSX text into a design document with explicit limits.
pub fn jsx_to_document_with_limits(jsx: &str, limits: &IoLimits) -> Result<Document, IoError> {
    import::import_jsx(jsx, limits)
}

/// Converts JSX with Tailwind utility classes into a design document.
pub fn tailwind_jsx_to_document(jsx: &str, classes: &[String]) -> Result<Document, IoError> {
    tailwind_jsx_to_document_with_limits(jsx, classes, &IoLimits::default())
}

/// Converts JSX with Tailwind utility classes using explicit limits.
pub fn tailwind_jsx_to_document_with_limits(
    jsx: &str,
    classes: &[String],
    limits: &IoLimits,
) -> Result<Document, IoError> {
    import::import_tailwind_jsx(jsx, classes, limits)
}

/// Writes the default page as an HTML document.
pub fn write_html_bytes(document: &Document) -> Result<Vec<u8>, IoError> {
    export_html_document(document).map(String::into_bytes)
}

/// Writes the default page as an HTML document with explicit limits.
pub fn write_html_bytes_with_limits(
    document: &Document,
    limits: &IoLimits,
) -> Result<Vec<u8>, IoError> {
    export_html_document_with_limits(document, limits).map(String::into_bytes)
}

/// Alias for [`write_html_bytes`].
pub fn to_html_bytes(document: &Document) -> Result<Vec<u8>, IoError> {
    write_html_bytes(document)
}

/// Writes the default page as a CSS stylesheet.
pub fn write_css_bytes(document: &Document) -> Result<Vec<u8>, IoError> {
    export_css(document).map(String::into_bytes)
}

/// Writes the default page as Tailwind HTML.
pub fn write_tailwind_bytes(document: &Document) -> Result<Vec<u8>, IoError> {
    export_tailwind(document).map(String::into_bytes)
}

/// Writes the default page as JSX.
pub fn write_jsx_bytes(document: &Document) -> Result<Vec<u8>, IoError> {
    export_jsx(document).map(String::into_bytes)
}

/// Writes the default page as JSX with explicit limits.
pub fn write_jsx_bytes_with_limits(
    document: &Document,
    limits: &IoLimits,
) -> Result<Vec<u8>, IoError> {
    export_jsx_with_limits(document, limits).map(String::into_bytes)
}

/// Reads JSX source into a design document.
pub fn read_jsx_bytes(bytes: &[u8]) -> Result<Document, IoError> {
    read_jsx_bytes_with_limits(bytes, &IoLimits::default())
}

/// Reads JSX source with explicit limits.
pub fn read_jsx_bytes_with_limits(bytes: &[u8], limits: &IoLimits) -> Result<Document, IoError> {
    crate::check_input(bytes, limits)?;
    let text = std::str::from_utf8(bytes).map_err(|_| IoError::InvalidJsx("JSX is not UTF-8"))?;
    jsx_to_document_with_limits(text, limits)
}

/// Alias for [`read_jsx_bytes`].
pub fn from_jsx_bytes(bytes: &[u8]) -> Result<Document, IoError> {
    read_jsx_bytes(bytes)
}

/// Writes the default page as Tailwind JSX.
pub fn write_tailwind_jsx_bytes(document: &Document) -> Result<Vec<u8>, IoError> {
    export_tailwind_jsx(document).map(String::into_bytes)
}

/// Writes the default page as Tailwind JSX with explicit limits.
pub fn write_tailwind_jsx_bytes_with_limits(
    document: &Document,
    limits: &IoLimits,
) -> Result<Vec<u8>, IoError> {
    export_tailwind_jsx_with_limits(document, limits).map(String::into_bytes)
}

/// Writes the default page as CSS with explicit limits.
pub fn write_css_bytes_with_limits(
    document: &Document,
    limits: &IoLimits,
) -> Result<Vec<u8>, IoError> {
    export_css_with_limits(document, limits).map(String::into_bytes)
}

/// Writes the default page as Tailwind HTML with explicit limits.
pub fn write_tailwind_bytes_with_limits(
    document: &Document,
    limits: &IoLimits,
) -> Result<Vec<u8>, IoError> {
    export_tailwind_with_limits(document, limits).map(String::into_bytes)
}
