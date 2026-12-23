//! W3C Design Tokens Community Group (DTCG) JSON import and export.

mod export;
mod import;

use open_pencil_graph::Document;

use crate::{IoError, IoLimits};

/// Exports document variables as DTCG JSON with default limits.
pub fn export_dtcg_tokens(document: &Document) -> Result<String, IoError> {
    export_dtcg_tokens_with_limits(document, &IoLimits::default())
}

/// Exports document variables as DTCG JSON with explicit limits.
pub fn export_dtcg_tokens_with_limits(
    document: &Document,
    limits: &IoLimits,
) -> Result<String, IoError> {
    export::export(document, limits)
}

/// Imports DTCG JSON from text or bytes with default limits.
pub fn import_dtcg_tokens(input: impl AsRef<[u8]>) -> Result<Document, IoError> {
    import_dtcg_tokens_with_limits(input, &IoLimits::default())
}

/// Imports DTCG JSON from text or bytes with explicit limits.
pub fn import_dtcg_tokens_with_limits(
    input: impl AsRef<[u8]>,
    limits: &IoLimits,
) -> Result<Document, IoError> {
    import::import(input.as_ref(), limits)
}

/// Reads a DTCG JSON file from bytes with default limits.
pub fn read_dtcg_tokens_bytes(bytes: &[u8]) -> Result<Document, IoError> {
    read_dtcg_tokens_bytes_with_limits(bytes, &IoLimits::default())
}

/// Reads a DTCG JSON file from bytes with explicit limits.
pub fn read_dtcg_tokens_bytes_with_limits(
    bytes: &[u8],
    limits: &IoLimits,
) -> Result<Document, IoError> {
    import::import(bytes, limits)
}

pub(crate) fn read(bytes: &[u8], limits: &IoLimits) -> Result<Document, IoError> {
    import::import(bytes, limits)
}

pub(crate) fn write(document: &Document, limits: &IoLimits) -> Result<Vec<u8>, IoError> {
    export::export(document, limits).map(String::into_bytes)
}
