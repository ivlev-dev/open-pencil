//! Batched catalog mutations inside a single durable redb transaction.

use redb::WriteTransaction;
use serde_json::Value;

use super::txops;
use crate::error::StoreError;
use crate::model::{Design, DesignId, DesignKind, Project, ProjectId};

/// A set of catalog mutations applied atomically by [`crate::Catalog::batch`].
pub struct CatalogBatch {
    pub(crate) tx: WriteTransaction,
}

impl CatalogBatch {
    pub(crate) fn commit(self) -> Result<(), StoreError> {
        Ok(self.tx.commit()?)
    }

    /// Creates a project in this batch.
    pub fn create_project(&mut self, name: &str, metadata: Value) -> Result<Project, StoreError> {
        txops::create_project(&self.tx, name, metadata)
    }

    /// Renames a project in this batch.
    pub fn rename_project(&mut self, id: ProjectId, new_name: &str) -> Result<Project, StoreError> {
        txops::rename_project(&self.tx, id, new_name)
    }

    /// Replaces a project's metadata in this batch.
    pub fn update_project_metadata(
        &mut self,
        id: ProjectId,
        metadata: Value,
    ) -> Result<Project, StoreError> {
        txops::update_project_metadata(&self.tx, id, metadata)
    }

    /// Deletes a project and all its designs in this batch.
    pub fn delete_project(&mut self, id: ProjectId) -> Result<Vec<DesignId>, StoreError> {
        txops::delete_project(&self.tx, id)
    }

    /// Creates a design in this batch.
    pub fn create_design(
        &mut self,
        project_id: ProjectId,
        name: &str,
        kind: DesignKind,
    ) -> Result<Design, StoreError> {
        txops::create_design(&self.tx, project_id, name, kind)
    }

    /// Renames a design in this batch.
    pub fn rename_design(&mut self, id: DesignId, new_name: &str) -> Result<Design, StoreError> {
        txops::rename_design(&self.tx, id, new_name)
    }

    /// Moves a design to another project in this batch.
    pub fn move_design(
        &mut self,
        id: DesignId,
        target_project_id: ProjectId,
    ) -> Result<Design, StoreError> {
        txops::move_design(&self.tx, id, target_project_id)
    }

    /// Deletes a design in this batch.
    pub fn delete_design(&mut self, id: DesignId) -> Result<Design, StoreError> {
        txops::delete_design_in(&self.tx, id)?.ok_or(StoreError::DesignNotFound(id))
    }

    /// Marks a design as opened now and updates the recent list.
    pub fn touch_design(&mut self, id: DesignId) -> Result<Design, StoreError> {
        txops::touch_design(&self.tx, id)
    }

    /// Sets or clears a design's thumbnail path.
    pub fn set_design_thumbnail(
        &mut self,
        id: DesignId,
        thumbnail: Option<String>,
    ) -> Result<Design, StoreError> {
        txops::set_design_thumbnail(&self.tx, id, thumbnail)
    }

    /// Sets a JSON setting in this batch.
    pub fn set_setting(&mut self, key: &str, value: &Value) -> Result<(), StoreError> {
        txops::set_setting(&self.tx, key, value)
    }

    /// Removes a setting in this batch; returns whether it existed.
    pub fn remove_setting(&mut self, key: &str) -> Result<bool, StoreError> {
        txops::remove_setting(&self.tx, key)
    }
}
