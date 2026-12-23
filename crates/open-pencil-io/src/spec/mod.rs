mod bundle;
pub(crate) mod design;
mod markdown;
mod yaml;

pub use bundle::{
    SPEC_BUNDLE_ARCHIVE_FORMAT, SPEC_BUNDLE_FORMAT, SpecBundle, SpecBundleArchive, SpecBundleRow,
    SpecBundleTable, SpecBundleValue, export_spec_bundle, export_spec_bundle_json,
    export_spec_bundle_json_with_limits, export_spec_bundle_with_limits,
    export_spec_bundle_with_preview, read_spec_bundle, read_spec_bundle_archive,
    read_spec_bundle_with_limits, spec_bundle_to_document, spec_bundle_to_document_with_limits,
};
pub use design::{
    DesignMarkdown, DesignTokenSections, export_design_markdown, parse_design_markdown,
};
pub use markdown::MarkdownBlock;

use open_pencil_graph::Document;

use crate::{IoError, IoLimits};

pub fn read_design_markdown_bytes(bytes: &[u8]) -> Result<Document, IoError> {
    read_design_markdown_bytes_with_limits(bytes, &IoLimits::default())
}

pub fn read_design_markdown_bytes_with_limits(
    bytes: &[u8],
    limits: &IoLimits,
) -> Result<Document, IoError> {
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
    design::read_design_markdown(bytes, limits)
}

pub fn design_markdown_to_document(markdown: &str) -> Result<Document, IoError> {
    design_markdown_to_document_with_limits(markdown, &IoLimits::default())
}

pub fn design_markdown_to_document_with_limits(
    markdown: &str,
    limits: &IoLimits,
) -> Result<Document, IoError> {
    if markdown.is_empty() {
        return Err(IoError::EmptyInput);
    }
    let actual = u64::try_from(markdown.len()).unwrap_or(u64::MAX);
    if actual > limits.max_input_bytes {
        return Err(IoError::InputTooLarge {
            actual,
            limit: limits.max_input_bytes,
        });
    }
    design::design_markdown_to_document_with_limits(markdown, limits)
}

pub fn parse_design_markdown_with_limits(
    markdown: &str,
    limits: &IoLimits,
) -> Result<DesignMarkdown, IoError> {
    if markdown.is_empty() {
        return Err(IoError::EmptyInput);
    }
    let actual = u64::try_from(markdown.len()).unwrap_or(u64::MAX);
    if actual > limits.max_input_bytes {
        return Err(IoError::InputTooLarge {
            actual,
            limit: limits.max_input_bytes,
        });
    }
    design::parse_design_markdown_with_limits(markdown, limits)
}

pub fn export_design_markdown_with_limits(
    document: &Document,
    limits: &IoLimits,
) -> Result<String, IoError> {
    design::export_design_markdown_with_limits(document, limits)
}

pub(crate) fn read_markdown(bytes: &[u8], limits: &IoLimits) -> Result<Document, IoError> {
    read_design_markdown_bytes_with_limits(bytes, limits)
}

pub(crate) fn write_markdown(document: &Document, limits: &IoLimits) -> Result<Vec<u8>, IoError> {
    export_design_markdown_with_limits(document, limits).map(String::into_bytes)
}
