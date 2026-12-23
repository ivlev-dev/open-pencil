//! Canonical document files on disk: private directories, atomic writes, locks, and paths.

use std::collections::HashSet;
use std::ffi::OsString;
use std::fs::{self, DirBuilder, File, OpenOptions, TryLockError};
use std::io::{ErrorKind, Read, Write};
use std::path::{Component, Path, PathBuf};

use sha2::{Digest, Sha256};

use crate::error::StoreError;
use crate::hash::{random_token, sha256_hex, system_time_millis};
use crate::model::{DesignId, DesignKind, FileFingerprint, ProjectId};

#[cfg(unix)]
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt, PermissionsExt};

/// Environment variable that overrides the application data directory (used by tests and CLI).
pub const DATA_DIR_ENV: &str = "OPEN_PENCIL_DATA_DIR";
/// Catalog database file name inside the data directory.
pub const CATALOG_FILE_NAME: &str = "catalog.redb";
/// Directory for cached design thumbnails.
pub const THUMBNAILS_DIR: &str = "thumbnails";
/// Directory reserved for autosave/recovery snapshots.
pub const RECOVERY_DIR: &str = "recovery";

const PRIVATE_DIR_MODE: u32 = 0o700;
const PRIVATE_FILE_MODE: u32 = 0o600;
const HASH_BUFFER_SIZE: usize = 64 * 1024;

/// Restricts an existing file to owner-only permissions on Unix.
pub(crate) fn restrict_file_permissions(path: &Path) -> Result<(), StoreError> {
    #[cfg(unix)]
    {
        fs::set_permissions(path, fs::Permissions::from_mode(PRIVATE_FILE_MODE))
            .map_err(|err| StoreError::io(path, err))?;
    }
    #[cfg(not(unix))]
    {
        let _ = path;
    }
    Ok(())
}

/// Resolves the per-user application data directory, honouring `OPEN_PENCIL_DATA_DIR`.
pub fn resolve_data_dir() -> Result<PathBuf, StoreError> {
    resolve_data_dir_with(|key| std::env::var_os(key))
}

pub(crate) fn resolve_data_dir_with(
    get: impl Fn(&str) -> Option<OsString>,
) -> Result<PathBuf, StoreError> {
    if let Some(value) = get(DATA_DIR_ENV)
        && !value.is_empty()
    {
        return Ok(PathBuf::from(value));
    }

    #[cfg(target_os = "macos")]
    {
        let home = get("HOME")
            .filter(|value| !value.is_empty())
            .ok_or(StoreError::DataDirUnavailable("HOME is not set"))?;
        Ok(PathBuf::from(home).join("Library/Application Support/open-pencil"))
    }

    #[cfg(windows)]
    {
        if let Some(appdata) = get("APPDATA").filter(|value| !value.is_empty()) {
            return Ok(PathBuf::from(appdata).join("open-pencil"));
        }
        let profile = get("USERPROFILE").filter(|value| !value.is_empty()).ok_or(
            StoreError::DataDirUnavailable("APPDATA and USERPROFILE are not set"),
        )?;
        Ok(PathBuf::from(profile).join("AppData/Roaming/open-pencil"))
    }

    #[cfg(all(unix, not(target_os = "macos")))]
    {
        if let Some(xdg) = get("XDG_DATA_HOME").filter(|value| !value.is_empty()) {
            return Ok(PathBuf::from(xdg).join("open-pencil"));
        }
        let home =
            get("HOME")
                .filter(|value| !value.is_empty())
                .ok_or(StoreError::DataDirUnavailable(
                    "HOME and XDG_DATA_HOME are not set",
                ))?;
        Ok(PathBuf::from(home).join(".local/share/open-pencil"))
    }

    #[cfg(not(any(unix, windows)))]
    {
        Err(StoreError::DataDirUnavailable(
            "unsupported operating system",
        ))
    }
}

/// Validates a path relative to the data root.
///
/// Only plain UTF-8 path components are accepted; absolute paths, `.`/`..`, backslashes,
/// colons, and NUL bytes are rejected so a path can never leave the storage root.
pub fn validate_relative_path(relative: &str) -> Result<PathBuf, StoreError> {
    if relative.is_empty() {
        return Err(StoreError::InvalidPath {
            reason: "empty path",
        });
    }
    if relative.contains('\0') {
        return Err(StoreError::InvalidPath {
            reason: "NUL byte in path",
        });
    }
    if relative.contains('\\') {
        return Err(StoreError::InvalidPath {
            reason: "backslash separator in path",
        });
    }
    if relative.contains(':') {
        return Err(StoreError::InvalidPath {
            reason: "colon in path",
        });
    }
    let path = Path::new(relative);
    if path.is_absolute() {
        return Err(StoreError::InvalidPath {
            reason: "absolute path",
        });
    }
    if relative
        .split('/')
        .any(|segment| segment == "." || segment == "..")
    {
        return Err(StoreError::InvalidPath {
            reason: "dot path component",
        });
    }

    let mut clean = PathBuf::new();
    let mut components = 0usize;
    for component in path.components() {
        let Component::Normal(part) = component else {
            return Err(StoreError::InvalidPath {
                reason: "only normal path components are allowed",
            });
        };
        let Some(text) = part.to_str() else {
            return Err(StoreError::InvalidPath {
                reason: "path component is not valid UTF-8",
            });
        };
        if text.is_empty() || text == "." || text == ".." {
            return Err(StoreError::InvalidPath {
                reason: "dot path component",
            });
        }
        clean.push(part);
        components += 1;
    }
    if components == 0 {
        return Err(StoreError::InvalidPath {
            reason: "empty path",
        });
    }
    Ok(clean)
}

/// Creates this directory and any missing parents, with 0700 permissions on Unix.
pub(crate) fn ensure_private_dir_all(path: &Path) -> Result<(), StoreError> {
    if path.as_os_str().is_empty() {
        return Ok(());
    }
    if let Ok(meta) = fs::symlink_metadata(path)
        && meta.file_type().is_symlink()
    {
        return Err(StoreError::SymlinkNotAllowed {
            path: path.display().to_string(),
        });
    }
    #[cfg(unix)]
    {
        let mut builder = DirBuilder::new();
        builder.recursive(true).mode(PRIVATE_DIR_MODE);
        builder
            .create(path)
            .map_err(|err| StoreError::io(path, err))?;
        fs::set_permissions(path, fs::Permissions::from_mode(PRIVATE_DIR_MODE))
            .map_err(|err| StoreError::io(path, err))?;
    }
    #[cfg(not(unix))]
    {
        fs::create_dir_all(path).map_err(|err| StoreError::io(path, err))?;
    }
    Ok(())
}

fn create_private_dir(path: &Path) -> Result<(), StoreError> {
    #[cfg(unix)]
    {
        let mut builder = DirBuilder::new();
        builder.mode(PRIVATE_DIR_MODE);
        builder
            .create(path)
            .map_err(|err| StoreError::io(path, err))?;
        fs::set_permissions(path, fs::Permissions::from_mode(PRIVATE_DIR_MODE))
            .map_err(|err| StoreError::io(path, err))?;
    }
    #[cfg(not(unix))]
    {
        fs::create_dir(path).map_err(|err| StoreError::io(path, err))?;
    }
    Ok(())
}

#[cfg(unix)]
fn sync_dir(path: &Path) -> Result<(), StoreError> {
    let dir = File::open(path).map_err(|err| StoreError::io(path, err))?;
    dir.sync_all().map_err(|err| StoreError::io(path, err))
}

#[cfg(not(unix))]
fn sync_dir(_path: &Path) -> Result<(), StoreError> {
    // Directory handles cannot be fsynced through std on Windows; rename replacement is
    // handled by the platform filesystem APIs.
    Ok(())
}

#[cfg(unix)]
fn open_read_nofollow(path: &Path) -> Result<File, StoreError> {
    OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW)
        .open(path)
        .map_err(|err| StoreError::io(path, err))
}

#[cfg(not(unix))]
fn open_read_nofollow(path: &Path) -> Result<File, StoreError> {
    OpenOptions::new()
        .read(true)
        .open(path)
        .map_err(|err| StoreError::io(path, err))
}

fn open_new_private(path: &Path) -> Result<File, StoreError> {
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    options
        .mode(PRIVATE_FILE_MODE)
        .custom_flags(libc::O_NOFOLLOW);
    options.open(path).map_err(|err| StoreError::io(path, err))
}

fn open_lock_file(path: &Path) -> Result<File, StoreError> {
    let mut options = OpenOptions::new();
    options.read(true).write(true).create(true);
    #[cfg(unix)]
    options
        .mode(PRIVATE_FILE_MODE)
        .custom_flags(libc::O_NOFOLLOW);
    options.open(path).map_err(|err| StoreError::io(path, err))
}

/// Result of writing and syncing a temporary file before it is renamed into place.
#[derive(Debug)]
pub(crate) struct StagedWrite {
    pub(crate) relative_path: String,
    pub(crate) fingerprint: FileFingerprint,
}

/// Holds an exclusive advisory lock on a document's `.lock` file until dropped.
#[derive(Debug)]
pub struct DocumentLock {
    file: File,
}

impl DocumentLock {
    /// Verifies that the lock still keeps the file handle alive.
    pub fn is_held(&self) -> bool {
        self.file.metadata().is_ok()
    }
}

/// File storage rooted at the application data directory.
#[derive(Debug, Clone)]
pub struct DocumentFiles {
    root: PathBuf,
}

impl DocumentFiles {
    /// Creates the data directory if needed and canonicalizes its path.
    pub fn new(root: impl AsRef<Path>) -> Result<Self, StoreError> {
        let root = root.as_ref();
        ensure_private_dir_all(root)?;
        let canonical = fs::canonicalize(root).map_err(|err| StoreError::io(root, err))?;
        Ok(Self { root: canonical })
    }

    /// Opens the platform default application data directory.
    pub fn app_default() -> Result<Self, StoreError> {
        Self::new(resolve_data_dir()?)
    }

    /// Canonical storage root.
    pub fn root(&self) -> &Path {
        &self.root
    }

    /// Relative path of a design document inside the library.
    pub fn design_relative_path(
        project_id: ProjectId,
        design_id: DesignId,
        kind: DesignKind,
    ) -> String {
        format!(
            "projects/{project_id}/designs/{design_id}.{}",
            kind.extension()
        )
    }

    /// Relative path of a design's thumbnail inside the library.
    pub fn thumbnail_relative_path(design_id: DesignId) -> String {
        format!("{THUMBNAILS_DIR}/{design_id}.png")
    }

    fn prepare_parent(&self, relative_path: &Path) -> Result<PathBuf, StoreError> {
        let mut current = self.root.clone();
        if let Some(parent) = relative_path.parent() {
            for component in parent.components() {
                let Component::Normal(name) = component else {
                    return Err(StoreError::InvalidPath {
                        reason: "parent contains a non-normal component",
                    });
                };
                current.push(name);
                match fs::symlink_metadata(&current) {
                    Ok(meta) => {
                        if meta.file_type().is_symlink() {
                            return Err(StoreError::SymlinkNotAllowed {
                                path: relative_path.display().to_string(),
                            });
                        }
                        if !meta.is_dir() {
                            return Err(StoreError::InvalidPath {
                                reason: "parent component is not a directory",
                            });
                        }
                    }
                    Err(err) if err.kind() == ErrorKind::NotFound => create_private_dir(&current)?,
                    Err(err) => return Err(StoreError::io(&current, err)),
                }
            }
        }
        let canonical = fs::canonicalize(&current).map_err(|err| StoreError::io(&current, err))?;
        if !canonical.starts_with(&self.root) {
            return Err(StoreError::SymlinkNotAllowed {
                path: relative_path.display().to_string(),
            });
        }
        Ok(canonical)
    }

    fn checked_target(
        &self,
        relative: &str,
        clean: &Path,
    ) -> Result<(PathBuf, PathBuf), StoreError> {
        let parent = self.prepare_parent(clean)?;
        let Some(name) = clean.file_name() else {
            return Err(StoreError::InvalidPath {
                reason: "path has no file name",
            });
        };
        let target = parent.join(name);
        match fs::symlink_metadata(&target) {
            Ok(meta) => {
                if meta.file_type().is_symlink() {
                    return Err(StoreError::SymlinkNotAllowed {
                        path: relative.to_string(),
                    });
                }
                if meta.is_dir() {
                    return Err(StoreError::InvalidPath {
                        reason: "target path is a directory",
                    });
                }
            }
            Err(err) if err.kind() == ErrorKind::NotFound => {}
            Err(err) => return Err(StoreError::io(&target, err)),
        }
        Ok((parent, target))
    }

    /// Resolves a relative path for reading, rejecting symlinks anywhere along it.
    pub fn resolve_relative(&self, relative: &str) -> Result<PathBuf, StoreError> {
        let clean = validate_relative_path(relative)?;
        let mut current = self.root.clone();
        let mut components = clean.iter().peekable();
        while let Some(name) = components.next() {
            let is_last = components.peek().is_none();
            current.push(name);
            match fs::symlink_metadata(&current) {
                Ok(meta) => {
                    if meta.file_type().is_symlink() {
                        return Err(StoreError::SymlinkNotAllowed {
                            path: relative.to_string(),
                        });
                    }
                    if !is_last && !meta.is_dir() {
                        return Err(StoreError::FileNotFound {
                            path: relative.to_string(),
                        });
                    }
                }
                Err(err) if err.kind() == ErrorKind::NotFound => {
                    return Err(StoreError::FileNotFound {
                        path: relative.to_string(),
                    });
                }
                Err(err) => return Err(StoreError::io(&current, err)),
            }
        }
        let meta = fs::symlink_metadata(&current).map_err(|err| StoreError::io(&current, err))?;
        if !meta.is_file() {
            return Err(StoreError::InvalidPath {
                reason: "target is not a regular file",
            });
        }
        let canonical = fs::canonicalize(&current).map_err(|err| StoreError::io(&current, err))?;
        if !canonical.starts_with(&self.root) {
            return Err(StoreError::SymlinkNotAllowed {
                path: relative.to_string(),
            });
        }
        Ok(canonical)
    }

    /// Returns whether a regular file exists at the relative path.
    pub fn exists(&self, relative: &str) -> Result<bool, StoreError> {
        let clean = validate_relative_path(relative)?;
        let mut current = self.root.clone();
        let mut components = clean.iter().peekable();
        while let Some(name) = components.next() {
            let is_last = components.peek().is_none();
            current.push(name);
            match fs::symlink_metadata(&current) {
                Ok(meta) => {
                    if meta.file_type().is_symlink() {
                        return Err(StoreError::SymlinkNotAllowed {
                            path: relative.to_string(),
                        });
                    }
                    if !is_last {
                        if !meta.is_dir() {
                            return Ok(false);
                        }
                    } else {
                        return Ok(meta.is_file());
                    }
                }
                Err(err) if err.kind() == ErrorKind::NotFound => return Ok(false),
                Err(err) => return Err(StoreError::io(&current, err)),
            }
        }
        Ok(false)
    }

    /// Reads a document file completely.
    pub fn read(&self, relative: &str) -> Result<Vec<u8>, StoreError> {
        let path = self.resolve_relative(relative)?;
        let mut file = open_read_nofollow(&path)?;
        let capacity = match file.metadata() {
            Ok(meta) => usize::try_from(meta.len()).unwrap_or(0),
            Err(_) => 0,
        };
        let mut bytes = Vec::with_capacity(capacity);
        file.read_to_end(&mut bytes)
            .map_err(|err| StoreError::io(&path, err))?;
        Ok(bytes)
    }

    fn hash_file_at(path: &Path, relative: &str) -> Result<FileFingerprint, StoreError> {
        let mut file = open_read_nofollow(path)?;
        let metadata = file.metadata().map_err(|err| StoreError::io(path, err))?;
        let mut hasher = Sha256::new();
        let mut buffer = [0u8; HASH_BUFFER_SIZE];
        loop {
            let read = file
                .read(&mut buffer)
                .map_err(|err| StoreError::io(relative, err))?;
            if read == 0 {
                break;
            }
            hasher.update(&buffer[..read]);
        }
        let content_hash = crate::hash::hex_encode(hasher.finalize().as_slice());
        let modified_at = metadata.modified().map(system_time_millis).unwrap_or(0);
        Ok(FileFingerprint {
            size: metadata.len(),
            modified_at,
            content_hash,
        })
    }

    /// Returns size, mtime, and SHA-256 of a file on disk.
    pub fn fingerprint(&self, relative: &str) -> Result<FileFingerprint, StoreError> {
        let path = self.resolve_relative(relative)?;
        Self::hash_file_at(&path, relative)
    }

    /// Returns the lowercase SHA-256 hex digest of a file on disk.
    pub fn hash_file(&self, relative: &str) -> Result<String, StoreError> {
        Ok(self.fingerprint(relative)?.content_hash)
    }

    /// Generates a unique temp path next to the final relative path.
    pub(crate) fn generate_temp_relative(
        &self,
        final_relative: &str,
    ) -> Result<String, StoreError> {
        let clean = validate_relative_path(final_relative)?;
        let Some(file_name) = clean.file_name().and_then(|name| name.to_str()) else {
            return Err(StoreError::InvalidPath {
                reason: "final path has no file name",
            });
        };
        let token = random_token()?;
        let temp_name = format!("{file_name}.tmp-{}-{token}", std::process::id());
        let mut temp_path = PathBuf::new();
        if let Some(parent) = clean.parent() {
            temp_path.push(parent);
        }
        temp_path.push(temp_name);
        temp_path
            .to_str()
            .map(str::to_owned)
            .ok_or(StoreError::InvalidPath {
                reason: "temp path is not valid UTF-8",
            })
    }

    /// Writes `bytes` to the exact temp path, syncs the file, and returns its fingerprint.
    pub(crate) fn write_staged_at(
        &self,
        temp_relative: &str,
        bytes: &[u8],
    ) -> Result<StagedWrite, StoreError> {
        let content_hash = sha256_hex(bytes);
        self.write_staged_at_with_hash(temp_relative, bytes, content_hash)
    }

    pub(crate) fn write_staged_at_with_hash(
        &self,
        temp_relative: &str,
        bytes: &[u8],
        content_hash: String,
    ) -> Result<StagedWrite, StoreError> {
        let clean = validate_relative_path(temp_relative)?;
        let (_, target) = self.checked_target(temp_relative, &clean)?;
        let mut file = open_new_private(&target)?;
        let write_result = file.write_all(bytes).and_then(|()| file.sync_all());
        if let Err(err) = write_result {
            match fs::remove_file(&target) {
                Ok(()) => {}
                Err(remove_err) if remove_err.kind() == ErrorKind::NotFound => {}
                Err(_) => {}
            }
            return Err(StoreError::io(&target, err));
        }
        let metadata = file
            .metadata()
            .map_err(|err| StoreError::io(&target, err))?;
        drop(file);
        let modified_at = metadata.modified().map(system_time_millis).unwrap_or(0);
        let size = u64::try_from(bytes.len()).unwrap_or(u64::MAX);
        Ok(StagedWrite {
            relative_path: temp_relative.to_string(),
            fingerprint: FileFingerprint {
                size,
                modified_at,
                content_hash,
            },
        })
    }

    fn promote_impl(
        &self,
        temp_relative: &str,
        final_relative: &str,
        content_hash: &str,
    ) -> Result<FileFingerprint, StoreError> {
        let temp_clean = validate_relative_path(temp_relative)?;
        let final_clean = validate_relative_path(final_relative)?;
        let (_, temp_path) = self.checked_target(temp_relative, &temp_clean)?;
        let temp_meta =
            fs::symlink_metadata(&temp_path).map_err(|err| StoreError::io(&temp_path, err))?;
        if temp_meta.file_type().is_symlink() || !temp_meta.is_file() {
            return Err(StoreError::InvalidPath {
                reason: "staged temp path is not a regular file",
            });
        }
        let (final_parent, final_path) = self.checked_target(final_relative, &final_clean)?;
        fs::rename(&temp_path, &final_path).map_err(|err| StoreError::io(&final_path, err))?;
        sync_dir(&final_parent)?;
        let modified_at = temp_meta.modified().map(system_time_millis).unwrap_or(0);
        Ok(FileFingerprint {
            size: temp_meta.len(),
            modified_at,
            content_hash: content_hash.to_string(),
        })
    }

    /// Atomically replaces `final_relative` with a synced temp file and directory fsync.
    pub(crate) fn promote_staged(
        &self,
        staged: &StagedWrite,
        final_relative: &str,
    ) -> Result<FileFingerprint, StoreError> {
        self.promote_impl(
            &staged.relative_path,
            final_relative,
            &staged.fingerprint.content_hash,
        )
    }

    /// Promotes a temp file during recovery when the hash was already verified.
    pub(crate) fn promote_known(
        &self,
        temp_relative: &str,
        final_relative: &str,
        content_hash: &str,
    ) -> Result<FileFingerprint, StoreError> {
        self.promote_impl(temp_relative, final_relative, content_hash)
    }

    /// Atomically writes `bytes` to `relative`: temp → write → fsync → rename → dir fsync.
    pub fn write_atomic(
        &self,
        relative: &str,
        bytes: &[u8],
    ) -> Result<FileFingerprint, StoreError> {
        let temp = self.generate_temp_relative(relative)?;
        let staged = self.write_staged_at(&temp, bytes)?;
        match self.promote_staged(&staged, relative) {
            Ok(fingerprint) => Ok(fingerprint),
            Err(err) => match self.discard_staged(&temp) {
                Ok(()) => Err(err),
                Err(cleanup_err) => Err(cleanup_err),
            },
        }
    }

    /// Deletes a file at the relative path; returns false when it did not exist.
    pub fn delete(&self, relative: &str) -> Result<bool, StoreError> {
        validate_relative_path(relative)?;
        if !self.exists(relative)? {
            return Ok(false);
        }
        let target = self.resolve_relative(relative)?;
        let Some(parent) = target.parent() else {
            return Err(StoreError::InvalidPath {
                reason: "path has no parent directory",
            });
        };
        match fs::remove_file(&target) {
            Ok(()) => {
                sync_dir(parent)?;
                Ok(true)
            }
            Err(err) if err.kind() == ErrorKind::NotFound => Ok(false),
            Err(err) => Err(StoreError::io(&target, err)),
        }
    }

    /// Atomically renames a file between two validated relative paths.
    ///
    /// Returns false when the source file does not exist. The destination parent directory is
    /// created with private permissions and both directories are synced on Unix.
    pub(crate) fn rename_file(
        &self,
        from_relative: &str,
        to_relative: &str,
    ) -> Result<bool, StoreError> {
        let source = match self.resolve_relative(from_relative) {
            Ok(path) => path,
            Err(StoreError::FileNotFound { .. }) => return Ok(false),
            Err(err) => return Err(err),
        };
        let clean_dest = validate_relative_path(to_relative)?;
        let (dest_parent, dest_path) = self.checked_target(to_relative, &clean_dest)?;
        fs::rename(&source, &dest_path).map_err(|err| StoreError::io(&dest_path, err))?;
        if let Some(source_parent) = source.parent() {
            sync_dir(source_parent)?;
        }
        sync_dir(&dest_parent)?;
        Ok(true)
    }

    /// Discards a staged temp file, ignoring one that is already gone.
    pub(crate) fn discard_staged(&self, relative: &str) -> Result<(), StoreError> {
        match self.delete(relative) {
            Ok(_) | Err(StoreError::FileNotFound { .. }) => Ok(()),
            Err(StoreError::Io { ref source, .. }) if source.kind() == ErrorKind::NotFound => {
                Ok(())
            }
            Err(err) => Err(err),
        }
    }

    fn lock_path(&self, relative: &str) -> Result<(PathBuf, PathBuf), StoreError> {
        let lock_relative = format!("{relative}.lock");
        let clean = validate_relative_path(&lock_relative)?;
        self.checked_target(&lock_relative, &clean)
    }

    /// Tries to acquire an exclusive advisory lock for a document.
    pub fn try_lock(&self, relative: &str) -> Result<Option<DocumentLock>, StoreError> {
        validate_relative_path(relative)?;
        let (_, path) = self.lock_path(relative)?;
        let file = open_lock_file(&path)?;
        match file.try_lock() {
            Ok(()) => Ok(Some(DocumentLock { file })),
            Err(TryLockError::WouldBlock) => Ok(None),
            Err(TryLockError::Error(err)) => Err(StoreError::io(&path, err)),
        }
    }

    /// Acquires an exclusive advisory lock, blocking until it becomes available.
    pub fn lock_exclusive(&self, relative: &str) -> Result<DocumentLock, StoreError> {
        validate_relative_path(relative)?;
        let (_, path) = self.lock_path(relative)?;
        let file = open_lock_file(&path)?;
        file.lock().map_err(|err| StoreError::io(&path, err))?;
        Ok(DocumentLock { file })
    }

    /// Removes stale temporary thumbnail files under `thumbnails/`.
    pub(crate) fn cleanup_stray_thumbnail_temps(&self) -> Result<Vec<String>, StoreError> {
        let thumbnails_dir = self.root.join(THUMBNAILS_DIR);
        let entries = match fs::read_dir(&thumbnails_dir) {
            Ok(entries) => entries,
            Err(err) if err.kind() == ErrorKind::NotFound => return Ok(Vec::new()),
            Err(err) => return Err(StoreError::io(&thumbnails_dir, err)),
        };
        let mut removed = Vec::new();
        for entry in entries {
            let entry = entry.map_err(|err| StoreError::io(&thumbnails_dir, err))?;
            let file_type = entry
                .file_type()
                .map_err(|err| StoreError::io(entry.path(), err))?;
            if !file_type.is_file() || file_type.is_symlink() {
                continue;
            }
            let Some(file_name) = entry.file_name().to_str().map(str::to_owned) else {
                continue;
            };
            if !file_name.contains(".tmp-") {
                continue;
            }
            let path = entry.path();
            match fs::remove_file(&path) {
                Ok(()) => removed.push(format!("{THUMBNAILS_DIR}/{file_name}")),
                Err(err) if err.kind() == ErrorKind::NotFound => {}
                Err(err) => return Err(StoreError::io(&path, err)),
            }
        }
        Ok(removed)
    }

    /// Removes `*.tmp-*` files under `projects/*/designs` not referenced by the journal.
    pub(crate) fn cleanup_stray_temps(
        &self,
        referenced: &HashSet<String>,
    ) -> Result<Vec<String>, StoreError> {
        let projects_dir = self.root.join("projects");
        let projects = match fs::read_dir(&projects_dir) {
            Ok(entries) => entries,
            Err(err) if err.kind() == ErrorKind::NotFound => return Ok(Vec::new()),
            Err(err) => return Err(StoreError::io(&projects_dir, err)),
        };
        let mut removed = Vec::new();
        for project_entry in projects {
            let project_entry = project_entry.map_err(|err| StoreError::io(&projects_dir, err))?;
            let project_type = project_entry
                .file_type()
                .map_err(|err| StoreError::io(project_entry.path(), err))?;
            if !project_type.is_dir() || project_type.is_symlink() {
                continue;
            }
            let Some(project_name) = project_entry.file_name().to_str().map(str::to_owned) else {
                continue;
            };
            let designs_dir = project_entry.path().join("designs");
            let designs = match fs::read_dir(&designs_dir) {
                Ok(entries) => entries,
                Err(err) if err.kind() == ErrorKind::NotFound => continue,
                Err(err) => return Err(StoreError::io(&designs_dir, err)),
            };
            for design_entry in designs {
                let design_entry = design_entry.map_err(|err| StoreError::io(&designs_dir, err))?;
                let file_type = design_entry
                    .file_type()
                    .map_err(|err| StoreError::io(design_entry.path(), err))?;
                if !file_type.is_file() || file_type.is_symlink() {
                    continue;
                }
                let Some(file_name) = design_entry.file_name().to_str().map(str::to_owned) else {
                    continue;
                };
                if !file_name.contains(".tmp-") {
                    continue;
                }
                let relative = format!("projects/{project_name}/designs/{file_name}");
                if referenced.contains(&relative) {
                    continue;
                }
                let path = design_entry.path();
                match fs::remove_file(&path) {
                    Ok(()) => removed.push(relative),
                    Err(err) if err.kind() == ErrorKind::NotFound => {}
                    Err(err) => return Err(StoreError::io(&path, err)),
                }
            }
        }
        Ok(removed)
    }
}
