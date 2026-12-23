//! Portable project bundles: ZIP archives with a manifest, documents, and thumbnails.

use std::collections::{BTreeMap, HashSet};
use std::io::Write;

use miniz_oxide::inflate::TINFLStatus;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::error::StoreError;
use crate::hash::{now_millis, sha256_hex};
use crate::model::{
    Design, DesignId, DesignKind, ImportDesignSpec, Project, ProjectId, UnixMillis,
};
use crate::store::Store;
use crate::thumbnail::{MAX_THUMBNAIL_BYTES, validate_thumbnail_png};

/// Format identifier stored in every exported project bundle manifest.
pub const PROJECT_BUNDLE_FORMAT: &str = "openpencil.project-bundle/1";

const MANIFEST_NAME: &str = "manifest.json";
const DOCUMENTS_PREFIX: &str = "documents/";
const THUMBNAILS_PREFIX: &str = "thumbnails/";

/// Limits applied when exporting or importing a project bundle.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BundleLimits {
    /// Maximum accepted or produced archive size in bytes.
    pub max_bundle_bytes: u64,
    /// Maximum manifest size in bytes.
    pub max_manifest_bytes: usize,
    /// Maximum size of one document entry in bytes.
    pub max_document_bytes: usize,
    /// Maximum size of one thumbnail entry in bytes.
    pub max_thumbnail_bytes: usize,
    /// Maximum number of designs in a bundle.
    pub max_designs: usize,
    /// Maximum number of archive entries.
    pub max_entries: usize,
}

impl Default for BundleLimits {
    fn default() -> Self {
        Self {
            max_bundle_bytes: 512 * 1024 * 1024,
            max_manifest_bytes: 1024 * 1024,
            max_document_bytes: 256 * 1024 * 1024,
            max_thumbnail_bytes: MAX_THUMBNAIL_BYTES,
            max_designs: 10_000,
            max_entries: 20_001,
        }
    }
}

/// Project record stored in a bundle manifest.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BundleProject {
    /// Original project identifier.
    pub id: ProjectId,
    /// Display name.
    pub name: String,
    /// Free-form project metadata.
    #[serde(default)]
    pub metadata: Value,
    /// Creation timestamp.
    pub created_at: UnixMillis,
    /// Last update timestamp.
    pub updated_at: UnixMillis,
}

/// File descriptor stored in a bundle manifest.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BundleFile {
    /// Path of the file inside the bundle archive.
    pub path: String,
    /// Uncompressed size in bytes.
    pub size: u64,
    /// Lowercase SHA-256 hex digest.
    pub sha256: String,
}

/// Design record stored in a bundle manifest.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BundleDesign {
    /// Original design identifier.
    pub id: DesignId,
    /// Display name.
    pub name: String,
    /// Document kind.
    pub kind: DesignKind,
    /// Creation timestamp.
    pub created_at: UnixMillis,
    /// Last update timestamp.
    pub updated_at: UnixMillis,
    /// Last open timestamp, if ever.
    #[serde(default)]
    pub last_opened_at: Option<UnixMillis>,
    /// Document archive entry, absent for a never-saved design.
    #[serde(default)]
    pub document: Option<BundleFile>,
    /// Thumbnail PNG entry, if one was saved.
    #[serde(default)]
    pub thumbnail: Option<BundleFile>,
}

/// Manifest stored as `manifest.json` inside a project bundle.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProjectBundleManifest {
    /// Format identifier; must equal [`PROJECT_BUNDLE_FORMAT`].
    pub format: String,
    /// Export timestamp.
    pub exported_at: UnixMillis,
    /// Exported project metadata.
    pub project: BundleProject,
    /// Exported designs in catalog order.
    pub designs: Vec<BundleDesign>,
}

/// Result of importing a project bundle.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImportBundleReport {
    /// Created project record.
    pub project: Project,
    /// Created designs in manifest order.
    pub designs: Vec<Design>,
    /// Whether the original project identifier collided and was remapped.
    pub remapped_project: bool,
    /// Number of original design identifiers that collided and were remapped.
    pub remapped_designs: usize,
}

struct ExportEntry {
    name: String,
    data: Vec<u8>,
}

impl ExportEntry {
    fn limit_kind(&self) -> &'static str {
        if self.name == MANIFEST_NAME {
            "bundle manifest bytes"
        } else if self.name.starts_with(DOCUMENTS_PREFIX) {
            "bundle document bytes"
        } else {
            "bundle thumbnail bytes"
        }
    }
}

fn limit_error(kind: &'static str, limit: usize, actual: usize) -> StoreError {
    StoreError::LimitExceeded {
        kind,
        limit: u64::try_from(limit).unwrap_or(u64::MAX),
        actual: u64::try_from(actual).unwrap_or(u64::MAX),
    }
}

fn ignore_cleanup<T>(_result: Result<T, StoreError>) {}

fn validate_entry_name(name: &str) -> Result<(), StoreError> {
    if name.is_empty()
        || name.starts_with('/')
        || name.contains('\\')
        || name.contains('\0')
        || name
            .split('/')
            .any(|segment| segment == ".." || segment == ".")
    {
        return Err(StoreError::InvalidBundle {
            reason: String::from("unsafe archive entry name"),
        });
    }
    Ok(())
}

fn entry_limit<'a>(name: &str, limits: &'a BundleLimits) -> Result<&'a usize, StoreError> {
    if name == MANIFEST_NAME {
        Ok(&limits.max_manifest_bytes)
    } else if name.starts_with(DOCUMENTS_PREFIX) {
        Ok(&limits.max_document_bytes)
    } else if name.starts_with(THUMBNAILS_PREFIX) {
        Ok(&limits.max_thumbnail_bytes)
    } else {
        Err(StoreError::InvalidBundle {
            reason: format!("unsupported bundle entry: {name}"),
        })
    }
}

fn write_zip(entries: &[ExportEntry], limits: &BundleLimits) -> Result<Vec<u8>, StoreError> {
    let mut declared_total: u64 = 0;
    for entry in entries {
        if entry.name == MANIFEST_NAME && entry.data.len() > limits.max_manifest_bytes {
            return Err(limit_error(
                "bundle manifest bytes",
                limits.max_manifest_bytes,
                entry.data.len(),
            ));
        }
        if entry.name.starts_with(DOCUMENTS_PREFIX) && entry.data.len() > limits.max_document_bytes
        {
            return Err(limit_error(
                "bundle document bytes",
                limits.max_document_bytes,
                entry.data.len(),
            ));
        }
        if entry.name.starts_with(THUMBNAILS_PREFIX)
            && entry.data.len() > limits.max_thumbnail_bytes
        {
            return Err(limit_error(
                "bundle thumbnail bytes",
                limits.max_thumbnail_bytes,
                entry.data.len(),
            ));
        }
        declared_total =
            declared_total.saturating_add(u64::try_from(entry.data.len()).unwrap_or(u64::MAX));
        if declared_total > limits.max_bundle_bytes {
            return Err(StoreError::LimitExceeded {
                kind: "bundle bytes",
                limit: limits.max_bundle_bytes,
                actual: declared_total,
            });
        }
    }
    let mut output = Vec::new();
    {
        let mut archive = rawzip::ZipArchiveWriter::new(&mut output);
        for entry in entries {
            let (mut file, config) = archive
                .new_file(entry.name.as_str())
                .compression_method(rawzip::CompressionMethod::STORE)
                .start()
                .map_err(|_| StoreError::InvalidBundle {
                    reason: String::from("could not write ZIP entry"),
                })?;
            let mut writer = config.wrap(&mut file);
            writer
                .write_all(&entry.data)
                .map_err(|_| StoreError::InvalidBundle {
                    reason: String::from("could not write ZIP entry"),
                })?;
            let (_, descriptor) = writer.finish().map_err(|_| StoreError::InvalidBundle {
                reason: String::from("could not finish ZIP entry"),
            })?;
            file.finish(descriptor)
                .map_err(|_| StoreError::InvalidBundle {
                    reason: String::from("could not finish ZIP entry"),
                })?;
        }
        archive.finish().map_err(|_| StoreError::InvalidBundle {
            reason: String::from("could not finish ZIP archive"),
        })?;
    }
    let actual = u64::try_from(output.len()).unwrap_or(u64::MAX);
    if actual > limits.max_bundle_bytes {
        return Err(StoreError::LimitExceeded {
            kind: "bundle bytes",
            limit: limits.max_bundle_bytes,
            actual,
        });
    }
    Ok(output)
}

fn export_bundle(
    store: &Store,
    project: &Project,
    designs: &[Design],
    limits: &BundleLimits,
) -> Result<Vec<u8>, StoreError> {
    if designs.len() > limits.max_designs {
        return Err(limit_error(
            "bundle designs",
            limits.max_designs,
            designs.len(),
        ));
    }
    let mut entries = Vec::with_capacity(designs.len().saturating_mul(2).saturating_add(1));
    let mut manifest_designs = Vec::with_capacity(designs.len());
    for design in designs {
        let mut document = None;
        if store.files().exists(&design.file_path)? {
            let bytes = store.files().read(&design.file_path)?;
            if bytes.len() > limits.max_document_bytes {
                return Err(limit_error(
                    "bundle document bytes",
                    limits.max_document_bytes,
                    bytes.len(),
                ));
            }
            let path = format!(
                "{DOCUMENTS_PREFIX}{}.{}",
                design.id,
                design.kind.extension()
            );
            document = Some(BundleFile {
                path: path.clone(),
                size: u64::try_from(bytes.len()).unwrap_or(u64::MAX),
                sha256: sha256_hex(&bytes),
            });
            entries.push(ExportEntry {
                name: path,
                data: bytes,
            });
        }
        let mut thumbnail = None;
        if let Some(thumbnail_path) = design.thumbnail.as_deref()
            && store.files().exists(thumbnail_path)?
        {
            let bytes = store.files().read(thumbnail_path)?;
            validate_thumbnail_png(&bytes)?;
            let path = format!("{THUMBNAILS_PREFIX}{}.png", design.id);
            thumbnail = Some(BundleFile {
                path: path.clone(),
                size: u64::try_from(bytes.len()).unwrap_or(u64::MAX),
                sha256: sha256_hex(&bytes),
            });
            entries.push(ExportEntry {
                name: path,
                data: bytes,
            });
        }
        manifest_designs.push(BundleDesign {
            id: design.id,
            name: design.name.clone(),
            kind: design.kind,
            created_at: design.created_at,
            updated_at: design.updated_at,
            last_opened_at: design.last_opened_at,
            document,
            thumbnail,
        });
    }
    let manifest = ProjectBundleManifest {
        format: String::from(PROJECT_BUNDLE_FORMAT),
        exported_at: now_millis(),
        project: BundleProject {
            id: project.id,
            name: project.name.clone(),
            metadata: project.metadata.clone(),
            created_at: project.created_at,
            updated_at: project.updated_at,
        },
        designs: manifest_designs,
    };
    let manifest_bytes = serde_json::to_vec(&manifest)?;
    if manifest_bytes.len() > limits.max_manifest_bytes {
        return Err(limit_error(
            "bundle manifest bytes",
            limits.max_manifest_bytes,
            manifest_bytes.len(),
        ));
    }
    let mut all_entries = Vec::with_capacity(entries.len().saturating_add(1));
    all_entries.push(ExportEntry {
        name: String::from(MANIFEST_NAME),
        data: manifest_bytes,
    });
    all_entries.extend(entries);
    if all_entries.len() > limits.max_entries {
        return Err(limit_error(
            "bundle entries",
            limits.max_entries,
            all_entries.len(),
        ));
    }
    for entry in &all_entries {
        let limit = entry_limit(&entry.name, limits)?;
        if entry.data.len() > *limit {
            return Err(limit_error(entry.limit_kind(), *limit, entry.data.len()));
        }
    }
    write_zip(&all_entries, limits)
}

struct ZipEntryMeta {
    name: String,
    uncompressed: u64,
    compressed: u64,
    method: rawzip::CompressionMethod,
    wayfinder: rawzip::ZipArchiveEntryWayfinder,
}

fn read_zip(bytes: &[u8], limits: &BundleLimits) -> Result<BTreeMap<String, Vec<u8>>, StoreError> {
    if bytes.is_empty() {
        return Err(StoreError::InvalidBundle {
            reason: String::from("bundle is empty"),
        });
    }
    let actual = u64::try_from(bytes.len()).unwrap_or(u64::MAX);
    if actual > limits.max_bundle_bytes {
        return Err(StoreError::LimitExceeded {
            kind: "bundle bytes",
            limit: limits.max_bundle_bytes,
            actual,
        });
    }
    let archive = rawzip::ZipArchive::from_slice(bytes).map_err(|_| StoreError::InvalidBundle {
        reason: String::from("not a ZIP archive"),
    })?;
    let max_entries = limits.max_entries.max(1);
    let mut metas = Vec::new();
    let mut names = HashSet::new();
    let mut declared_total: u64 = 0;
    for entry in archive.entries() {
        let header = entry.map_err(|_| StoreError::InvalidBundle {
            reason: String::from("malformed ZIP directory"),
        })?;
        let name = std::str::from_utf8(header.file_path().as_bytes())
            .map_err(|_| StoreError::InvalidBundle {
                reason: String::from("archive entry name is not UTF-8"),
            })?
            .to_owned();
        if name.ends_with('/') {
            continue;
        }
        validate_entry_name(&name)?;
        if !names.insert(name.clone()) {
            return Err(StoreError::InvalidBundle {
                reason: String::from("duplicate archive entry"),
            });
        }
        if metas.len() >= max_entries {
            return Err(limit_error(
                "bundle entries",
                max_entries,
                metas.len().saturating_add(1),
            ));
        }
        let uncompressed = header.uncompressed_size_hint();
        let compressed = header.compressed_size_hint();
        declared_total = declared_total.saturating_add(uncompressed.max(compressed));
        if declared_total > limits.max_bundle_bytes {
            return Err(StoreError::LimitExceeded {
                kind: "bundle bytes",
                limit: limits.max_bundle_bytes,
                actual: declared_total,
            });
        }
        let limit = *entry_limit(&name, limits)?;
        let checked = uncompressed.max(compressed);
        if checked > u64::try_from(limit).unwrap_or(u64::MAX) {
            return Err(StoreError::LimitExceeded {
                kind: "bundle entry bytes",
                limit: u64::try_from(limit).unwrap_or(u64::MAX),
                actual: checked,
            });
        }
        metas.push(ZipEntryMeta {
            name,
            uncompressed,
            compressed,
            method: header.compression_method(),
            wayfinder: header.wayfinder(),
        });
    }
    let mut contents = BTreeMap::new();
    for meta in metas {
        let limit = *entry_limit(&meta.name, limits)?;
        let data = archive
            .get_entry(meta.wayfinder)
            .map_err(|_| StoreError::InvalidBundle {
                reason: String::from("malformed ZIP entry"),
            })?
            .data();
        let decoded = match meta.method {
            rawzip::CompressionMethod::STORE => {
                if data.len() > limit {
                    return Err(limit_error("bundle entry bytes", limit, data.len()));
                }
                data.to_vec()
            }
            rawzip::CompressionMethod::DEFLATE => {
                let declared = usize::try_from(meta.uncompressed).unwrap_or(usize::MAX);
                let cap = if meta.uncompressed > 0 && declared <= limit {
                    declared
                } else {
                    limit
                };
                miniz_oxide::inflate::decompress_to_vec_with_limit(data, cap).map_err(|error| {
                    if error.status == TINFLStatus::HasMoreOutput {
                        limit_error("bundle entry bytes", limit, limit.saturating_add(1))
                    } else {
                        StoreError::InvalidBundle {
                            reason: String::from("bundle entry does not decompress"),
                        }
                    }
                })?
            }
            _ => {
                return Err(StoreError::InvalidBundle {
                    reason: String::from("unsupported ZIP compression method"),
                });
            }
        };
        if meta.compressed > 0 || meta.uncompressed > 0 {
            let decoded_len = u64::try_from(decoded.len()).unwrap_or(u64::MAX);
            if decoded_len != meta.uncompressed {
                return Err(StoreError::InvalidBundle {
                    reason: String::from("bundle entry size does not match its header"),
                });
            }
        }
        contents.insert(meta.name, decoded);
    }
    Ok(contents)
}

fn read_entry<'a>(
    entries: &'a BTreeMap<String, Vec<u8>>,
    file: &BundleFile,
    prefix: &str,
) -> Result<&'a [u8], StoreError> {
    validate_entry_name(&file.path)?;
    if !file.path.starts_with(prefix) {
        return Err(StoreError::InvalidBundle {
            reason: format!("entry path is outside {prefix}: {}", file.path),
        });
    }
    let bytes = entries
        .get(&file.path)
        .ok_or_else(|| StoreError::InvalidBundle {
            reason: format!("bundle is missing {}", file.path),
        })?;
    let actual_size = u64::try_from(bytes.len()).unwrap_or(u64::MAX);
    if actual_size != file.size {
        return Err(StoreError::InvalidBundle {
            reason: format!("size mismatch for {}", file.path),
        });
    }
    if sha256_hex(bytes) != file.sha256 {
        return Err(StoreError::InvalidBundle {
            reason: format!("checksum mismatch for {}", file.path),
        });
    }
    Ok(bytes)
}

impl Store {
    /// Exports a project and all its designs as a portable ZIP bundle.
    pub fn export_project_bundle(&self, project_id: ProjectId) -> Result<Vec<u8>, StoreError> {
        self.export_project_bundle_with_limits(project_id, &BundleLimits::default())
    }

    /// Exports a project with explicit bundle limits.
    pub fn export_project_bundle_with_limits(
        &self,
        project_id: ProjectId,
        limits: &BundleLimits,
    ) -> Result<Vec<u8>, StoreError> {
        let project = self
            .catalog()
            .get_project(project_id)?
            .ok_or(StoreError::ProjectNotFound(project_id))?;
        let designs = self.catalog().list_designs(project_id)?;
        export_bundle(self, &project, &designs, limits)
    }

    /// Exports one design with its project metadata as a portable ZIP bundle.
    pub fn export_design_bundle(&self, design_id: DesignId) -> Result<Vec<u8>, StoreError> {
        self.export_design_bundle_with_limits(design_id, &BundleLimits::default())
    }

    /// Exports one design with explicit bundle limits.
    pub fn export_design_bundle_with_limits(
        &self,
        design_id: DesignId,
        limits: &BundleLimits,
    ) -> Result<Vec<u8>, StoreError> {
        let design = self
            .catalog()
            .get_design(design_id)?
            .ok_or(StoreError::DesignNotFound(design_id))?;
        let project = self
            .catalog()
            .get_project(design.project_id)?
            .ok_or(StoreError::ProjectNotFound(design.project_id))?;
        export_bundle(self, &project, std::slice::from_ref(&design), limits)
    }

    /// Imports a project bundle, remapping identifiers on conflicts.
    pub fn import_project_bundle(&self, bytes: &[u8]) -> Result<ImportBundleReport, StoreError> {
        self.import_project_bundle_with_limits(bytes, &BundleLimits::default())
    }

    /// Imports a project bundle with explicit bundle limits.
    pub fn import_project_bundle_with_limits(
        &self,
        bytes: &[u8],
        limits: &BundleLimits,
    ) -> Result<ImportBundleReport, StoreError> {
        let entries = read_zip(bytes, limits)?;
        let manifest_bytes =
            entries
                .get(MANIFEST_NAME)
                .ok_or_else(|| StoreError::InvalidBundle {
                    reason: String::from("bundle is missing manifest.json"),
                })?;
        let manifest: ProjectBundleManifest =
            serde_json::from_slice(manifest_bytes).map_err(|error| StoreError::InvalidBundle {
                reason: format!("malformed manifest.json: {error}"),
            })?;
        if manifest.format != PROJECT_BUNDLE_FORMAT {
            return Err(StoreError::InvalidBundle {
                reason: String::from("unsupported project bundle format"),
            });
        }
        if manifest.designs.len() > limits.max_designs {
            return Err(limit_error(
                "bundle designs",
                limits.max_designs,
                manifest.designs.len(),
            ));
        }
        let mut seen_designs = HashSet::new();
        let mut documents = BTreeMap::new();
        let mut thumbnails = BTreeMap::new();
        for design in &manifest.designs {
            if !seen_designs.insert(design.id) {
                return Err(StoreError::InvalidBundle {
                    reason: String::from("duplicate design identifier in manifest"),
                });
            }
            if let Some(file) = &design.document {
                let document = read_entry(&entries, file, DOCUMENTS_PREFIX)?;
                if document.is_empty() {
                    return Err(StoreError::InvalidBundle {
                        reason: format!("empty document entry: {}", file.path),
                    });
                }
                documents.insert(design.id, document.to_vec());
            }
            if let Some(file) = &design.thumbnail {
                let thumbnail = read_entry(&entries, file, THUMBNAILS_PREFIX)?;
                validate_thumbnail_png(thumbnail)?;
                thumbnails.insert(design.id, thumbnail.to_vec());
            }
        }

        let (project, remapped_project) = self.catalog().import_project_record(
            Some(manifest.project.id),
            &manifest.project.name,
            manifest.project.metadata.clone(),
            manifest.project.created_at,
            manifest.project.updated_at,
        )?;
        let mut created = Vec::with_capacity(manifest.designs.len());
        let mut remapped_designs = 0usize;
        let apply_result = self.apply_imported_bundle(
            &manifest,
            &project,
            &mut created,
            &mut remapped_designs,
            &documents,
            &thumbnails,
        );
        if let Err(err) = apply_result {
            ignore_cleanup(self.delete_project(project.id));
            return Err(err);
        }
        let project = self
            .catalog()
            .get_project(project.id)?
            .ok_or(StoreError::ProjectNotFound(project.id))?;
        let mut designs = Vec::with_capacity(created.len());
        for design in created {
            let stored = self
                .catalog()
                .get_design(design.id)?
                .ok_or(StoreError::DesignNotFound(design.id))?;
            designs.push(stored);
        }
        Ok(ImportBundleReport {
            project,
            designs,
            remapped_project,
            remapped_designs,
        })
    }

    fn apply_imported_bundle(
        &self,
        manifest: &ProjectBundleManifest,
        project: &Project,
        created: &mut Vec<Design>,
        remapped_designs: &mut usize,
        documents: &BTreeMap<DesignId, Vec<u8>>,
        thumbnails: &BTreeMap<DesignId, Vec<u8>>,
    ) -> Result<(), StoreError> {
        for design in &manifest.designs {
            let spec = ImportDesignSpec {
                requested_id: Some(design.id),
                project_id: project.id,
                name: &design.name,
                kind: design.kind,
                created_at: design.created_at,
                updated_at: design.updated_at,
                last_opened_at: design.last_opened_at,
            };
            let (stored, remapped) = self.catalog().import_design_record(&spec)?;
            if remapped {
                *remapped_designs = (*remapped_designs).saturating_add(1);
            }
            if let Some(document) = documents.get(&design.id) {
                self.save_document_force(stored.id, document)?;
            }
            if let Some(thumbnail) = thumbnails.get(&design.id) {
                self.store_thumbnail_from_png(stored.id, thumbnail)?;
            }
            created.push(stored);
        }
        Ok(())
    }
}
