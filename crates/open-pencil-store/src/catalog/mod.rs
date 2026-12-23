//! The redb-backed catalog of projects, designs, settings, recents, and save journal.

mod batch;
mod libraries;
mod mutations;
mod query;
mod txops;

use std::fs;
use std::path::{Path, PathBuf};

use redb::{
    Database, ReadableDatabase, ReadableTable, TableDefinition, TableError, WriteTransaction,
};

use crate::error::StoreError;
use crate::files::ensure_private_dir_all;

pub use batch::CatalogBatch;

/// Version of the catalog schema stored in the `meta` table.
pub const SCHEMA_VERSION: u32 = 2;

/// Memory budget for the catalog cache instead of redb's 1 GiB default.
pub const DEFAULT_CACHE_SIZE: usize = 16 * 1024 * 1024;

/// Key-value table for catalog metadata.
pub const META_TABLE: TableDefinition<&str, &[u8]> = TableDefinition::new("meta");

pub(crate) const PROJECTS_TABLE: TableDefinition<&[u8], &[u8]> = TableDefinition::new("projects");
pub(crate) const PROJECT_NAMES_TABLE: TableDefinition<&[u8], &[u8]> =
    TableDefinition::new("project_names");
pub(crate) const DESIGNS_TABLE: TableDefinition<&[u8], &[u8]> = TableDefinition::new("designs");
pub(crate) const DESIGNS_BY_PROJECT_TABLE: TableDefinition<&[u8], &[u8]> =
    TableDefinition::new("designs_by_project");
pub(crate) const DESIGNS_BY_NAME_TABLE: TableDefinition<&[u8], &[u8]> =
    TableDefinition::new("designs_by_name");
pub(crate) const DESIGNS_BY_UPDATED_TABLE: TableDefinition<&[u8], &[u8]> =
    TableDefinition::new("designs_by_updated");
pub(crate) const RECENTS_TABLE: TableDefinition<&[u8], &[u8]> = TableDefinition::new("recents");
pub(crate) const RECENT_IDS_TABLE: TableDefinition<&[u8], &[u8]> =
    TableDefinition::new("recents_by_design");
pub(crate) const SETTINGS_TABLE: TableDefinition<&str, &str> = TableDefinition::new("settings");
pub(crate) const PENDING_WRITES_TABLE: TableDefinition<&[u8], &[u8]> =
    TableDefinition::new("pending_writes");
pub(crate) const LIBRARIES_TABLE: TableDefinition<&[u8], &[u8]> = TableDefinition::new("libraries");

pub(crate) const SCHEMA_VERSION_KEY: &str = "schema_version";
pub(crate) const RECENTS_SEQ_KEY: &str = "recents_seq";
pub(crate) const MAX_RECENTS: usize = 200;

/// The local redb catalog.
pub struct Catalog {
    database: Database,
}

impl Catalog {
    /// Opens or creates a catalog at `path` with the default bounded cache.
    pub fn open(path: impl AsRef<Path>) -> Result<Self, StoreError> {
        Self::open_with_cache_size(path, DEFAULT_CACHE_SIZE)
    }

    /// Opens or creates a catalog at `path` with an explicit cache budget in bytes.
    pub fn open_with_cache_size(
        path: impl AsRef<Path>,
        cache_size: usize,
    ) -> Result<Self, StoreError> {
        let path = path.as_ref();
        if let Some(parent) = path.parent()
            && !parent.as_os_str().is_empty()
        {
            ensure_private_dir_all(parent)?;
        }
        let database = Self::open_database(path, cache_size)?;
        Self::finish_open(database, Some(path), cache_size)
    }

    /// Opens an empty catalog backed by memory, for tests and headless smoke runs.
    pub fn open_in_memory() -> Result<Self, StoreError> {
        let mut builder = Database::builder();
        builder.set_cache_size(DEFAULT_CACHE_SIZE);
        let database = builder.create_with_backend(redb::backends::InMemoryBackend::new())?;
        Self::finish_open(database, None, DEFAULT_CACHE_SIZE)
    }

    fn open_database(path: &Path, cache_size: usize) -> Result<Database, StoreError> {
        let mut builder = Database::builder();
        builder.set_cache_size(cache_size);
        builder.set_check_integrity_on_open(true);
        let database = builder.create(path)?;
        crate::files::restrict_file_permissions(path)?;
        Ok(database)
    }

    fn finish_open(
        database: Database,
        path: Option<&Path>,
        cache_size: usize,
    ) -> Result<Self, StoreError> {
        let version = read_schema_version(&database)?;
        match version {
            None => {
                initialize_fresh(&database)?;
                Ok(Self { database })
            }
            Some(found) if found == SCHEMA_VERSION => Ok(Self { database }),
            Some(found) if found > SCHEMA_VERSION => Err(StoreError::UnsupportedSchemaVersion {
                found,
                supported: SCHEMA_VERSION,
            }),
            Some(found) => {
                let Some(path) = path else {
                    migrate_schema(&database, found)?;
                    return Ok(Self { database });
                };
                database.close()?;
                backup_catalog(path, found)?;
                let reopened = Self::open_database(path, cache_size)?;
                migrate_schema(&reopened, found)?;
                Ok(Self { database: reopened })
            }
        }
    }

    /// Reads the schema version stored in the catalog.
    pub fn schema_version(&self) -> Result<Option<u32>, StoreError> {
        read_schema_version(&self.database)
    }

    /// Runs `f` inside one durable redb write transaction.
    ///
    /// If `f` returns an error the transaction is aborted and no catalog changes are kept.
    pub fn batch<T>(
        &self,
        f: impl FnOnce(&mut CatalogBatch) -> Result<T, StoreError>,
    ) -> Result<T, StoreError> {
        let transaction = self.database.begin_write()?;
        let mut batch = CatalogBatch { tx: transaction };
        let output = f(&mut batch)?;
        batch.commit()?;
        Ok(output)
    }
}

pub(crate) fn read_schema_version(database: &Database) -> Result<Option<u32>, StoreError> {
    let read = database.begin_read()?;
    let meta = match read.open_table(META_TABLE) {
        Ok(table) => table,
        Err(TableError::TableDoesNotExist(_)) => return Ok(None),
        Err(err) => return Err(err.into()),
    };
    let Some(value) = meta.get(SCHEMA_VERSION_KEY)? else {
        return Ok(None);
    };
    let bytes: [u8; 4] = value
        .value()
        .try_into()
        .map_err(|_| StoreError::InvalidSchemaVersion)?;
    Ok(Some(u32::from_be_bytes(bytes)))
}

fn ensure_tables(tx: &WriteTransaction) -> Result<(), StoreError> {
    drop(tx.open_table(META_TABLE)?);
    drop(tx.open_table(PROJECTS_TABLE)?);
    drop(tx.open_table(PROJECT_NAMES_TABLE)?);
    drop(tx.open_table(DESIGNS_TABLE)?);
    drop(tx.open_table(DESIGNS_BY_PROJECT_TABLE)?);
    drop(tx.open_table(DESIGNS_BY_NAME_TABLE)?);
    drop(tx.open_table(DESIGNS_BY_UPDATED_TABLE)?);
    drop(tx.open_table(RECENTS_TABLE)?);
    drop(tx.open_table(RECENT_IDS_TABLE)?);
    drop(tx.open_table(SETTINGS_TABLE)?);
    drop(tx.open_table(PENDING_WRITES_TABLE)?);
    drop(tx.open_table(LIBRARIES_TABLE)?);
    Ok(())
}

fn write_schema_version(tx: &WriteTransaction, version: u32) -> Result<(), StoreError> {
    let mut meta = tx.open_table(META_TABLE)?;
    meta.insert(SCHEMA_VERSION_KEY, version.to_be_bytes().as_slice())?;
    Ok(())
}

fn initialize_fresh(database: &Database) -> Result<(), StoreError> {
    let tx = database.begin_write()?;
    ensure_tables(&tx)?;
    write_schema_version(&tx, SCHEMA_VERSION)?;
    tx.commit()?;
    Ok(())
}

fn migrate_schema(database: &Database, from: u32) -> Result<(), StoreError> {
    let mut version = from;
    while version < SCHEMA_VERSION {
        let tx = database.begin_write()?;
        match version {
            0 => {
                ensure_tables(&tx)?;
                write_schema_version(&tx, 1)?;
            }
            1 => {
                drop(tx.open_table(LIBRARIES_TABLE)?);
                write_schema_version(&tx, 2)?;
            }
            other => {
                return Err(StoreError::UnsupportedSchemaVersion {
                    found: other,
                    supported: SCHEMA_VERSION,
                });
            }
        }
        tx.commit()?;
        version = version.saturating_add(1);
    }
    Ok(())
}

fn backup_catalog(path: &Path, from: u32) -> Result<PathBuf, StoreError> {
    let Some(file_name) = path.file_name().and_then(|name| name.to_str()) else {
        return Err(StoreError::InvalidPath {
            reason: "catalog file has no name",
        });
    };
    let backup = path.with_file_name(format!("{file_name}.bak-v{from}"));
    fs::copy(path, &backup).map_err(|err| StoreError::io(&backup, err))?;
    crate::files::restrict_file_permissions(&backup)?;
    Ok(backup)
}

impl std::fmt::Debug for Catalog {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Catalog").finish_non_exhaustive()
    }
}
