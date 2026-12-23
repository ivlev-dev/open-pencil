//! High-level store combining the redb catalog with canonical document files.

use std::collections::HashSet;
use std::path::Path;

use crate::catalog::Catalog;
use crate::error::StoreError;
use crate::files::{CATALOG_FILE_NAME, DocumentFiles, validate_relative_path};
use crate::hash::{now_millis, sha256_hex};
use crate::model::{
    Design, DesignId, DocumentStatus, PendingWrite, PendingWriteState, ProjectId, RecoveryEvent,
    RecoveryReport,
};

fn ignore_cleanup<T>(_result: Result<T, StoreError>) {}

/// Local library store: a redb catalog plus atomic document files under one data directory.
pub struct Store {
    catalog: Catalog,
    files: DocumentFiles,
}

impl Store {
    /// Opens the store rooted at `data_dir`, creating private directories and the catalog.
    pub fn open(data_dir: impl AsRef<Path>) -> Result<Self, StoreError> {
        let files = DocumentFiles::new(data_dir)?;
        let catalog_path = files.root().join(CATALOG_FILE_NAME);
        let catalog = Catalog::open(catalog_path)?;
        Ok(Self { catalog, files })
    }

    /// Opens the store and immediately runs crash recovery, returning its report.
    pub fn open_and_recover(
        data_dir: impl AsRef<Path>,
    ) -> Result<(Self, RecoveryReport), StoreError> {
        let store = Self::open(data_dir)?;
        let report = store.recover()?;
        Ok((store, report))
    }

    /// Opens the platform default data directory.
    pub fn open_default() -> Result<Self, StoreError> {
        let files = DocumentFiles::app_default()?;
        let catalog = Catalog::open(files.root().join(CATALOG_FILE_NAME))?;
        Ok(Self { catalog, files })
    }

    /// Access the catalog for direct project/design/settings operations.
    pub fn catalog(&self) -> &Catalog {
        &self.catalog
    }

    /// Access the document file storage.
    pub fn files(&self) -> &DocumentFiles {
        &self.files
    }

    /// Saves a design document atomically, refusing to overwrite external modifications.
    ///
    /// The write is journaled in `pending_writes` before the temp file is created, written and
    /// synced, renamed over the canonical path, and finally recorded in the catalog.
    pub fn save_document(&self, design_id: DesignId, bytes: &[u8]) -> Result<Design, StoreError> {
        self.save_document_with_policy(design_id, bytes, false)
    }

    /// Saves a design document atomically, overwriting any external change on disk.
    pub fn save_document_force(
        &self,
        design_id: DesignId,
        bytes: &[u8],
    ) -> Result<Design, StoreError> {
        self.save_document_with_policy(design_id, bytes, true)
    }

    fn save_document_with_policy(
        &self,
        design_id: DesignId,
        bytes: &[u8],
        force: bool,
    ) -> Result<Design, StoreError> {
        let design = self
            .catalog
            .get_design(design_id)?
            .ok_or(StoreError::DesignNotFound(design_id))?;
        let _lock =
            self.files
                .try_lock(&design.file_path)?
                .ok_or_else(|| StoreError::DocumentLocked {
                    path: design.file_path.clone(),
                })?;
        let design = self
            .catalog
            .get_design(design_id)?
            .ok_or(StoreError::DesignNotFound(design_id))?;
        if !force {
            self.ensure_not_modified_externally(&design)?;
        }
        let started_at = now_millis();
        let new_hash = sha256_hex(bytes);
        let new_size = u64::try_from(bytes.len()).unwrap_or(u64::MAX);
        let temp_relative = self.files.generate_temp_relative(&design.file_path)?;
        let pending = PendingWrite {
            design_id,
            project_id: design.project_id,
            temp_path: temp_relative,
            final_path: design.file_path.clone(),
            new_hash: new_hash.clone(),
            new_size,
            previous_hash: design.content_hash.clone(),
            started_at,
            state: PendingWriteState::Prepared,
        };
        self.catalog.put_pending_write(&pending)?;

        let staged = match self
            .files
            .write_staged_at_with_hash(&pending.temp_path, bytes, new_hash)
        {
            Ok(staged) => staged,
            Err(err) => {
                ignore_cleanup(self.catalog.clear_pending_write(design_id));
                return Err(err);
            }
        };
        let fingerprint = match self.files.promote_staged(&staged, &pending.final_path) {
            Ok(fingerprint) => fingerprint,
            Err(err) => {
                let final_matches = self
                    .files
                    .exists(&pending.final_path)
                    .and_then(|exists| {
                        if exists {
                            self.files.hash_file(&pending.final_path)
                        } else {
                            Ok(String::new())
                        }
                    })
                    .is_ok_and(|hash| hash == staged.fingerprint.content_hash);
                ignore_cleanup(self.files.discard_staged(&pending.temp_path));
                if !final_matches {
                    ignore_cleanup(self.catalog.clear_pending_write(design_id));
                }
                return Err(err);
            }
        };
        self.catalog.finalize_saved_document(
            design_id,
            fingerprint.content_hash,
            fingerprint.size,
            fingerprint.modified_at,
            started_at,
        )
    }

    fn ensure_not_modified_externally(&self, design: &Design) -> Result<(), StoreError> {
        if !self.files.exists(&design.file_path)? {
            return Ok(());
        }
        let fingerprint = self.files.fingerprint(&design.file_path)?;
        if design.content_hash.as_deref() != Some(fingerprint.content_hash.as_str()) {
            return Err(StoreError::ExternalModification {
                path: design.file_path.clone(),
                expected_hash: design.content_hash.clone(),
                actual_hash: fingerprint.content_hash,
            });
        }
        Ok(())
    }

    /// Loads a design document's bytes from its canonical file.
    pub fn load_document(&self, design_id: DesignId) -> Result<Vec<u8>, StoreError> {
        let design = self
            .catalog
            .get_design(design_id)?
            .ok_or(StoreError::DesignNotFound(design_id))?;
        self.files.read(&design.file_path).map_err(|err| match err {
            StoreError::FileNotFound { .. } => StoreError::DocumentNotFound(design_id),
            other => other,
        })
    }

    /// Deletes a design record together with its document and thumbnail files.
    pub fn delete_design(&self, design_id: DesignId) -> Result<Design, StoreError> {
        let design = self
            .catalog
            .get_design(design_id)?
            .ok_or(StoreError::DesignNotFound(design_id))?;
        let _lock =
            self.files
                .try_lock(&design.file_path)?
                .ok_or_else(|| StoreError::DocumentLocked {
                    path: design.file_path.clone(),
                })?;
        if let Some(pending) = self.catalog.pending_write(design_id)? {
            ignore_cleanup(self.files.discard_staged(&pending.temp_path));
        }
        if self.files.exists(&design.file_path)? {
            self.files.delete(&design.file_path)?;
        }
        if let Some(thumbnail) = design.thumbnail.as_deref()
            && self.files.exists(thumbnail)?
        {
            self.files.delete(thumbnail)?;
        }
        let default_thumbnail = DocumentFiles::thumbnail_relative_path(design_id);
        if self.files.exists(&default_thumbnail)? {
            self.files.delete(&default_thumbnail)?;
        }
        self.catalog.delete_design(design_id)
    }

    /// Deletes a project, all its design files, and its catalog records.
    pub fn delete_project(&self, project_id: ProjectId) -> Result<Vec<DesignId>, StoreError> {
        if self.catalog.get_project(project_id)?.is_none() {
            return Err(StoreError::ProjectNotFound(project_id));
        }
        let designs = self.catalog.list_designs(project_id)?;
        let mut locks = Vec::with_capacity(designs.len());
        for design in &designs {
            let lock = self.files.try_lock(&design.file_path)?.ok_or_else(|| {
                StoreError::DocumentLocked {
                    path: design.file_path.clone(),
                }
            })?;
            locks.push(lock);
        }
        for design in &designs {
            if let Some(pending) = self.catalog.pending_write(design.id)? {
                ignore_cleanup(self.files.discard_staged(&pending.temp_path));
            }
            if self.files.exists(&design.file_path)? {
                self.files.delete(&design.file_path)?;
            }
            if let Some(thumbnail) = design.thumbnail.as_deref()
                && self.files.exists(thumbnail)?
            {
                self.files.delete(thumbnail)?;
            }
            let default_thumbnail = DocumentFiles::thumbnail_relative_path(design.id);
            if self.files.exists(&default_thumbnail)? {
                self.files.delete(&default_thumbnail)?;
            }
        }
        drop(locks);
        self.catalog.delete_project(project_id)
    }

    /// Moves a design to another project, moving its document file too.
    pub fn move_design(
        &self,
        design_id: DesignId,
        target_project_id: ProjectId,
    ) -> Result<Design, StoreError> {
        let design = self
            .catalog
            .get_design(design_id)?
            .ok_or(StoreError::DesignNotFound(design_id))?;
        if self.catalog.get_project(target_project_id)?.is_none() {
            return Err(StoreError::ProjectNotFound(target_project_id));
        }
        if design.project_id == target_project_id {
            return Ok(design);
        }
        let _lock =
            self.files
                .try_lock(&design.file_path)?
                .ok_or_else(|| StoreError::DocumentLocked {
                    path: design.file_path.clone(),
                })?;
        let new_path =
            DocumentFiles::design_relative_path(target_project_id, design_id, design.kind);
        let moved = self.files.rename_file(&design.file_path, &new_path)?;
        match self.catalog.move_design(design_id, target_project_id) {
            Ok(updated) => Ok(updated),
            Err(err) => {
                if moved {
                    ignore_cleanup(self.files.rename_file(&new_path, &design.file_path));
                }
                Err(err)
            }
        }
    }

    /// Compares a design record with the document file currently on disk.
    pub fn document_status(&self, design_id: DesignId) -> Result<DocumentStatus, StoreError> {
        let design = self
            .catalog
            .get_design(design_id)?
            .ok_or(StoreError::DesignNotFound(design_id))?;
        if !self.files.exists(&design.file_path)? {
            return Ok(if design.content_hash.is_none() {
                DocumentStatus::NeverSaved
            } else {
                DocumentStatus::Missing
            });
        }
        let fingerprint = self.files.fingerprint(&design.file_path)?;
        if design.content_hash.as_deref() == Some(fingerprint.content_hash.as_str()) {
            Ok(DocumentStatus::InSync)
        } else {
            Ok(DocumentStatus::ModifiedExternally {
                expected_hash: design.content_hash.clone(),
                actual_hash: fingerprint.content_hash,
                expected_size: design.size,
                actual_size: fingerprint.size,
            })
        }
    }

    /// Saves a PNG thumbnail for a design and records its path in the catalog.
    pub fn save_thumbnail(&self, design_id: DesignId, bytes: &[u8]) -> Result<Design, StoreError> {
        if self.catalog.get_design(design_id)?.is_none() {
            return Err(StoreError::DesignNotFound(design_id));
        }
        let relative = DocumentFiles::thumbnail_relative_path(design_id);
        self.files.write_atomic(&relative, bytes)?;
        self.catalog.set_design_thumbnail(design_id, Some(relative))
    }

    /// Loads a design's thumbnail if one has been saved.
    pub fn load_thumbnail(&self, design_id: DesignId) -> Result<Option<Vec<u8>>, StoreError> {
        let design = self
            .catalog
            .get_design(design_id)?
            .ok_or(StoreError::DesignNotFound(design_id))?;
        let Some(relative) = design.thumbnail.as_deref() else {
            return Ok(None);
        };
        match self.files.read(relative) {
            Ok(bytes) => Ok(Some(bytes)),
            Err(StoreError::FileNotFound { .. }) => Ok(None),
            Err(err) => Err(err),
        }
    }

    /// Completes or discards unfinished saves from the journal and removes stray temp files.
    pub fn recover(&self) -> Result<RecoveryReport, StoreError> {
        let pending_writes = self.catalog.pending_writes()?;
        let mut events = Vec::new();
        let mut referenced_temps = HashSet::new();

        for pending in pending_writes {
            let valid_paths = validate_relative_path(&pending.temp_path).is_ok()
                && validate_relative_path(&pending.final_path).is_ok();
            if !valid_paths {
                self.catalog.clear_pending_write(pending.design_id)?;
                events.push(RecoveryEvent::DiscardedPending {
                    design_id: pending.design_id,
                });
                continue;
            }
            referenced_temps.insert(pending.temp_path.clone());

            let Some(design) = self.catalog.get_design(pending.design_id)? else {
                ignore_cleanup(self.files.discard_staged(&pending.temp_path));
                self.catalog.clear_pending_write(pending.design_id)?;
                events.push(RecoveryEvent::DiscardedPending {
                    design_id: pending.design_id,
                });
                continue;
            };
            if design.file_path != pending.final_path {
                ignore_cleanup(self.files.discard_staged(&pending.temp_path));
                self.catalog.clear_pending_write(pending.design_id)?;
                events.push(RecoveryEvent::DiscardedPending {
                    design_id: pending.design_id,
                });
                continue;
            }

            let final_fingerprint = if self.files.exists(&pending.final_path)? {
                Some(self.files.fingerprint(&pending.final_path)?)
            } else {
                None
            };
            if let Some(fingerprint) = &final_fingerprint
                && fingerprint.content_hash == pending.new_hash
            {
                let finalized = self
                    .catalog
                    .finish_recovered_pending(&pending, fingerprint.modified_at)?;
                events.push(if finalized {
                    RecoveryEvent::CompletedFromFinal {
                        design_id: pending.design_id,
                    }
                } else {
                    RecoveryEvent::DiscardedPending {
                        design_id: pending.design_id,
                    }
                });
                continue;
            }

            if self.files.exists(&pending.temp_path)? {
                let temp_fingerprint = self.files.fingerprint(&pending.temp_path)?;
                if temp_fingerprint.content_hash == pending.new_hash {
                    let promoted = self.files.promote_known(
                        &pending.temp_path,
                        &pending.final_path,
                        &pending.new_hash,
                    )?;
                    let finalized = self
                        .catalog
                        .finish_recovered_pending(&pending, promoted.modified_at)?;
                    events.push(if finalized {
                        RecoveryEvent::RolledForwardFromTemp {
                            design_id: pending.design_id,
                        }
                    } else {
                        RecoveryEvent::DiscardedPending {
                            design_id: pending.design_id,
                        }
                    });
                } else {
                    ignore_cleanup(self.files.discard_staged(&pending.temp_path));
                    self.catalog.clear_pending_write(pending.design_id)?;
                    events.push(RecoveryEvent::DiscardedPending {
                        design_id: pending.design_id,
                    });
                }
            } else {
                self.catalog.clear_pending_write(pending.design_id)?;
                events.push(RecoveryEvent::DiscardedPending {
                    design_id: pending.design_id,
                });
            }
        }

        for path in self.files.cleanup_stray_temps(&referenced_temps)? {
            events.push(RecoveryEvent::RemovedStrayTemp { path });
        }
        Ok(RecoveryReport { events })
    }
}

impl std::fmt::Debug for Store {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Store")
            .field("root", &self.files.root())
            .finish_non_exhaustive()
    }
}
