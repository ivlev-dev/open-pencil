//! Errors returned by the text engine.

use std::path::PathBuf;

use thiserror::Error;

/// Error returned by font loading, style validation, and text layout.
#[derive(Debug, Error)]
pub enum TextError {
    /// A font file could not be read from disk.
    #[error("failed to read font file {path}: {source}")]
    FontFileIo {
        /// Path of the font file that failed to load.
        path: PathBuf,
        /// Underlying I/O error.
        #[source]
        source: std::io::Error,
    },
    /// The supplied font data did not contain a font face that `fontique` could register.
    #[error("font data contains no usable font faces")]
    NoFontsInData,
    /// The supplied font data was not a valid font container.
    #[error("invalid font data: {0}")]
    InvalidFont(&'static str),
    /// Adding a font would exceed a catalog limit.
    #[error("font catalog limit exceeded: {0}")]
    FontLimitExceeded(&'static str),
    /// A [`TextStyle`](crate::TextStyle) field had a value that cannot be laid out.
    #[error("invalid text style: {0}")]
    InvalidStyle(&'static str),
    /// The requested available width was not a finite non-negative number.
    #[error("invalid layout width: {0}")]
    InvalidWidth(&'static str),
    /// A styled run had invalid bounds or overrides.
    #[error("invalid text runs: {0}")]
    InvalidRuns(&'static str),
    /// An inline object had an invalid offset or size.
    #[error("invalid inline object: {0}")]
    InvalidInlineObject(&'static str),
    /// List formatting was invalid.
    #[error("invalid list: {0}")]
    InvalidList(&'static str),
    /// A text-on-path specification was invalid.
    #[error("invalid text path: {0}")]
    InvalidPath(&'static str),
}
