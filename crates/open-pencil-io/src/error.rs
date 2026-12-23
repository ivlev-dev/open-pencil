//! Errors returned by the IO layer.

use open_pencil_fig::{Error as FigError, WriteError};
use open_pencil_graph::DocumentError;
use thiserror::Error;

use crate::DocumentFormat;

/// Every failure the IO layer can report.
///
/// Errors never embed document contents: they carry counts, limits, format names, or the stable
/// identifier of the entity involved, so a hostile file cannot smuggle data into logs.
#[derive(Debug, Error)]
pub enum IoError {
    /// The input was empty.
    #[error("the input is empty")]
    EmptyInput,
    /// The input is larger than the configured input budget.
    #[error("input is {actual} bytes, over the {limit}-byte limit")]
    InputTooLarge {
        /// Actual input size in bytes.
        actual: u64,
        /// Maximum accepted input size in bytes.
        limit: u64,
    },
    /// The encoded output is larger than the configured output budget.
    #[error("output is {actual} bytes, over the {limit}-byte limit")]
    OutputTooLarge {
        /// Actual output size in bytes.
        actual: u64,
        /// Maximum accepted output size in bytes.
        limit: u64,
    },
    /// One of the structural or value budgets was exceeded.
    #[error("document exceeds the {kind} limit of {limit} (got {actual})")]
    LimitExceeded {
        /// Which budget was exceeded.
        kind: &'static str,
        /// Configured limit.
        limit: u64,
        /// Observed value.
        actual: u64,
    },
    /// The format is recognized but this stage does not implement it.
    #[error("unsupported document format: {0}")]
    UnsupportedFormat(DocumentFormat),
    /// The bytes match no supported document format.
    #[error("the data does not match a supported document format")]
    UnknownFormat,
    /// Reading or decompressing `.fig` data failed.
    #[error("could not read .fig data: {0}")]
    Fig(#[from] FigError),
    /// Encoding or compressing `.fig` data failed.
    #[error("could not write .fig data: {0}")]
    FigWrite(#[from] WriteError),
    /// A Kiwi value or schema failed to decode or encode.
    #[error("malformed Kiwi data: {0}")]
    Kiwi(&'static str),
    /// The document graph rejected a value or its invariants did not hold.
    #[error("invalid document: {0}")]
    Document(#[from] DocumentError),
    /// Two documents nodes claim the same `.fig` GUID.
    #[error("duplicate node GUID")]
    DuplicateGuid,
    /// The parent references form a cycle or a child is shared by two parents.
    #[error("node hierarchy contains a cycle or shared child")]
    HierarchyCycle,
    /// The node hierarchy is nested deeper than the limit allows.
    #[error("node hierarchy exceeds the {limit}-level depth limit")]
    TooDeep {
        /// Maximum accepted depth.
        limit: usize,
    },
    /// Preserved source metadata is malformed.
    #[error("invalid source metadata: {0}")]
    InvalidSourceMetadata(&'static str),
    /// A node field cannot be represented in the target format.
    #[error("invalid document value: {0}")]
    InvalidValue(&'static str),
    /// SVG markup is malformed or cannot be converted safely.
    #[error("invalid SVG: {0}")]
    InvalidSvg(&'static str),
    /// SVG markup uses active content or external references that are forbidden.
    #[error("unsafe SVG content: {0}")]
    UnsafeSvg(&'static str),
    /// PSD/PSB data is malformed or exceeds a structural budget.
    #[error("invalid PSD: {0}")]
    InvalidPsd(&'static str),
    /// PSD/PSB content uses a feature that cannot be represented safely.
    #[error("unsupported PSD feature: {0}")]
    UnsupportedPsd(&'static str),
    /// A stream could not be read.
    #[error("i/o error: {0}")]
    Io(#[from] std::io::Error),
}

/// Alias kept for callers that prefer the uppercase spelling from the architecture notes.
pub type IOError = IoError;
