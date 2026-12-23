//! Public mutating catalog methods and internal save-journal hooks.

use serde_json::Value;

use super::{Catalog, txops};
use crate::error::StoreError;
use crate::model::{
    Design, DesignId, DesignKind, ImportDesignSpec, PendingWrite, Project, ProjectId, UnixMillis,
};

impl Catalog {
    /// Creates a project with a validated display name and metadata.
    pub fn create_project(&self, name: &str, metadata: Value) -> Result<Project, StoreError> {
        self.batch(|batch| batch.create_project(name, metadata))
    }

    /// Renames a project and updates its search index entry.
    pub fn rename_project(&self, id: ProjectId, new_name: &str) -> Result<Project, StoreError> {
        self.batch(|batch| batch.rename_project(id, new_name))
    }

    /// Replaces a project's free-form metadata.
    pub fn update_project_metadata(
        &self,
        id: ProjectId,
        metadata: Value,
    ) -> Result<Project, StoreError> {
        self.batch(|batch| batch.update_project_metadata(id, metadata))
    }

    /// Deletes a project and all its designs; returns the deleted design IDs.
    pub fn delete_project(&self, id: ProjectId) -> Result<Vec<DesignId>, StoreError> {
        self.batch(|batch| batch.delete_project(id))
    }

    /// Creates a design in a project and assigns its canonical library path.
    pub fn create_design(
        &self,
        project_id: ProjectId,
        name: &str,
        kind: DesignKind,
    ) -> Result<Design, StoreError> {
        self.batch(|batch| batch.create_design(project_id, name, kind))
    }

    /// Renames a design and updates its search index entries.
    pub fn rename_design(&self, id: DesignId, new_name: &str) -> Result<Design, StoreError> {
        self.batch(|batch| batch.rename_design(id, new_name))
    }

    /// Moves a design to another project in the catalog (files are moved by `Store`).
    pub fn move_design(
        &self,
        id: DesignId,
        target_project_id: ProjectId,
    ) -> Result<Design, StoreError> {
        self.batch(|batch| batch.move_design(id, target_project_id))
    }

    /// Deletes a design record and its indexes.
    pub fn delete_design(&self, id: DesignId) -> Result<Design, StoreError> {
        self.batch(|batch| batch.delete_design(id))
    }

    /// Updates `last_opened_at` and moves the design to the front of the recent list.
    pub fn touch_design(&self, id: DesignId) -> Result<Design, StoreError> {
        self.batch(|batch| batch.touch_design(id))
    }

    /// Sets or clears a design's thumbnail path.
    pub fn set_design_thumbnail(
        &self,
        id: DesignId,
        thumbnail: Option<String>,
    ) -> Result<Design, StoreError> {
        self.batch(|batch| batch.set_design_thumbnail(id, thumbnail))
    }

    /// Records a design as the most recently opened file.
    pub fn record_recent(&self, id: DesignId) -> Result<Design, StoreError> {
        self.touch_design(id)
    }

    /// Returns the most recently opened designs, newest first.
    pub fn list_recent(&self, limit: usize) -> Result<Vec<Design>, StoreError> {
        self.recent_designs(limit.min(super::MAX_RECENTS))
    }

    /// Clears the recent files list.
    pub fn clear_recent(&self) -> Result<(), StoreError> {
        self.batch(|batch| txops::clear_recents(&batch.tx))
    }

    pub(crate) fn import_project_record(
        &self,
        requested_id: Option<ProjectId>,
        name: &str,
        metadata: Value,
        created_at: UnixMillis,
        updated_at: UnixMillis,
    ) -> Result<(Project, bool), StoreError> {
        self.batch(|batch| {
            txops::import_project(
                &batch.tx,
                requested_id,
                name,
                metadata,
                created_at,
                updated_at,
            )
        })
    }

    pub(crate) fn import_design_record(
        &self,
        spec: &ImportDesignSpec<'_>,
    ) -> Result<(Design, bool), StoreError> {
        self.batch(|batch| txops::import_design(&batch.tx, spec))
    }

    /// Stores a JSON setting value.
    pub fn set_setting(&self, key: &str, value: &Value) -> Result<(), StoreError> {
        self.batch(|batch| batch.set_setting(key, value))
    }

    /// Removes a setting; returns whether it existed.
    pub fn remove_setting(&self, key: &str) -> Result<bool, StoreError> {
        self.batch(|batch| batch.remove_setting(key))
    }

    pub(crate) fn put_pending_write(&self, pending: &PendingWrite) -> Result<(), StoreError> {
        self.batch(|batch| {
            txops::put_pending_write(&batch.tx, pending)?;
            Ok(())
        })
    }

    pub(crate) fn clear_pending_write(&self, design_id: DesignId) -> Result<(), StoreError> {
        self.batch(|batch| {
            txops::remove_pending_write(&batch.tx, design_id)?;
            Ok(())
        })
    }

    pub(crate) fn finalize_saved_document(
        &self,
        design_id: DesignId,
        content_hash: String,
        size: u64,
        modified_at: UnixMillis,
        saved_at: UnixMillis,
    ) -> Result<Design, StoreError> {
        self.batch(|batch| {
            let design = txops::record_saved_metadata(
                &batch.tx,
                design_id,
                content_hash,
                size,
                modified_at,
                saved_at,
            )?;
            txops::remove_pending_write(&batch.tx, design_id)?;
            Ok(design)
        })
    }

    pub(crate) fn finish_recovered_pending(
        &self,
        pending: &PendingWrite,
        modified_at: UnixMillis,
    ) -> Result<bool, StoreError> {
        self.batch(|batch| txops::finish_pending_write(&batch.tx, pending, modified_at))
    }
}
