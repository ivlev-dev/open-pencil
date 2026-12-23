//! Lottie JSON and dotLottie (`.lottie`) import and export.

mod archive;
mod motion;
mod read;
mod write;

use open_pencil_graph::Document;

use crate::{IoError, IoLimits};

/// Plugin-data key holding composition settings read from a Lottie file.
pub const LOTTIE_COMPOSITION_PLUGIN_KEY: &str = "lottie.composition";
/// Behavior identifier and action used for Lottie motion keyframes.
pub const LOTTIE_MOTION_BEHAVIOR_ID: &str = "lottie.motion";
/// Behavior action name carrying motion tracks.
pub const LOTTIE_MOTION_ACTION: &str = "motion";

/// Exports the document's first page as a Lottie JSON string with default limits.
pub fn export_lottie_json(document: &Document) -> Result<String, IoError> {
    export_lottie_json_with_limits(document, &IoLimits::default())
}

/// Exports the document's first page as a Lottie JSON string with explicit limits.
pub fn export_lottie_json_with_limits(
    document: &Document,
    limits: &IoLimits,
) -> Result<String, IoError> {
    write::export_json(document, limits)
}

/// Exports the document's first page as UTF-8 Lottie JSON bytes with default limits.
pub fn export_lottie_bytes(document: &Document) -> Result<Vec<u8>, IoError> {
    export_lottie_bytes_with_limits(document, &IoLimits::default())
}

/// Exports the document's first page as UTF-8 Lottie JSON bytes with explicit limits.
pub fn export_lottie_bytes_with_limits(
    document: &Document,
    limits: &IoLimits,
) -> Result<Vec<u8>, IoError> {
    write::export_json(document, limits).map(String::into_bytes)
}

/// Exports the document as a dotLottie `.lottie` ZIP package with default limits.
pub fn export_dotlottie(document: &Document) -> Result<Vec<u8>, IoError> {
    export_dotlottie_with_limits(document, &IoLimits::default())
}

/// Exports the document as a dotLottie `.lottie` ZIP package with explicit limits.
pub fn export_dotlottie_with_limits(
    document: &Document,
    limits: &IoLimits,
) -> Result<Vec<u8>, IoError> {
    archive::export(document, limits)
}

/// Reads a Lottie JSON document from bytes with default limits.
pub fn read_lottie_bytes(bytes: &[u8]) -> Result<Document, IoError> {
    read_lottie_bytes_with_limits(bytes, &IoLimits::default())
}

/// Reads a Lottie JSON document from bytes with explicit limits.
pub fn read_lottie_bytes_with_limits(bytes: &[u8], limits: &IoLimits) -> Result<Document, IoError> {
    read::read_json(bytes, limits)
}

/// Reads a dotLottie `.lottie` ZIP package from bytes with default limits.
pub fn read_dotlottie_bytes(bytes: &[u8]) -> Result<Document, IoError> {
    read_dotlottie_bytes_with_limits(bytes, &IoLimits::default())
}

/// Reads a dotLottie `.lottie` ZIP package from bytes with explicit limits.
pub fn read_dotlottie_bytes_with_limits(
    bytes: &[u8],
    limits: &IoLimits,
) -> Result<Document, IoError> {
    archive::read(bytes, limits)
}

pub(crate) fn read_lottie(bytes: &[u8], limits: &IoLimits) -> Result<Document, IoError> {
    read::read_json(bytes, limits)
}

pub(crate) fn write_lottie(document: &Document, limits: &IoLimits) -> Result<Vec<u8>, IoError> {
    write::export_json(document, limits).map(String::into_bytes)
}
