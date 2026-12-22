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
    /// A [`TextStyle`](crate::TextStyle) field had a value that cannot be laid out.
    #[error("invalid text style: {0}")]
    InvalidStyle(&'static str),
    /// The requested available width was not a finite non-negative number.
    #[error("invalid layout width: {0}")]
    InvalidWidth(&'static str),
}
