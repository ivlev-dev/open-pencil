//! Read-side catalog queries over redb read transactions.

use std::collections::BTreeMap;

use redb::{ReadTransaction, ReadableDatabase, ReadableTable};
use serde_json::Value;
use uuid::Uuid;

use super::txops;
use super::{
    Catalog, DESIGNS_BY_NAME_TABLE, DESIGNS_BY_PROJECT_TABLE, DESIGNS_BY_UPDATED_TABLE,
    DESIGNS_TABLE, PENDING_WRITES_TABLE, PROJECT_NAMES_TABLE, PROJECTS_TABLE, RECENTS_TABLE,
    SETTINGS_TABLE,
};
use crate::error::StoreError;
use crate::model::{
    CatalogQuery, Design, DesignId, DesignSort, PendingWrite, Project, ProjectId, ProjectSort,
};

fn decode_uuid(value: &[u8], table: &'static str) -> Result<Uuid, StoreError> {
    Uuid::from_slice(value).map_err(|_| StoreError::corrupt(table, "malformed identifier"))
}

fn read_project_in(read: &ReadTransaction, id: ProjectId) -> Result<Option<Project>, StoreError> {
    let raw = {
        let table = read.open_table(PROJECTS_TABLE)?;
        table
            .get(id.as_bytes().as_slice())?
            .map(|value| value.value().to_vec())
    };
    raw.map(|bytes| txops::decode("projects", &bytes))
        .transpose()
}

fn read_design_in(read: &ReadTransaction, id: DesignId) -> Result<Option<Design>, StoreError> {
    let raw = {
        let table = read.open_table(DESIGNS_TABLE)?;
        table
            .get(id.as_bytes().as_slice())?
            .map(|value| value.value().to_vec())
    };
    raw.map(|bytes| txops::decode("designs", &bytes))
        .transpose()
}

fn all_projects(read: &ReadTransaction) -> Result<Vec<Project>, StoreError> {
    let raw: Vec<Vec<u8>> = {
        let table = read.open_table(PROJECTS_TABLE)?;
        let mut items = Vec::new();
        for entry in table.iter()? {
            let (_, value) = entry?;
            items.push(value.value().to_vec());
        }
        items
    };
    raw.iter()
        .map(|bytes| txops::decode("projects", bytes))
        .collect()
}

fn project_ids_from_names_index(
    read: &ReadTransaction,
    descending: bool,
) -> Result<Vec<Uuid>, StoreError> {
    let table = read.open_table(PROJECT_NAMES_TABLE)?;
    let mut ids = Vec::new();
    if descending {
        for entry in table.iter()?.rev() {
            let (key, _) = entry?;
            let (_, id) = txops::decode_name_key(key.value())
                .ok_or_else(|| StoreError::corrupt("project_names", "malformed key"))?;
            ids.push(id);
        }
    } else {
        for entry in table.iter()? {
            let (key, _) = entry?;
            let (_, id) = txops::decode_name_key(key.value())
                .ok_or_else(|| StoreError::corrupt("project_names", "malformed key"))?;
            ids.push(id);
        }
    }
    Ok(ids)
}

impl Catalog {
    /// Loads one project by ID.
    pub fn get_project(&self, id: ProjectId) -> Result<Option<Project>, StoreError> {
        let read = self.database.begin_read()?;
        read_project_in(&read, id)
    }

    /// Loads one design by ID.
    pub fn get_design(&self, id: DesignId) -> Result<Option<Design>, StoreError> {
        let read = self.database.begin_read()?;
        read_design_in(&read, id)
    }

    /// Lists all projects sorted by case-insensitive name.
    pub fn list_projects(&self) -> Result<Vec<Project>, StoreError> {
        self.list_projects_sorted(ProjectSort::Name, false)
    }

    /// Lists all projects with an explicit ordering.
    pub fn list_projects_sorted(
        &self,
        sort: ProjectSort,
        descending: bool,
    ) -> Result<Vec<Project>, StoreError> {
        let read = self.database.begin_read()?;
        match sort {
            ProjectSort::Name => {
                let ids = project_ids_from_names_index(&read, descending)?;
                let mut projects = Vec::with_capacity(ids.len());
                for id in ids {
                    if let Some(project) = read_project_in(&read, id)? {
                        projects.push(project);
                    }
                }
                Ok(projects)
            }
            ProjectSort::CreatedAt => {
                let mut projects = all_projects(&read)?;
                projects.sort_by(|a, b| {
                    a.created_at
                        .cmp(&b.created_at)
                        .then_with(|| {
                            txops::normalize_name(&a.name).cmp(&txops::normalize_name(&b.name))
                        })
                        .then_with(|| a.id.cmp(&b.id))
                });
                if descending {
                    projects.reverse();
                }
                Ok(projects)
            }
            ProjectSort::UpdatedAt => {
                let mut projects = all_projects(&read)?;
                projects.sort_by(|a, b| {
                    a.updated_at
                        .cmp(&b.updated_at)
                        .then_with(|| {
                            txops::normalize_name(&a.name).cmp(&txops::normalize_name(&b.name))
                        })
                        .then_with(|| a.id.cmp(&b.id))
                });
                if descending {
                    projects.reverse();
                }
                Ok(projects)
            }
        }
    }

    /// Searches projects by case-insensitive substring of the name.
    pub fn search_projects(&self, query: &str) -> Result<Vec<Project>, StoreError> {
        let needle = query.trim().to_lowercase();
        if needle.is_empty() {
            return self.list_projects();
        }
        let read = self.database.begin_read()?;
        let ids: Vec<Uuid> = {
            let table = read.open_table(PROJECT_NAMES_TABLE)?;
            let mut ids = Vec::new();
            for entry in table.iter()? {
                let (key, _) = entry?;
                let (name_lower, id) = txops::decode_name_key(key.value())
                    .ok_or_else(|| StoreError::corrupt("project_names", "malformed key"))?;
                if name_lower.contains(&needle) {
                    ids.push(id);
                }
            }
            ids
        };
        let mut projects = Vec::with_capacity(ids.len());
        for id in ids {
            if let Some(project) = read_project_in(&read, id)? {
                projects.push(project);
            }
        }
        Ok(projects)
    }

    /// Lists designs of a project sorted by case-insensitive name.
    pub fn list_designs(&self, project_id: ProjectId) -> Result<Vec<Design>, StoreError> {
        let read = self.database.begin_read()?;
        if read_project_in(&read, project_id)?.is_none() {
            return Err(StoreError::ProjectNotFound(project_id));
        }
        let ids: Vec<Uuid> = {
            let table = read.open_table(DESIGNS_BY_PROJECT_TABLE)?;
            let prefix = *project_id.as_bytes();
            let mut ids = Vec::new();
            for entry in table.range(prefix.as_slice()..)? {
                let (key, _) = entry?;
                let bytes = key.value();
                if !bytes.starts_with(prefix.as_slice()) {
                    break;
                }
                let (_, _, id) = txops::decode_design_project_key(bytes)
                    .ok_or_else(|| StoreError::corrupt("designs_by_project", "malformed key"))?;
                ids.push(id);
            }
            ids
        };
        let mut designs = Vec::with_capacity(ids.len());
        for id in ids {
            if let Some(design) = read_design_in(&read, id)? {
                designs.push(design);
            }
        }
        Ok(designs)
    }

    /// Searches designs by case-insensitive substring of the name, optionally in one project.
    pub fn search_designs(
        &self,
        query: &str,
        project_id: Option<ProjectId>,
    ) -> Result<Vec<Design>, StoreError> {
        let search = query.trim();
        let query = CatalogQuery {
            project_id,
            kind: None,
            search: if search.is_empty() {
                None
            } else {
                Some(search.to_string())
            },
            sort: DesignSort::Name,
            descending: false,
            limit: None,
        };
        self.query_designs(&query)
    }

    /// Runs a filtered, sorted design query using catalog indexes.
    pub fn query_designs(&self, query: &CatalogQuery) -> Result<Vec<Design>, StoreError> {
        let read = self.database.begin_read()?;
        if let Some(project_id) = query.project_id
            && read_project_in(&read, project_id)?.is_none()
        {
            return Err(StoreError::ProjectNotFound(project_id));
        }
        let needle = query
            .search
            .as_deref()
            .map(str::trim)
            .filter(|text| !text.is_empty())
            .map(str::to_lowercase);

        let ids: Vec<Uuid> = if let Some(needle) = &needle {
            let table = read.open_table(DESIGNS_BY_NAME_TABLE)?;
            let mut ids = Vec::new();
            for entry in table.iter()? {
                let (key, _) = entry?;
                let (name_lower, id) = txops::decode_name_key(key.value())
                    .ok_or_else(|| StoreError::corrupt("designs_by_name", "malformed key"))?;
                if name_lower.contains(needle) {
                    ids.push(id);
                }
            }
            ids
        } else if let Some(project_id) = query.project_id {
            let table = read.open_table(DESIGNS_BY_PROJECT_TABLE)?;
            let prefix = *project_id.as_bytes();
            let mut ids = Vec::new();
            for entry in table.range(prefix.as_slice()..)? {
                let (key, _) = entry?;
                let bytes = key.value();
                if !bytes.starts_with(prefix.as_slice()) {
                    break;
                }
                let (_, _, id) = txops::decode_design_project_key(bytes)
                    .ok_or_else(|| StoreError::corrupt("designs_by_project", "malformed key"))?;
                ids.push(id);
            }
            ids
        } else if query.sort == DesignSort::UpdatedAt && !query.descending {
            let table = read.open_table(DESIGNS_BY_UPDATED_TABLE)?;
            let mut ids = Vec::new();
            for entry in table.range(..)?.rev() {
                let (key, _) = entry?;
                let (_, id) = txops::decode_updated_key(key.value())
                    .ok_or_else(|| StoreError::corrupt("designs_by_updated", "malformed key"))?;
                ids.push(id);
            }
            ids
        } else if query.sort == DesignSort::UpdatedAt {
            let table = read.open_table(DESIGNS_BY_UPDATED_TABLE)?;
            let mut ids = Vec::new();
            for entry in table.range(..)? {
                let (key, _) = entry?;
                let (_, id) = txops::decode_updated_key(key.value())
                    .ok_or_else(|| StoreError::corrupt("designs_by_updated", "malformed key"))?;
                ids.push(id);
            }
            ids
        } else {
            let table = read.open_table(DESIGNS_BY_NAME_TABLE)?;
            let mut ids = Vec::new();
            for entry in table.iter()? {
                let (key, _) = entry?;
                let (_, id) = txops::decode_name_key(key.value())
                    .ok_or_else(|| StoreError::corrupt("designs_by_name", "malformed key"))?;
                ids.push(id);
            }
            ids
        };

        let mut designs = Vec::with_capacity(ids.len());
        for id in ids {
            let Some(design) = read_design_in(&read, id)? else {
                continue;
            };
            if let Some(project_id) = query.project_id
                && design.project_id != project_id
            {
                continue;
            }
            if let Some(kind) = query.kind
                && design.kind != kind
            {
                continue;
            }
            if let Some(needle) = &needle
                && !txops::normalize_name(&design.name).contains(needle)
            {
                continue;
            }
            designs.push(design);
        }

        match query.sort {
            DesignSort::Name => designs.sort_by(|a, b| {
                txops::normalize_name(&a.name)
                    .cmp(&txops::normalize_name(&b.name))
                    .then_with(|| a.id.cmp(&b.id))
            }),
            DesignSort::CreatedAt => designs.sort_by(|a, b| {
                a.created_at
                    .cmp(&b.created_at)
                    .then_with(|| {
                        txops::normalize_name(&a.name).cmp(&txops::normalize_name(&b.name))
                    })
                    .then_with(|| a.id.cmp(&b.id))
            }),
            DesignSort::UpdatedAt => designs.sort_by(|a, b| {
                a.updated_at
                    .cmp(&b.updated_at)
                    .then_with(|| a.id.cmp(&b.id))
            }),
            DesignSort::LastOpenedAt => designs.sort_by(|a, b| {
                a.last_opened_at
                    .cmp(&b.last_opened_at)
                    .then_with(|| a.id.cmp(&b.id))
            }),
        }
        if query.descending {
            designs.reverse();
        }
        if let Some(limit) = query.limit {
            designs.truncate(limit);
        }
        Ok(designs)
    }

    /// Returns the most recently opened designs, newest first.
    pub fn recent_designs(&self, limit: usize) -> Result<Vec<Design>, StoreError> {
        if limit == 0 {
            return Ok(Vec::new());
        }
        let read = self.database.begin_read()?;
        let entries: Vec<Uuid> = {
            let table = read.open_table(RECENTS_TABLE)?;
            let mut ids = Vec::new();
            for entry in table.iter()?.rev().take(limit) {
                let (_, value) = entry?;
                ids.push(decode_uuid(value.value(), "recents")?);
            }
            ids
        };
        let mut designs = Vec::with_capacity(entries.len());
        for id in entries {
            if let Some(design) = read_design_in(&read, id)? {
                designs.push(design);
            }
        }
        Ok(designs)
    }

    /// Reads a JSON setting.
    pub fn get_setting(&self, key: &str) -> Result<Option<Value>, StoreError> {
        txops::validate_setting_key(key)?;
        let read = self.database.begin_read()?;
        let raw = {
            let table = read.open_table(SETTINGS_TABLE)?;
            table.get(key)?.map(|value| value.value().to_owned())
        };
        match raw {
            None => Ok(None),
            Some(text) => serde_json::from_str(&text)
                .map(Some)
                .map_err(|err| StoreError::corrupt("settings", err.to_string())),
        }
    }

    /// Lists all settings as a sorted map.
    pub fn list_settings(&self) -> Result<BTreeMap<String, Value>, StoreError> {
        let read = self.database.begin_read()?;
        let raw: Vec<(String, String)> = {
            let table = read.open_table(SETTINGS_TABLE)?;
            let mut items = Vec::new();
            for entry in table.iter()? {
                let (key, value) = entry?;
                items.push((key.value().to_owned(), value.value().to_owned()));
            }
            items
        };
        let mut settings = BTreeMap::new();
        for (key, text) in raw {
            let value: Value = serde_json::from_str(&text)
                .map_err(|err| StoreError::corrupt("settings", err.to_string()))?;
            settings.insert(key, value);
        }
        Ok(settings)
    }

    pub(crate) fn pending_writes(&self) -> Result<Vec<PendingWrite>, StoreError> {
        let read = self.database.begin_read()?;
        let raw: Vec<Vec<u8>> = {
            let table = read.open_table(PENDING_WRITES_TABLE)?;
            let mut items = Vec::new();
            for entry in table.iter()? {
                let (_, value) = entry?;
                items.push(value.value().to_vec());
            }
            items
        };
        raw.iter()
            .map(|bytes| txops::decode("pending_writes", bytes))
            .collect()
    }

    pub(crate) fn pending_write(
        &self,
        design_id: DesignId,
    ) -> Result<Option<PendingWrite>, StoreError> {
        let read = self.database.begin_read()?;
        let raw = {
            let table = read.open_table(PENDING_WRITES_TABLE)?;
            table
                .get(design_id.as_bytes().as_slice())?
                .map(|value| value.value().to_vec())
        };
        raw.map(|bytes| txops::decode("pending_writes", &bytes))
            .transpose()
    }
}
