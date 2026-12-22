//! Path allowlist and symlink checks for file tools.

use std::io::Write;
use std::path::{Component, Path, PathBuf};

use crate::ToolError;

/// Maximum accepted byte length of a path string supplied by a client.
const MAX_PATH_BYTES: usize = 4096;

/// Controls which paths file tools may read and write.
#[derive(Debug, Clone)]
pub enum PathPolicy {
    /// The caller explicitly passed paths (headless CLI use).
    Explicit,
    /// Every path must stay under one canonical root directory (`MCP` use).
    Restricted {
        /// Canonical root directory.
        root: PathBuf,
    },
}

impl PathPolicy {
    /// Allows paths explicitly provided by the user.
    #[must_use]
    pub const fn explicit() -> Self {
        Self::Explicit
    }

    /// Restricts all paths to a canonical root directory.
    ///
    /// The root itself may be a symlink; it is canonicalized once here, and paths beneath it are
    /// checked component by component for symlinks on every resolution.
    pub fn restricted(root: impl AsRef<Path>) -> Result<Self, ToolError> {
        let root = root.as_ref();
        let canonical = std::fs::canonicalize(root)
            .map_err(|error| ToolError::io_from("canonicalize root", &error))?;
        let metadata = std::fs::metadata(&canonical)
            .map_err(|error| ToolError::io_from("stat root", &error))?;
        if !metadata.is_dir() {
            return Err(ToolError::AccessDenied(format!(
                "root is not a directory: {}",
                root.display()
            )));
        }
        Ok(Self::Restricted { root: canonical })
    }

    /// Returns the canonical root for restricted policies.
    #[must_use]
    pub fn root(&self) -> Option<&Path> {
        match self {
            Self::Explicit => None,
            Self::Restricted { root } => Some(root.as_path()),
        }
    }

    /// Resolves an existing readable file path.
    pub fn resolve_read(&self, raw: &str) -> Result<PathBuf, ToolError> {
        validate_path_text(raw)?;
        match self {
            Self::Explicit => {
                let path = Path::new(raw);
                reject_leaf_symlink(path)?;
                let metadata = std::fs::metadata(path)
                    .map_err(|error| ToolError::io_from("stat file", &error))?;
                if !metadata.is_file() {
                    return Err(ToolError::AccessDenied(format!(
                        "not a regular file: {raw}"
                    )));
                }
                std::fs::canonicalize(path)
                    .map_err(|error| ToolError::io_from("canonicalize file", &error))
            }
            Self::Restricted { root } => {
                let candidate = restricted_candidate(root, raw)?;
                check_components_without_symlinks(root, &candidate)?;
                let canonical = std::fs::canonicalize(&candidate)
                    .map_err(|error| ToolError::io_from("canonicalize file", &error))?;
                if !canonical.starts_with(root) {
                    return Err(ToolError::AccessDenied(format!(
                        "path escapes the workspace root: {raw}"
                    )));
                }
                let metadata = std::fs::metadata(&canonical)
                    .map_err(|error| ToolError::io_from("stat file", &error))?;
                if !metadata.is_file() {
                    return Err(ToolError::AccessDenied(format!(
                        "not a regular file: {raw}"
                    )));
                }
                Ok(canonical)
            }
        }
    }

    /// Resolves a writable file path whose parent directory exists.
    pub fn resolve_write(&self, raw: &str) -> Result<PathBuf, ToolError> {
        validate_path_text(raw)?;
        match self {
            Self::Explicit => {
                let path = Path::new(raw);
                if let Ok(metadata) = std::fs::symlink_metadata(path) {
                    if metadata.file_type().is_symlink() {
                        return Err(ToolError::AccessDenied(format!(
                            "refusing to write through a symlink: {raw}"
                        )));
                    }
                    if !metadata.is_file() {
                        return Err(ToolError::AccessDenied(format!(
                            "not a regular file: {raw}"
                        )));
                    }
                }
                let parent = path
                    .parent()
                    .filter(|parent| !parent.as_os_str().is_empty())
                    .unwrap_or_else(|| Path::new("."));
                let metadata = std::fs::metadata(parent)
                    .map_err(|error| ToolError::io_from("stat output directory", &error))?;
                if !metadata.is_dir() {
                    return Err(ToolError::AccessDenied(format!(
                        "output parent is not a directory: {}",
                        parent.display()
                    )));
                }
                Ok(path.to_path_buf())
            }
            Self::Restricted { root } => {
                let candidate = restricted_candidate(root, raw)?;
                let file_name = candidate
                    .file_name()
                    .ok_or_else(|| ToolError::AccessDenied("path has no file name".to_owned()))?;
                let parent = candidate
                    .parent()
                    .ok_or_else(|| ToolError::AccessDenied("path has no parent".to_owned()))?;
                check_components_without_symlinks(root, parent)?;
                if let Ok(metadata) = std::fs::symlink_metadata(&candidate) {
                    if metadata.file_type().is_symlink() {
                        return Err(ToolError::AccessDenied(format!(
                            "refusing to write through a symlink: {raw}"
                        )));
                    }
                    if !metadata.is_file() {
                        return Err(ToolError::AccessDenied(format!(
                            "not a regular file: {raw}"
                        )));
                    }
                }
                let metadata = std::fs::metadata(parent)
                    .map_err(|error| ToolError::io_from("stat output directory", &error))?;
                if !metadata.is_dir() {
                    return Err(ToolError::AccessDenied(format!(
                        "output parent is not a directory: {}",
                        parent.display()
                    )));
                }
                let canonical_parent = std::fs::canonicalize(parent)
                    .map_err(|error| ToolError::io_from("canonicalize output directory", &error))?;
                if !canonical_parent.starts_with(root) {
                    return Err(ToolError::AccessDenied(format!(
                        "path escapes the workspace root: {raw}"
                    )));
                }
                Ok(canonical_parent.join(file_name))
            }
        }
    }
}

/// Writes bytes to a file atomically through a temporary file in the same directory.
pub fn write_atomic(path: &Path, bytes: &[u8]) -> Result<(), ToolError> {
    let parent = path
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    let mut temp = tempfile::NamedTempFile::new_in(parent)
        .map_err(|error| ToolError::io_from("create temporary output", &error))?;
    temp.write_all(bytes)
        .map_err(|error| ToolError::io_from("write temporary output", &error))?;
    temp.as_file()
        .sync_all()
        .map_err(|error| ToolError::io_from("sync temporary output", &error))?;
    temp.persist(path)
        .map_err(|error| ToolError::io_from("persist output", &error.error))?;
    Ok(())
}

fn validate_path_text(raw: &str) -> Result<(), ToolError> {
    if raw.is_empty() {
        return Err(ToolError::AccessDenied("path must not be empty".to_owned()));
    }
    if raw.len() > MAX_PATH_BYTES {
        return Err(ToolError::AccessDenied(format!(
            "path exceeds the {MAX_PATH_BYTES}-byte limit"
        )));
    }
    if raw.contains('\0') {
        return Err(ToolError::AccessDenied(
            "path must not contain NUL bytes".to_owned(),
        ));
    }
    Ok(())
}

fn reject_leaf_symlink(path: &Path) -> Result<(), ToolError> {
    if let Ok(metadata) = std::fs::symlink_metadata(path)
        && metadata.file_type().is_symlink()
    {
        return Err(ToolError::AccessDenied(format!(
            "refusing to follow a symbolic link: {}",
            path.display()
        )));
    }
    Ok(())
}

fn restricted_candidate(root: &Path, raw: &str) -> Result<PathBuf, ToolError> {
    let path = Path::new(raw);
    for component in path.components() {
        if matches!(component, Component::ParentDir) {
            return Err(ToolError::AccessDenied(format!(
                "path traversal is not allowed: {raw}"
            )));
        }
    }
    if path.is_absolute() {
        if !path.starts_with(root) {
            return Err(ToolError::AccessDenied(format!(
                "absolute path is outside the workspace root: {raw}"
            )));
        }
        Ok(path.to_path_buf())
    } else {
        Ok(root.join(path))
    }
}

fn check_components_without_symlinks(root: &Path, candidate: &Path) -> Result<(), ToolError> {
    let relative = candidate.strip_prefix(root).map_err(|_| {
        ToolError::AccessDenied(format!(
            "path escapes the workspace root: {}",
            candidate.display()
        ))
    })?;
    let mut current = root.to_path_buf();
    for component in relative.components() {
        match component {
            Component::Normal(part) => {
                current.push(part);
                match std::fs::symlink_metadata(&current) {
                    Ok(metadata) => {
                        if metadata.file_type().is_symlink() {
                            return Err(ToolError::AccessDenied(format!(
                                "symbolic links are not allowed in the workspace: {}",
                                current.display()
                            )));
                        }
                    }
                    Err(error) if error.kind() == std::io::ErrorKind::NotFound => break,
                    Err(error) => return Err(ToolError::io_from("inspect path", &error)),
                }
            }
            Component::CurDir => {}
            Component::ParentDir | Component::RootDir | Component::Prefix(_) => {
                return Err(ToolError::AccessDenied(format!(
                    "invalid path component in {}",
                    candidate.display()
                )));
            }
        }
    }
    Ok(())
}
