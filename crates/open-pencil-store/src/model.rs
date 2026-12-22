//! Public catalog data types.

use serde::{Deserialize, Serialize};
use serde_json::Value;
use uuid::Uuid;

/// Stable identifier of a project.
pub type ProjectId = Uuid;
/// Stable identifier of a design document.
pub type DesignId = Uuid;
/// UTC timestamp as milliseconds since the Unix epoch.
pub type UnixMillis = u64;

fn default_metadata() -> Value {
    Value::Object(serde_json::Map::new())
}

/// A project groups designs in the local library.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Project {
    /// Unique project identifier.
    pub id: ProjectId,
    /// Display name.
    pub name: String,
    /// Creation timestamp.
    pub created_at: UnixMillis,
    /// Last modification timestamp.
    pub updated_at: UnixMillis,
    /// Free-form application metadata stored with the project.
    #[serde(default = "default_metadata")]
    pub metadata: Value,
}

/// The document format and editor flavour of a design.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum DesignKind {
    /// `.fig` design document.
    Design,
    /// `.jam` FigJam-style board.
    Board,
    /// `.deck` slides document.
    Slides,
}

impl DesignKind {
    /// Canonical file extension (without a leading dot) for this kind.
    pub const fn extension(self) -> &'static str {
        match self {
            Self::Design => "fig",
            Self::Board => "jam",
            Self::Slides => "deck",
        }
    }

    /// Parses a canonical extension back into a design kind.
    pub fn from_extension(extension: &str) -> Option<Self> {
        match extension {
            "fig" => Some(Self::Design),
            "jam" => Some(Self::Board),
            "deck" => Some(Self::Slides),
            _ => None,
        }
    }
}

/// Metadata record for one design document in the catalog.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Design {
    /// Unique design identifier.
    pub id: DesignId,
    /// Owning project.
    pub project_id: ProjectId,
    /// Display name.
    pub name: String,
    /// Document kind; determines the canonical extension.
    pub kind: DesignKind,
    /// Canonical document path relative to the data root.
    pub file_path: String,
    /// Optional thumbnail path relative to the data root.
    #[serde(default)]
    pub thumbnail: Option<String>,
    /// Last saved document size in bytes.
    #[serde(default)]
    pub size: u64,
    /// Hex SHA-256 of the last saved document bytes.
    #[serde(default)]
    pub content_hash: Option<String>,
    /// Creation timestamp.
    pub created_at: UnixMillis,
    /// Last metadata or content change timestamp.
    pub updated_at: UnixMillis,
    /// Last time the design was opened, if ever.
    #[serde(default)]
    pub last_opened_at: Option<UnixMillis>,
    /// Modification time of the document file at the last save.
    #[serde(default)]
    pub file_mtime: Option<UnixMillis>,
    /// Monotonic save/metadata version, incremented on each save.
    #[serde(default)]
    pub version: u64,
}

/// Ordering for project listings.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ProjectSort {
    /// Case-insensitive name order.
    #[default]
    Name,
    /// Creation timestamp.
    CreatedAt,
    /// Last update timestamp.
    UpdatedAt,
}

/// Ordering for design listings.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum DesignSort {
    /// Case-insensitive name order.
    #[default]
    Name,
    /// Creation timestamp.
    CreatedAt,
    /// Last update timestamp.
    UpdatedAt,
    /// Most recent open timestamp.
    LastOpenedAt,
}

/// Filter and ordering for [`crate::Catalog::query_designs`].
#[derive(Debug, Clone, Default)]
pub struct CatalogQuery {
    /// Restrict to one project.
    pub project_id: Option<ProjectId>,
    /// Restrict to one document kind.
    pub kind: Option<DesignKind>,
    /// Case-insensitive substring match on the design name.
    pub search: Option<String>,
    /// Ordering key.
    pub sort: DesignSort,
    /// Reverse the ordering when true.
    pub descending: bool,
    /// Maximum number of results.
    pub limit: Option<usize>,
}

/// Fingerprint of a document file on disk.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileFingerprint {
    /// Size in bytes.
    pub size: u64,
    /// Modification time in milliseconds since the Unix epoch.
    pub modified_at: UnixMillis,
    /// Hex SHA-256 of the file contents.
    pub content_hash: String,
}

/// State of a pending save journal entry.
///
/// Recovery always verifies the content hashes of the temp and final files, so a crash between
/// rename and the state update may leave `Prepared` even though the final file is already new.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum PendingWriteState {
    /// Temp file has been planned and the intent recorded.
    Prepared,
    /// Temp file has been synced and renamed into place.
    Renamed,
}

/// Durably recorded intent to replace a document file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PendingWrite {
    /// Design being saved.
    pub design_id: DesignId,
    /// Project owning the design at save time.
    pub project_id: ProjectId,
    /// Relative path of the temporary file in the same directory as the final file.
    pub temp_path: String,
    /// Relative path of the final canonical document file.
    pub final_path: String,
    /// Hash of the bytes being written.
    pub new_hash: String,
    /// Size of the bytes being written.
    pub new_size: u64,
    /// Hash of the file that was on disk before this save, if known.
    pub previous_hash: Option<String>,
    /// Timestamp when the save was started.
    pub started_at: UnixMillis,
    /// Journal state.
    pub state: PendingWriteState,
}

/// Result of comparing a design record with the document file on disk.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DocumentStatus {
    /// The file exists and its hash matches the catalog record.
    InSync,
    /// The design has never been saved and has no file on disk.
    NeverSaved,
    /// The catalog expects a file but it is missing.
    Missing,
    /// The file exists but differs from the catalog record.
    ModifiedExternally {
        /// Hash recorded in the catalog, if any.
        expected_hash: Option<String>,
        /// Hash currently on disk.
        actual_hash: String,
        /// Size recorded in the catalog.
        expected_size: u64,
        /// Size currently on disk.
        actual_size: u64,
    },
}

/// One action taken by [`crate::Store::recover`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RecoveryEvent {
    /// The final file already had the new content; catalog metadata was finalized.
    CompletedFromFinal {
        /// Design that was being saved.
        design_id: DesignId,
    },
    /// A complete temp file was renamed into place and metadata was finalized.
    RolledForwardFromTemp {
        /// Design that was being saved.
        design_id: DesignId,
    },
    /// A pending journal entry was cleared without changing the document.
    DiscardedPending {
        /// Design whose pending save was discarded.
        design_id: DesignId,
    },
    /// A stray temporary file was deleted.
    RemovedStrayTemp {
        /// Relative path of the removed temp file.
        path: String,
    },
}

/// Summary returned by [`crate::Store::recover`].
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RecoveryReport {
    /// Actions taken, in journal iteration order followed by stray temp cleanup.
    pub events: Vec<RecoveryEvent>,
}

impl RecoveryReport {
    /// Returns true when recovery found nothing to do.
    pub fn is_clean(&self) -> bool {
        self.events.is_empty()
    }
}
