//! Transaction-level mutations shared by `Catalog` methods and `CatalogBatch`.

use std::str;

use redb::{ReadableTable, ReadableTableMetadata, TableDefinition, WriteTransaction};
use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::Value;
use uuid::Uuid;

use super::{
    DESIGNS_BY_NAME_TABLE, DESIGNS_BY_PROJECT_TABLE, DESIGNS_BY_UPDATED_TABLE, DESIGNS_TABLE,
    MAX_RECENTS, META_TABLE, PENDING_WRITES_TABLE, PROJECT_NAMES_TABLE, PROJECTS_TABLE,
    RECENT_IDS_TABLE, RECENTS_SEQ_KEY, RECENTS_TABLE, SETTINGS_TABLE, libraries,
};
use crate::error::StoreError;
use crate::files::DocumentFiles;
use crate::hash::{now_millis, random_uuid};
use crate::model::{
    Design, DesignId, DesignKind, ImportDesignSpec, PendingWrite, Project, ProjectId, UnixMillis,
};

const EMPTY: &[u8] = &[];
const ID_LEN: usize = 16;
const UPDATED_KEY_LEN: usize = 24;

pub(crate) fn encode<T: Serialize>(value: &T) -> Result<Vec<u8>, StoreError> {
    Ok(serde_json::to_vec(value)?)
}

pub(crate) fn decode<T: DeserializeOwned>(
    table: &'static str,
    bytes: &[u8],
) -> Result<T, StoreError> {
    serde_json::from_slice(bytes).map_err(|err| StoreError::corrupt(table, err.to_string()))
}

pub(crate) fn validate_name(name: &str) -> Result<String, StoreError> {
    let trimmed = name.trim();
    if trimmed.is_empty() {
        return Err(StoreError::invalid("name", "must not be empty"));
    }
    if trimmed.chars().count() > 255 {
        return Err(StoreError::invalid(
            "name",
            "must be at most 255 characters",
        ));
    }
    if trimmed.chars().any(char::is_control) {
        return Err(StoreError::invalid(
            "name",
            "must not contain control characters",
        ));
    }
    Ok(trimmed.to_string())
}

pub(crate) fn validate_setting_key(key: &str) -> Result<(), StoreError> {
    if key.is_empty() {
        return Err(StoreError::invalid("setting key", "must not be empty"));
    }
    if key.len() > 256 {
        return Err(StoreError::invalid(
            "setting key",
            "must be at most 256 bytes",
        ));
    }
    if key.chars().any(char::is_control) {
        return Err(StoreError::invalid(
            "setting key",
            "must not contain control characters",
        ));
    }
    Ok(())
}

pub(crate) fn normalize_name(name: &str) -> String {
    name.to_lowercase()
}

pub(crate) fn name_index_key(name_lower: &str, id: Uuid) -> Vec<u8> {
    let mut key = Vec::with_capacity(name_lower.len() + 1 + ID_LEN);
    key.extend_from_slice(name_lower.as_bytes());
    key.push(0);
    key.extend_from_slice(id.as_bytes());
    key
}

pub(crate) fn design_project_key(
    project_id: ProjectId,
    name_lower: &str,
    design_id: Uuid,
) -> Vec<u8> {
    let mut key = Vec::with_capacity(ID_LEN + name_lower.len() + 1 + ID_LEN);
    key.extend_from_slice(project_id.as_bytes());
    key.extend_from_slice(name_lower.as_bytes());
    key.push(0);
    key.extend_from_slice(design_id.as_bytes());
    key
}

pub(crate) fn updated_index_key(updated_at: UnixMillis, design_id: Uuid) -> Vec<u8> {
    let mut key = Vec::with_capacity(UPDATED_KEY_LEN);
    key.extend_from_slice(&(u64::MAX - updated_at).to_be_bytes());
    key.extend_from_slice(design_id.as_bytes());
    key
}

pub(crate) fn decode_name_key(key: &[u8]) -> Option<(&str, Uuid)> {
    if key.len() <= ID_LEN + 1 {
        return None;
    }
    let separator = key.len() - ID_LEN - 1;
    if key[separator] != 0 {
        return None;
    }
    let name = str::from_utf8(&key[..separator]).ok()?;
    let id = Uuid::from_slice(&key[separator + 1..]).ok()?;
    Some((name, id))
}

pub(crate) fn decode_design_project_key(key: &[u8]) -> Option<(Uuid, &str, Uuid)> {
    if key.len() <= ID_LEN + 1 + ID_LEN {
        return None;
    }
    let separator = key.len() - ID_LEN - 1;
    if separator <= ID_LEN || key[separator] != 0 {
        return None;
    }
    let project_id = Uuid::from_slice(&key[..ID_LEN]).ok()?;
    let name = str::from_utf8(&key[ID_LEN..separator]).ok()?;
    let design_id = Uuid::from_slice(&key[separator + 1..]).ok()?;
    Some((project_id, name, design_id))
}

pub(crate) fn decode_updated_key(key: &[u8]) -> Option<(UnixMillis, Uuid)> {
    if key.len() != UPDATED_KEY_LEN {
        return None;
    }
    let inverted = u64::from_be_bytes(key[..8].try_into().ok()?);
    let updated_at = u64::MAX - inverted;
    let id = Uuid::from_slice(&key[8..]).ok()?;
    Some((updated_at, id))
}

pub(crate) fn unique_uuid(
    tx: &WriteTransaction,
    table: TableDefinition<&[u8], &[u8]>,
) -> Result<Uuid, StoreError> {
    let open = tx.open_table(table)?;
    for _ in 0..8 {
        let id = random_uuid()?;
        if open.get(id.as_bytes().as_slice())?.is_none() {
            return Ok(id);
        }
    }
    Err(StoreError::invalid(
        "id",
        "could not generate a unique identifier",
    ))
}

pub(crate) fn read_project(
    tx: &WriteTransaction,
    id: ProjectId,
) -> Result<Option<Project>, StoreError> {
    let table = tx.open_table(PROJECTS_TABLE)?;
    match table.get(id.as_bytes().as_slice())? {
        Some(value) => decode("projects", value.value()).map(Some),
        None => Ok(None),
    }
}

pub(crate) fn read_design(
    tx: &WriteTransaction,
    id: DesignId,
) -> Result<Option<Design>, StoreError> {
    let table = tx.open_table(DESIGNS_TABLE)?;
    match table.get(id.as_bytes().as_slice())? {
        Some(value) => decode("designs", value.value()).map(Some),
        None => Ok(None),
    }
}

fn insert_project_index(tx: &WriteTransaction, project: &Project) -> Result<(), StoreError> {
    let key = name_index_key(&normalize_name(&project.name), project.id);
    let mut names = tx.open_table(PROJECT_NAMES_TABLE)?;
    names.insert(key.as_slice(), EMPTY)?;
    Ok(())
}

fn remove_project_index(tx: &WriteTransaction, project: &Project) -> Result<(), StoreError> {
    let key = name_index_key(&normalize_name(&project.name), project.id);
    let mut names = tx.open_table(PROJECT_NAMES_TABLE)?;
    names.remove(key.as_slice())?;
    Ok(())
}

fn insert_design_indexes(tx: &WriteTransaction, design: &Design) -> Result<(), StoreError> {
    let name_lower = normalize_name(&design.name);
    let project_key = design_project_key(design.project_id, &name_lower, design.id);
    {
        let mut table = tx.open_table(DESIGNS_BY_PROJECT_TABLE)?;
        table.insert(project_key.as_slice(), EMPTY)?;
    }
    let name_key = name_index_key(&name_lower, design.id);
    {
        let mut table = tx.open_table(DESIGNS_BY_NAME_TABLE)?;
        table.insert(name_key.as_slice(), EMPTY)?;
    }
    let updated_key = updated_index_key(design.updated_at, design.id);
    {
        let mut table = tx.open_table(DESIGNS_BY_UPDATED_TABLE)?;
        table.insert(updated_key.as_slice(), EMPTY)?;
    }
    Ok(())
}

fn remove_design_indexes(tx: &WriteTransaction, design: &Design) -> Result<(), StoreError> {
    let name_lower = normalize_name(&design.name);
    let project_key = design_project_key(design.project_id, &name_lower, design.id);
    {
        let mut table = tx.open_table(DESIGNS_BY_PROJECT_TABLE)?;
        table.remove(project_key.as_slice())?;
    }
    let name_key = name_index_key(&name_lower, design.id);
    {
        let mut table = tx.open_table(DESIGNS_BY_NAME_TABLE)?;
        table.remove(name_key.as_slice())?;
    }
    let updated_key = updated_index_key(design.updated_at, design.id);
    {
        let mut table = tx.open_table(DESIGNS_BY_UPDATED_TABLE)?;
        table.remove(updated_key.as_slice())?;
    }
    Ok(())
}

fn update_design_indexes(
    tx: &WriteTransaction,
    old: &Design,
    new: &Design,
) -> Result<(), StoreError> {
    let name_changed = old.name != new.name;
    let project_changed = old.project_id != new.project_id || name_changed;
    let updated_changed = old.updated_at != new.updated_at;
    let old_name = normalize_name(&old.name);
    if project_changed {
        let key = design_project_key(old.project_id, &old_name, old.id);
        let mut table = tx.open_table(DESIGNS_BY_PROJECT_TABLE)?;
        table.remove(key.as_slice())?;
    }
    if name_changed {
        let key = name_index_key(&old_name, old.id);
        let mut table = tx.open_table(DESIGNS_BY_NAME_TABLE)?;
        table.remove(key.as_slice())?;
    }
    if updated_changed {
        let key = updated_index_key(old.updated_at, old.id);
        let mut table = tx.open_table(DESIGNS_BY_UPDATED_TABLE)?;
        table.remove(key.as_slice())?;
    }
    let new_name = if name_changed {
        normalize_name(&new.name)
    } else {
        old_name
    };
    if project_changed {
        let key = design_project_key(new.project_id, &new_name, new.id);
        let mut table = tx.open_table(DESIGNS_BY_PROJECT_TABLE)?;
        table.insert(key.as_slice(), EMPTY)?;
    }
    if name_changed {
        let key = name_index_key(&new_name, new.id);
        let mut table = tx.open_table(DESIGNS_BY_NAME_TABLE)?;
        table.insert(key.as_slice(), EMPTY)?;
    }
    if updated_changed {
        let key = updated_index_key(new.updated_at, new.id);
        let mut table = tx.open_table(DESIGNS_BY_UPDATED_TABLE)?;
        table.insert(key.as_slice(), EMPTY)?;
    }
    Ok(())
}

fn replace_updated_index(
    tx: &WriteTransaction,
    design_id: DesignId,
    old_updated_at: UnixMillis,
    new_updated_at: UnixMillis,
) -> Result<(), StoreError> {
    if old_updated_at == new_updated_at {
        return Ok(());
    }
    let old_key = updated_index_key(old_updated_at, design_id);
    let new_key = updated_index_key(new_updated_at, design_id);
    let mut table = tx.open_table(DESIGNS_BY_UPDATED_TABLE)?;
    table.remove(old_key.as_slice())?;
    table.insert(new_key.as_slice(), EMPTY)?;
    Ok(())
}

fn write_project(tx: &WriteTransaction, project: &Project) -> Result<(), StoreError> {
    let payload = encode(project)?;
    let mut projects = tx.open_table(PROJECTS_TABLE)?;
    projects.insert(project.id.as_bytes().as_slice(), payload.as_slice())?;
    Ok(())
}

fn write_design(tx: &WriteTransaction, design: &Design) -> Result<(), StoreError> {
    let payload = encode(design)?;
    let mut designs = tx.open_table(DESIGNS_TABLE)?;
    designs.insert(design.id.as_bytes().as_slice(), payload.as_slice())?;
    Ok(())
}

pub(crate) fn create_project(
    tx: &WriteTransaction,
    name: &str,
    metadata: Value,
) -> Result<Project, StoreError> {
    let name = validate_name(name)?;
    let id = unique_uuid(tx, PROJECTS_TABLE)?;
    let now = now_millis();
    let project = Project {
        id,
        name,
        created_at: now,
        updated_at: now,
        metadata,
    };
    write_project(tx, &project)?;
    insert_project_index(tx, &project)?;
    Ok(project)
}

pub(crate) fn rename_project(
    tx: &WriteTransaction,
    id: ProjectId,
    new_name: &str,
) -> Result<Project, StoreError> {
    let new_name = validate_name(new_name)?;
    let mut project = read_project(tx, id)?.ok_or(StoreError::ProjectNotFound(id))?;
    remove_project_index(tx, &project)?;
    project.name = new_name;
    project.updated_at = now_millis();
    write_project(tx, &project)?;
    insert_project_index(tx, &project)?;
    Ok(project)
}

pub(crate) fn update_project_metadata(
    tx: &WriteTransaction,
    id: ProjectId,
    metadata: Value,
) -> Result<Project, StoreError> {
    let mut project = read_project(tx, id)?.ok_or(StoreError::ProjectNotFound(id))?;
    project.metadata = metadata;
    project.updated_at = now_millis();
    write_project(tx, &project)?;
    Ok(project)
}

pub(crate) fn delete_project(
    tx: &WriteTransaction,
    id: ProjectId,
) -> Result<Vec<DesignId>, StoreError> {
    let project = read_project(tx, id)?.ok_or(StoreError::ProjectNotFound(id))?;
    let design_ids: Vec<DesignId> = {
        let table = tx.open_table(DESIGNS_BY_PROJECT_TABLE)?;
        let prefix = *id.as_bytes();
        let mut ids = Vec::new();
        for entry in table.range(prefix.as_slice()..)? {
            let (key, _) = entry?;
            let bytes = key.value();
            if !bytes.starts_with(prefix.as_slice()) {
                break;
            }
            let (_, _, design_id) = decode_design_project_key(bytes).ok_or_else(|| {
                StoreError::corrupt("designs_by_project", "malformed project index key")
            })?;
            ids.push(design_id);
        }
        ids
    };
    for design_id in &design_ids {
        delete_design_in(tx, *design_id)?;
    }
    remove_project_index(tx, &project)?;
    let mut projects = tx.open_table(PROJECTS_TABLE)?;
    projects.remove(id.as_bytes().as_slice())?;
    Ok(design_ids)
}

pub(crate) fn create_design(
    tx: &WriteTransaction,
    project_id: ProjectId,
    name: &str,
    kind: DesignKind,
) -> Result<Design, StoreError> {
    let name = validate_name(name)?;
    if read_project(tx, project_id)?.is_none() {
        return Err(StoreError::ProjectNotFound(project_id));
    }
    let id = unique_uuid(tx, DESIGNS_TABLE)?;
    let now = now_millis();
    let design = Design {
        id,
        project_id,
        name,
        kind,
        file_path: DocumentFiles::design_relative_path(project_id, id, kind),
        thumbnail: None,
        size: 0,
        content_hash: None,
        created_at: now,
        updated_at: now,
        last_opened_at: None,
        file_mtime: None,
        version: 0,
    };
    write_design(tx, &design)?;
    insert_design_indexes(tx, &design)?;
    Ok(design)
}

pub(crate) fn rename_design(
    tx: &WriteTransaction,
    id: DesignId,
    new_name: &str,
) -> Result<Design, StoreError> {
    let new_name = validate_name(new_name)?;
    let old = read_design(tx, id)?.ok_or(StoreError::DesignNotFound(id))?;
    let mut design = old.clone();
    design.name = new_name;
    design.updated_at = now_millis();
    write_design(tx, &design)?;
    update_design_indexes(tx, &old, &design)?;
    Ok(design)
}

pub(crate) fn move_design(
    tx: &WriteTransaction,
    id: DesignId,
    target_project_id: ProjectId,
) -> Result<Design, StoreError> {
    if read_project(tx, target_project_id)?.is_none() {
        return Err(StoreError::ProjectNotFound(target_project_id));
    }
    let old = read_design(tx, id)?.ok_or(StoreError::DesignNotFound(id))?;
    let mut design = old.clone();
    design.project_id = target_project_id;
    design.file_path =
        DocumentFiles::design_relative_path(target_project_id, design.id, design.kind);
    design.updated_at = now_millis();
    write_design(tx, &design)?;
    update_design_indexes(tx, &old, &design)?;
    Ok(design)
}

pub(crate) fn delete_design_in(
    tx: &WriteTransaction,
    id: DesignId,
) -> Result<Option<Design>, StoreError> {
    let Some(design) = read_design(tx, id)? else {
        return Ok(None);
    };
    remove_design_indexes(tx, &design)?;
    remove_recent_for_design(tx, id)?;
    libraries::remove_libraries_for_design(tx, id)?;
    {
        let mut pending = tx.open_table(PENDING_WRITES_TABLE)?;
        pending.remove(id.as_bytes().as_slice())?;
    }
    let mut designs = tx.open_table(DESIGNS_TABLE)?;
    designs.remove(id.as_bytes().as_slice())?;
    Ok(Some(design))
}

pub(crate) fn set_design_thumbnail(
    tx: &WriteTransaction,
    id: DesignId,
    thumbnail: Option<String>,
) -> Result<Design, StoreError> {
    let mut design = read_design(tx, id)?.ok_or(StoreError::DesignNotFound(id))?;
    design.thumbnail = thumbnail;
    design.updated_at = now_millis();
    write_design(tx, &design)?;
    Ok(design)
}

fn decode_be_u64(value: &[u8]) -> Option<u64> {
    let bytes: [u8; 8] = value.try_into().ok()?;
    Some(u64::from_be_bytes(bytes))
}

fn remove_recent_for_design(tx: &WriteTransaction, design_id: DesignId) -> Result<(), StoreError> {
    let mut ids = tx.open_table(RECENT_IDS_TABLE)?;
    let seq = match ids.get(design_id.as_bytes().as_slice())? {
        Some(value) => decode_be_u64(value.value())
            .ok_or_else(|| StoreError::corrupt("recents_by_design", "malformed sequence"))?,
        None => return Ok(()),
    };
    let seq_bytes = seq.to_be_bytes();
    {
        let mut recents = tx.open_table(RECENTS_TABLE)?;
        recents.remove(seq_bytes.as_slice())?;
    }
    ids.remove(design_id.as_bytes().as_slice())?;
    Ok(())
}

fn trim_recents(tx: &WriteTransaction) -> Result<(), StoreError> {
    let limit = u64::try_from(MAX_RECENTS).unwrap_or(u64::MAX);
    let mut recents = tx.open_table(RECENTS_TABLE)?;
    if recents.len()? <= limit {
        return Ok(());
    }
    let mut ids = tx.open_table(RECENT_IDS_TABLE)?;
    while recents.len()? > limit {
        let oldest = match recents.first()? {
            Some((key, value)) => {
                let seq = decode_be_u64(key.value())
                    .ok_or_else(|| StoreError::corrupt("recents", "malformed sequence key"))?;
                let design_id = Uuid::from_slice(value.value())
                    .map_err(|_| StoreError::corrupt("recents", "malformed design identifier"))?;
                Some((seq, design_id))
            }
            None => None,
        };
        let Some((seq, design_id)) = oldest else {
            break;
        };
        recents.remove(seq.to_be_bytes().as_slice())?;
        ids.remove(design_id.as_bytes().as_slice())?;
    }
    Ok(())
}

pub(crate) fn touch_design(tx: &WriteTransaction, id: DesignId) -> Result<Design, StoreError> {
    let mut design = read_design(tx, id)?.ok_or(StoreError::DesignNotFound(id))?;
    let now = now_millis();
    design.last_opened_at = Some(now);
    write_design(tx, &design)?;

    remove_recent_for_design(tx, id)?;
    let seq = {
        let mut meta = tx.open_table(META_TABLE)?;
        let current = match meta.get(RECENTS_SEQ_KEY)? {
            Some(value) => decode_be_u64(value.value()).ok_or_else(|| {
                StoreError::corrupt("meta", format!("{RECENTS_SEQ_KEY} is not a u64"))
            })?,
            None => 0,
        };
        let seq = current.saturating_add(1);
        meta.insert(RECENTS_SEQ_KEY, seq.to_be_bytes().as_slice())?;
        seq
    };
    let seq_bytes = seq.to_be_bytes();
    {
        let mut recents = tx.open_table(RECENTS_TABLE)?;
        recents.insert(seq_bytes.as_slice(), id.as_bytes().as_slice())?;
    }
    {
        let mut ids = tx.open_table(RECENT_IDS_TABLE)?;
        ids.insert(id.as_bytes().as_slice(), seq_bytes.as_slice())?;
    }
    trim_recents(tx)?;
    Ok(design)
}

pub(crate) fn record_saved_metadata(
    tx: &WriteTransaction,
    id: DesignId,
    content_hash: String,
    size: u64,
    modified_at: UnixMillis,
    saved_at: UnixMillis,
) -> Result<Design, StoreError> {
    let mut design = read_design(tx, id)?.ok_or(StoreError::DesignNotFound(id))?;
    let old_updated_at = design.updated_at;
    design.content_hash = Some(content_hash);
    design.size = size;
    design.file_mtime = Some(modified_at);
    design.updated_at = saved_at;
    design.version = design.version.saturating_add(1);
    write_design(tx, &design)?;
    replace_updated_index(tx, id, old_updated_at, saved_at)?;
    Ok(design)
}

pub(crate) fn finish_pending_write(
    tx: &WriteTransaction,
    pending: &PendingWrite,
    actual_mtime: UnixMillis,
) -> Result<bool, StoreError> {
    let mut finalized = false;
    if let Some(mut design) = read_design(tx, pending.design_id)?
        && design.file_path == pending.final_path
    {
        let old_updated_at = design.updated_at;
        design.content_hash = Some(pending.new_hash.clone());
        design.size = pending.new_size;
        design.file_mtime = Some(actual_mtime);
        design.updated_at = pending.started_at;
        design.version = design.version.saturating_add(1);
        write_design(tx, &design)?;
        replace_updated_index(tx, pending.design_id, old_updated_at, pending.started_at)?;
        finalized = true;
    }
    let mut table = tx.open_table(PENDING_WRITES_TABLE)?;
    table.remove(pending.design_id.as_bytes().as_slice())?;
    Ok(finalized)
}

pub(crate) fn put_pending_write(
    tx: &WriteTransaction,
    pending: &PendingWrite,
) -> Result<(), StoreError> {
    let payload = encode(pending)?;
    let mut table = tx.open_table(PENDING_WRITES_TABLE)?;
    table.insert(pending.design_id.as_bytes().as_slice(), payload.as_slice())?;
    Ok(())
}

pub(crate) fn remove_pending_write(
    tx: &WriteTransaction,
    design_id: DesignId,
) -> Result<(), StoreError> {
    let mut table = tx.open_table(PENDING_WRITES_TABLE)?;
    table.remove(design_id.as_bytes().as_slice())?;
    Ok(())
}

pub(crate) fn clear_recents(tx: &WriteTransaction) -> Result<(), StoreError> {
    let recent_keys: Vec<Vec<u8>> = {
        let recents = tx.open_table(RECENTS_TABLE)?;
        let mut keys = Vec::new();
        for entry in recents.iter()? {
            let (key, _) = entry?;
            keys.push(key.value().to_vec());
        }
        keys
    };
    {
        let mut recents = tx.open_table(RECENTS_TABLE)?;
        for key in recent_keys {
            recents.remove(key.as_slice())?;
        }
    }
    let id_keys: Vec<Vec<u8>> = {
        let ids = tx.open_table(RECENT_IDS_TABLE)?;
        let mut keys = Vec::new();
        for entry in ids.iter()? {
            let (key, _) = entry?;
            keys.push(key.value().to_vec());
        }
        keys
    };
    {
        let mut ids = tx.open_table(RECENT_IDS_TABLE)?;
        for key in id_keys {
            ids.remove(key.as_slice())?;
        }
    }
    let mut meta = tx.open_table(META_TABLE)?;
    meta.remove(RECENTS_SEQ_KEY)?;
    Ok(())
}

pub(crate) fn import_project(
    tx: &WriteTransaction,
    requested_id: Option<ProjectId>,
    name: &str,
    metadata: Value,
    created_at: UnixMillis,
    updated_at: UnixMillis,
) -> Result<(Project, bool), StoreError> {
    let name = validate_name(name)?;
    let (id, remapped) = match requested_id {
        Some(id) => {
            if read_project(tx, id)?.is_none() {
                (id, false)
            } else {
                (unique_uuid(tx, PROJECTS_TABLE)?, true)
            }
        }
        None => (unique_uuid(tx, PROJECTS_TABLE)?, false),
    };
    let project = Project {
        id,
        name,
        created_at,
        updated_at,
        metadata,
    };
    write_project(tx, &project)?;
    insert_project_index(tx, &project)?;
    Ok((project, remapped))
}

pub(crate) fn import_design(
    tx: &WriteTransaction,
    spec: &ImportDesignSpec<'_>,
) -> Result<(Design, bool), StoreError> {
    let name = validate_name(spec.name)?;
    if read_project(tx, spec.project_id)?.is_none() {
        return Err(StoreError::ProjectNotFound(spec.project_id));
    }
    let (id, remapped) = match spec.requested_id {
        Some(id) => {
            if read_design(tx, id)?.is_none() {
                (id, false)
            } else {
                (unique_uuid(tx, DESIGNS_TABLE)?, true)
            }
        }
        None => (unique_uuid(tx, DESIGNS_TABLE)?, false),
    };
    let design = Design {
        id,
        project_id: spec.project_id,
        name,
        kind: spec.kind,
        file_path: DocumentFiles::design_relative_path(spec.project_id, id, spec.kind),
        thumbnail: None,
        size: 0,
        content_hash: None,
        created_at: spec.created_at,
        updated_at: spec.updated_at,
        last_opened_at: spec.last_opened_at,
        file_mtime: None,
        version: 0,
    };
    write_design(tx, &design)?;
    insert_design_indexes(tx, &design)?;
    Ok((design, remapped))
}

pub(crate) fn set_setting(
    tx: &WriteTransaction,
    key: &str,
    value: &Value,
) -> Result<(), StoreError> {
    validate_setting_key(key)?;
    let text = serde_json::to_string(value)?;
    let mut settings = tx.open_table(SETTINGS_TABLE)?;
    settings.insert(key, text.as_str())?;
    Ok(())
}

pub(crate) fn remove_setting(tx: &WriteTransaction, key: &str) -> Result<bool, StoreError> {
    validate_setting_key(key)?;
    let mut settings = tx.open_table(SETTINGS_TABLE)?;
    let removed = settings.remove(key)?.is_some();
    Ok(removed)
}
