//! Local catalog and canonical document storage for OpenPencil projects and designs.
//!
//! The crate combines a versioned [redb](https://docs.rs/redb) catalog (projects, designs,
//! settings, recents, indexes, pending-write journal) with canonical `.fig`/`.jam`/`.deck` files
//! on disk. Document files are written atomically (same-directory temp file, file fsync, rename,
//! directory fsync) and are never stored as large blobs in the database. `redb` does not encrypt
//! data; private Unix permissions (0700 directories, 0600 files) are applied instead.
//!
//! Values in the catalog are stored as JSON via `serde_json`: records are small, the format is
//! debug-friendly and tolerant of added optional fields, and large document bytes live on disk.
#![forbid(unsafe_code)]

mod catalog;
mod error;
mod files;
mod hash;
mod model;
mod store;

#[cfg(test)]
mod tests;

pub use catalog::{Catalog, CatalogBatch, DEFAULT_CACHE_SIZE, META_TABLE, SCHEMA_VERSION};
pub use error::StoreError;
pub use files::{
    CATALOG_FILE_NAME, DATA_DIR_ENV, DocumentFiles, DocumentLock, RECOVERY_DIR, THUMBNAILS_DIR,
    resolve_data_dir, validate_relative_path,
};
pub use model::{
    CatalogQuery, Design, DesignId, DesignKind, DesignSort, DocumentStatus, FileFingerprint,
    PendingWrite, PendingWriteState, Project, ProjectId, ProjectSort, RecoveryEvent,
    RecoveryReport, UnixMillis,
};
pub use store::Store;
