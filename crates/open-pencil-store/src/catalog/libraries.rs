//! Published component library metadata stored in the catalog.

use redb::{ReadableDatabase, ReadableTable, WriteTransaction};
use uuid::Uuid;

use super::{Catalog, LIBRARIES_TABLE, txops};
use crate::error::StoreError;
use crate::hash::{now_millis, random_uuid};
use crate::model::{DesignId, LibraryId, PublishedComponent, PublishedLibrary};

const MAX_COMPONENTS: usize = 10_000;

fn validate_version(version: &str) -> Result<String, StoreError> {
    let trimmed = version.trim();
    if trimmed.is_empty() {
        return Err(StoreError::invalid("version", "must not be empty"));
    }
    if trimmed.len() > 64 {
        return Err(StoreError::invalid("version", "must be at most 64 bytes"));
    }
    if trimmed.chars().any(char::is_control) {
        return Err(StoreError::invalid(
            "version",
            "must not contain control characters",
        ));
    }
    Ok(trimmed.to_string())
}

fn validate_component_text(kind: &'static str, text: &str) -> Result<String, StoreError> {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return Err(StoreError::invalid(kind, "must not be empty"));
    }
    if trimmed.chars().count() > 255 {
        return Err(StoreError::invalid(kind, "must be at most 255 characters"));
    }
    if trimmed.chars().any(char::is_control) {
        return Err(StoreError::invalid(
            kind,
            "must not contain control characters",
        ));
    }
    Ok(trimmed.to_string())
}

fn validate_components(
    components: Vec<PublishedComponent>,
) -> Result<Vec<PublishedComponent>, StoreError> {
    if components.len() > MAX_COMPONENTS {
        return Err(StoreError::LimitExceeded {
            kind: "library components",
            limit: u64::try_from(MAX_COMPONENTS).unwrap_or(u64::MAX),
            actual: u64::try_from(components.len()).unwrap_or(u64::MAX),
        });
    }
    let mut validated = Vec::with_capacity(components.len());
    for component in components {
        validated.push(PublishedComponent {
            id: validate_component_text("component id", &component.id)?,
            name: validate_component_text("component name", &component.name)?,
        });
    }
    Ok(validated)
}

fn unique_library_id(tx: &WriteTransaction) -> Result<LibraryId, StoreError> {
    for _ in 0..8 {
        let id = random_uuid()?;
        let exists = {
            let table = tx.open_table(LIBRARIES_TABLE)?;
            table.get(id.as_bytes().as_slice())?.is_some()
        };
        if !exists {
            return Ok(id);
        }
    }
    Err(StoreError::invalid(
        "id",
        "could not generate a unique identifier",
    ))
}

fn write_library(tx: &WriteTransaction, library: &PublishedLibrary) -> Result<(), StoreError> {
    let payload = txops::encode(library)?;
    let mut table = tx.open_table(LIBRARIES_TABLE)?;
    table.insert(library.id.as_bytes().as_slice(), payload.as_slice())?;
    Ok(())
}

fn find_library_for_design(
    tx: &WriteTransaction,
    design_id: DesignId,
) -> Result<Option<PublishedLibrary>, StoreError> {
    let raw: Vec<Vec<u8>> = {
        let table = tx.open_table(LIBRARIES_TABLE)?;
        let mut items = Vec::new();
        for entry in table.iter()? {
            let (_, value) = entry?;
            items.push(value.value().to_vec());
        }
        items
    };
    for bytes in raw {
        let library: PublishedLibrary = txops::decode("libraries", &bytes)?;
        if library.design_id == design_id {
            return Ok(Some(library));
        }
    }
    Ok(None)
}

pub(crate) fn remove_libraries_for_design(
    tx: &WriteTransaction,
    design_id: DesignId,
) -> Result<(), StoreError> {
    let ids: Vec<LibraryId> = {
        let table = tx.open_table(LIBRARIES_TABLE)?;
        let mut ids = Vec::new();
        for entry in table.iter()? {
            let (key, value) = entry?;
            let library: PublishedLibrary = txops::decode("libraries", value.value())?;
            if library.design_id == design_id {
                let id = Uuid::from_slice(key.value()).map_err(|_| {
                    StoreError::corrupt("libraries", "malformed library identifier")
                })?;
                ids.push(id);
            }
        }
        ids
    };
    let mut table = tx.open_table(LIBRARIES_TABLE)?;
    for id in ids {
        table.remove(id.as_bytes().as_slice())?;
    }
    Ok(())
}

impl Catalog {
    /// Publishes or updates the library linked to a design.
    pub fn publish_library(
        &self,
        design_id: DesignId,
        name: &str,
        version: &str,
        components: Vec<PublishedComponent>,
    ) -> Result<PublishedLibrary, StoreError> {
        let name = txops::validate_name(name)?;
        let version = validate_version(version)?;
        let components = validate_components(components)?;
        self.batch(|batch| {
            if txops::read_design(&batch.tx, design_id)?.is_none() {
                return Err(StoreError::DesignNotFound(design_id));
            }
            let now = now_millis();
            let library = match find_library_for_design(&batch.tx, design_id)? {
                Some(mut existing) => {
                    existing.name = name;
                    existing.version = version;
                    existing.components = components;
                    existing.updated_at = now;
                    existing
                }
                None => PublishedLibrary {
                    id: unique_library_id(&batch.tx)?,
                    design_id,
                    name,
                    version,
                    components,
                    published_at: now,
                    updated_at: now,
                },
            };
            write_library(&batch.tx, &library)?;
            Ok(library)
        })
    }

    /// Loads one published library by ID.
    pub fn get_published_library(
        &self,
        id: LibraryId,
    ) -> Result<Option<PublishedLibrary>, StoreError> {
        let read = self.database.begin_read()?;
        let raw = {
            let table = read.open_table(LIBRARIES_TABLE)?;
            table
                .get(id.as_bytes().as_slice())?
                .map(|value| value.value().to_vec())
        };
        raw.map(|bytes| txops::decode("libraries", &bytes))
            .transpose()
    }

    /// Returns the library published from a design, if any.
    pub fn published_library_for_design(
        &self,
        design_id: DesignId,
    ) -> Result<Option<PublishedLibrary>, StoreError> {
        let read = self.database.begin_read()?;
        let raw: Vec<Vec<u8>> = {
            let table = read.open_table(LIBRARIES_TABLE)?;
            let mut items = Vec::new();
            for entry in table.iter()? {
                let (_, value) = entry?;
                items.push(value.value().to_vec());
            }
            items
        };
        for bytes in raw {
            let library: PublishedLibrary = txops::decode("libraries", &bytes)?;
            if library.design_id == design_id {
                return Ok(Some(library));
            }
        }
        Ok(None)
    }

    /// Lists all published libraries ordered by name and identifier.
    pub fn list_published_libraries(&self) -> Result<Vec<PublishedLibrary>, StoreError> {
        let read = self.database.begin_read()?;
        let raw: Vec<Vec<u8>> = {
            let table = read.open_table(LIBRARIES_TABLE)?;
            let mut items = Vec::new();
            for entry in table.iter()? {
                let (_, value) = entry?;
                items.push(value.value().to_vec());
            }
            items
        };
        let mut libraries: Vec<PublishedLibrary> = Vec::with_capacity(raw.len());
        for bytes in raw {
            libraries.push(txops::decode("libraries", &bytes)?);
        }
        libraries.sort_by(|a, b| {
            a.name
                .to_lowercase()
                .cmp(&b.name.to_lowercase())
                .then_with(|| a.id.cmp(&b.id))
        });
        Ok(libraries)
    }

    /// Removes a published library record.
    pub fn unpublish_library(&self, id: LibraryId) -> Result<(), StoreError> {
        self.batch(|batch| {
            let mut table = batch.tx.open_table(LIBRARIES_TABLE)?;
            let removed = table.remove(id.as_bytes().as_slice())?.is_some();
            if !removed {
                return Err(StoreError::LibraryNotFound(id));
            }
            Ok(())
        })
    }
}
