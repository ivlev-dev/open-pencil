//! Error types shared by the catalog and document file store.

use std::path::Path;

use redb::{
    CommitError, DatabaseError, SetDurabilityError, StorageError, TableError, TransactionError,
};
use uuid::Uuid;

/// Failure while accessing the catalog, document files, or their journal.
#[derive(Debug, thiserror::Error)]
pub enum StoreError {
    /// The underlying redb database rejected the operation.
    #[error("catalog database error: {0}")]
    Database(#[from] DatabaseError),
    /// A redb table could not be opened or read.
    #[error("catalog table error: {0}")]
    Table(#[from] TableError),
    /// A redb transaction could not be started.
    #[error("catalog transaction error: {0}")]
    Transaction(#[from] TransactionError),
    /// A redb transaction could not be committed.
    #[error("catalog commit error: {0}")]
    Commit(#[from] CommitError),
    /// A redb read or write failed.
    #[error("catalog storage error: {0}")]
    Storage(#[from] StorageError),
    /// Setting transaction durability failed.
    #[error("catalog durability error: {0}")]
    Durability(#[from] SetDurabilityError),
    /// The stored schema version does not have the expected four-byte form.
    #[error("catalog metadata has an invalid schema version")]
    InvalidSchemaVersion,
    /// The catalog was written by a newer version of the application.
    #[error("catalog schema version {found} is not supported (expected {supported})")]
    UnsupportedSchemaVersion {
        /// Version found in the catalog file.
        found: u32,
        /// Version supported by this build.
        supported: u32,
    },
    /// A user-supplied name, key, or value failed validation.
    #[error("invalid {kind}: {reason}")]
    InvalidInput {
        /// Kind of the rejected value.
        kind: &'static str,
        /// Human-readable reason for the rejection.
        reason: &'static str,
    },
    /// A value exceeded a configured limit.
    #[error("{kind} exceeds the limit of {limit} (found {actual})")]
    LimitExceeded {
        /// Kind of the limited value.
        kind: &'static str,
        /// Maximum accepted value.
        limit: u64,
        /// Actual value observed.
        actual: u64,
    },
    /// A project or design bundle could not be parsed or validated.
    #[error("invalid bundle: {reason}")]
    InvalidBundle {
        /// Human-readable reason for the rejection.
        reason: String,
    },
    /// A published library ID did not resolve to a library record.
    #[error("published library {0} not found")]
    LibraryNotFound(Uuid),
    /// Rendering a design thumbnail failed.
    #[error("thumbnail render failed: {0}")]
    Render(#[from] open_pencil_render::RenderError),
    /// A project ID did not resolve to a project record.
    #[error("project {0} not found")]
    ProjectNotFound(Uuid),
    /// A design ID did not resolve to a design record.
    #[error("design {0} not found")]
    DesignNotFound(Uuid),
    /// A document file for a design is missing from disk.
    #[error("document file for design {0} is missing")]
    DocumentNotFound(Uuid),
    /// A relative path was malformed or could escape the storage root.
    #[error("invalid relative path: {reason}")]
    InvalidPath {
        /// Reason the path was rejected.
        reason: &'static str,
    },
    /// A path component was a symlink or resolved outside the storage root.
    #[error("path is not allowed inside the storage root: {path}")]
    SymlinkNotAllowed {
        /// The rejected path, relative to the storage root when known.
        path: String,
    },
    /// A file could not be found at the expected relative path.
    #[error("file not found: {path}")]
    FileNotFound {
        /// Relative path that was missing.
        path: String,
    },
    /// The operating system refused to generate random bytes.
    #[error("random number generator failed: {0}")]
    Random(#[from] getrandom::Error),
    /// The database contained a record that could not be decoded.
    #[error("corrupt catalog record in {table}: {reason}")]
    CorruptRecord {
        /// Table holding the corrupt record.
        table: &'static str,
        /// Decoding or validation failure.
        reason: String,
    },
    /// Serialization of a new record failed.
    #[error("catalog record serialization failed: {0}")]
    Serialization(#[from] serde_json::Error),
    /// The application data directory could not be determined.
    #[error("unable to determine the application data directory: {0}")]
    DataDirUnavailable(&'static str),
    /// Another writer holds the advisory lock for this document.
    #[error("document is locked by another writer: {path}")]
    DocumentLocked {
        /// Relative path of the locked document.
        path: String,
    },
    /// A document changed on disk since the catalog last recorded it.
    #[error("document changed externally: {path}")]
    ExternalModification {
        /// Relative path of the modified document.
        path: String,
        /// Content hash recorded in the catalog, if any.
        expected_hash: Option<String>,
        /// Content hash currently on disk.
        actual_hash: String,
    },
    /// A staged file did not have the hash recorded in the pending-write journal.
    #[error("document hash mismatch for {path}: expected {expected}, found {actual}")]
    HashMismatch {
        /// Relative path that was checked.
        path: String,
        /// Hash recorded in the journal.
        expected: String,
        /// Hash computed from the file on disk.
        actual: String,
    },
    /// A filesystem operation failed, with the path attached as context.
    #[error("filesystem error at {path}: {source}")]
    Io {
        /// Path involved in the failed operation.
        path: String,
        /// Underlying operating system error.
        #[source]
        source: std::io::Error,
    },
}

impl StoreError {
    /// Wraps an I/O error with the path it happened at.
    pub fn io(path: impl AsRef<Path>, source: std::io::Error) -> Self {
        Self::Io {
            path: path.as_ref().display().to_string(),
            source,
        }
    }

    /// Builds an invalid-input error.
    pub const fn invalid(kind: &'static str, reason: &'static str) -> Self {
        Self::InvalidInput { kind, reason }
    }

    /// Builds a corrupt-record error.
    pub(crate) fn corrupt(table: &'static str, reason: impl Into<String>) -> Self {
        Self::CorruptRecord {
            table,
            reason: reason.into(),
        }
    }
}
