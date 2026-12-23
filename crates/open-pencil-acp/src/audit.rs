//! Private JSONL audit log for ACP decisions.
//!
//! Records are appended one JSON value per line and flushed immediately. The log rotates by size,
//! keeping a bounded number of numbered archives (`.1` is the newest). On Unix the log file is
//! restricted to `0600` and directories created for it to `0700`. Sensitive keys are replaced with
//! `[REDACTED]` before anything is written.

use std::fs::{self, DirBuilder, File, OpenOptions};
use std::io::{ErrorKind, Write};
use std::path::{Path, PathBuf};

use serde_json::Value;
use thiserror::Error;

use crate::event::AuditEvent;

#[cfg(unix)]
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt, PermissionsExt};

const REDACTED: &str = "[REDACTED]";
const SENSITIVE_KEYS: [&str; 7] = [
    "authorization",
    "token",
    "api_key",
    "env",
    "headers",
    "secret",
    "password",
];
const DEFAULT_MAX_BYTES: u64 = 1024 * 1024;
const DEFAULT_MAX_ARCHIVES: usize = 5;

#[cfg(unix)]
const PRIVATE_DIR_MODE: u32 = 0o700;
#[cfg(unix)]
const PRIVATE_FILE_MODE: u32 = 0o600;

/// Configuration for an [`AuditLogger`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AuditConfig {
    /// Path of the active JSONL audit log.
    pub path: PathBuf,
    /// Rotate before exceeding this many bytes in the active file; must be non-zero.
    pub max_bytes: u64,
    /// Number of rotated archives to keep (`0` discards old records on rotation).
    pub max_archives: usize,
}

impl AuditConfig {
    /// Builds a configuration with a one MiB size limit and five archives.
    #[must_use]
    pub fn new(path: impl Into<PathBuf>) -> Self {
        Self {
            path: path.into(),
            max_bytes: DEFAULT_MAX_BYTES,
            max_archives: DEFAULT_MAX_ARCHIVES,
        }
    }
}

/// Errors opening, rotating, or writing the audit log.
#[derive(Debug, Error)]
pub enum AuditError {
    /// The audit log configuration or path is not usable.
    #[error("invalid audit log configuration: {0}")]
    InvalidConfig(String),
    /// The audit log or one of its archives could not be opened.
    #[error("cannot open audit log {path}: {source}")]
    Open {
        /// Path that failed to open.
        path: String,
        /// Underlying I/O error.
        #[source]
        source: std::io::Error,
    },
    /// A record could not be written or flushed.
    #[error("cannot write audit log {path}: {source}")]
    Write {
        /// Path that failed to write.
        path: String,
        /// Underlying I/O error.
        #[source]
        source: std::io::Error,
    },
    /// Existing logs could not be rotated.
    #[error("cannot rotate audit log {path}: {source}")]
    Rotate {
        /// Active log path being rotated.
        path: String,
        /// Underlying I/O error.
        #[source]
        source: std::io::Error,
    },
    /// A record could not be serialized as JSON.
    #[error("cannot serialize audit record: {0}")]
    Serialize(#[from] serde_json::Error),
}

/// Append-only JSONL audit log with size rotation and private permissions.
pub struct AuditLogger {
    path: PathBuf,
    max_bytes: u64,
    max_archives: usize,
    file: Option<File>,
    size: u64,
}

impl AuditLogger {
    /// Opens or creates the audit log described by `config`.
    pub fn open(config: AuditConfig) -> Result<Self, AuditError> {
        let AuditConfig {
            path,
            max_bytes,
            max_archives,
        } = config;
        validate_path(&path, max_bytes)?;
        if let Some(parent) = path.parent()
            && !parent.as_os_str().is_empty()
        {
            ensure_private_dirs(parent)?;
        }
        check_existing_target(&path)?;
        let (file, size) = open_handle(&path)?;
        Ok(Self {
            path,
            max_bytes,
            max_archives,
            file: Some(file),
            size,
        })
    }

    /// Returns the active log path.
    #[must_use]
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Serializes and appends one typed audit event.
    pub fn log(&mut self, event: &AuditEvent) -> Result<(), AuditError> {
        let value = serde_json::to_value(event)?;
        self.log_json(value)
    }

    /// Redacts sensitive keys, serializes, and appends one JSON value.
    pub fn log_json(&mut self, event: Value) -> Result<(), AuditError> {
        let redacted = redact_sensitive(event);
        let mut line = serde_json::to_string(&redacted)?;
        line.push('\n');
        self.append_line(line.as_bytes())
    }

    fn append_line(&mut self, line: &[u8]) -> Result<(), AuditError> {
        let line_len = u64::try_from(line.len()).unwrap_or(u64::MAX);
        if self.size > 0 && self.size.saturating_add(line_len) > self.max_bytes {
            self.rotate()?;
        }
        let Some(file) = self.file.as_mut() else {
            return Err(AuditError::Write {
                path: self.path.display().to_string(),
                source: std::io::Error::new(ErrorKind::NotConnected, "audit log is not open"),
            });
        };
        if let Err(source) = file.write_all(line).and_then(|()| file.flush()) {
            self.size = file.metadata().map_or(self.size, |meta| meta.len());
            return Err(AuditError::Write {
                path: self.path.display().to_string(),
                source,
            });
        }
        self.size = self.size.saturating_add(line_len);
        Ok(())
    }

    fn rotate(&mut self) -> Result<(), AuditError> {
        if let Some(file) = self.file.take() {
            drop(file);
        }
        if let Err(error) = rotate_files(&self.path, self.max_archives) {
            match open_handle(&self.path) {
                Ok((file, size)) => {
                    self.file = Some(file);
                    self.size = size;
                }
                Err(_) => {
                    self.file = None;
                    self.size = 0;
                }
            }
            return Err(error);
        }
        let (file, size) = open_handle(&self.path)?;
        self.file = Some(file);
        self.size = size;
        Ok(())
    }
}

/// Replaces values under sensitive keys with `[REDACTED]`, recursively through objects and arrays.
///
/// Keys are matched case-insensitively with `-` and spaces treated like `_`, including variants
/// such as `X-Api-Key`, `access_token`, or `client_secret`.
#[must_use]
pub fn redact_sensitive(value: Value) -> Value {
    match value {
        Value::Object(map) => Value::Object(
            map.into_iter()
                .map(|(key, value)| {
                    if is_sensitive_key(&key) {
                        (key, Value::String(REDACTED.to_owned()))
                    } else {
                        (key, redact_sensitive(value))
                    }
                })
                .collect(),
        ),
        Value::Array(items) => Value::Array(items.into_iter().map(redact_sensitive).collect()),
        other => other,
    }
}

fn is_sensitive_key(key: &str) -> bool {
    let normalized: String = key
        .trim()
        .chars()
        .map(|character| match character {
            '-' | ' ' => '_',
            other => other.to_ascii_lowercase(),
        })
        .collect();
    if SENSITIVE_KEYS.contains(&normalized.as_str()) {
        return true;
    }
    if normalized.ends_with("_api_key")
        || normalized.starts_with("api_key_")
        || normalized.ends_with("_authorization")
        || normalized.ends_with("_headers")
        || normalized == "env"
        || normalized.ends_with("_env")
    {
        return true;
    }
    normalized
        .split('_')
        .any(|part| matches!(part, "token" | "secret" | "password"))
}

fn validate_path(path: &Path, max_bytes: u64) -> Result<(), AuditError> {
    if max_bytes == 0 {
        return Err(AuditError::InvalidConfig(
            "max_bytes must be greater than zero".to_owned(),
        ));
    }
    if path.as_os_str().is_empty() || path.file_name().is_none() {
        return Err(AuditError::InvalidConfig(
            "audit log path must name a file".to_owned(),
        ));
    }
    if path
        .file_name()
        .is_some_and(|name| name.to_string_lossy().contains('\0'))
    {
        return Err(AuditError::InvalidConfig(
            "audit log path contains a NUL byte".to_owned(),
        ));
    }
    Ok(())
}

fn check_existing_target(path: &Path) -> Result<(), AuditError> {
    match fs::symlink_metadata(path) {
        Ok(meta) if meta.file_type().is_symlink() => Err(AuditError::InvalidConfig(format!(
            "audit log path {} is a symbolic link",
            path.display()
        ))),
        Ok(meta) if meta.is_dir() => Err(AuditError::InvalidConfig(format!(
            "audit log path {} is a directory",
            path.display()
        ))),
        Ok(meta) if !meta.is_file() => Err(AuditError::InvalidConfig(format!(
            "audit log path {} is not a regular file",
            path.display()
        ))),
        Ok(_) => Ok(()),
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(()),
        Err(source) => Err(AuditError::Open {
            path: path.display().to_string(),
            source,
        }),
    }
}

fn open_handle(path: &Path) -> Result<(File, u64), AuditError> {
    let mut options = OpenOptions::new();
    options.write(true).append(true).create(true);
    #[cfg(unix)]
    options.mode(PRIVATE_FILE_MODE);
    let file = options.open(path).map_err(|source| AuditError::Open {
        path: path.display().to_string(),
        source,
    })?;
    let meta = file.metadata().map_err(|source| AuditError::Open {
        path: path.display().to_string(),
        source,
    })?;
    if !meta.is_file() {
        return Err(AuditError::InvalidConfig(format!(
            "audit log path {} is not a regular file",
            path.display()
        )));
    }
    #[cfg(unix)]
    file.set_permissions(fs::Permissions::from_mode(PRIVATE_FILE_MODE))
        .map_err(|source| AuditError::Open {
            path: path.display().to_string(),
            source,
        })?;
    Ok((file, meta.len()))
}

fn ensure_private_dirs(dir: &Path) -> Result<(), AuditError> {
    let mut missing = Vec::new();
    let mut current = dir;
    loop {
        match fs::metadata(current) {
            Ok(meta) => {
                if !meta.is_dir() {
                    return Err(AuditError::InvalidConfig(format!(
                        "audit log parent {} is not a directory",
                        current.display()
                    )));
                }
                break;
            }
            Err(error) if error.kind() == ErrorKind::NotFound => {
                missing.push(current.to_path_buf());
                match current.parent() {
                    Some(parent) if !parent.as_os_str().is_empty() => current = parent,
                    _ => break,
                }
            }
            Err(source) => {
                return Err(AuditError::Open {
                    path: current.display().to_string(),
                    source,
                });
            }
        }
    }
    for directory in missing.into_iter().rev() {
        create_private_dir(&directory)?;
    }
    Ok(())
}

fn create_private_dir(dir: &Path) -> Result<(), AuditError> {
    #[cfg(unix)]
    {
        let mut builder = DirBuilder::new();
        builder.mode(PRIVATE_DIR_MODE);
        if let Err(source) = builder.create(dir) {
            if source.kind() != ErrorKind::AlreadyExists {
                return Err(AuditError::Open {
                    path: dir.display().to_string(),
                    source,
                });
            }
            let meta = fs::metadata(dir).map_err(|source| AuditError::Open {
                path: dir.display().to_string(),
                source,
            })?;
            if !meta.is_dir() {
                return Err(AuditError::InvalidConfig(format!(
                    "audit log parent {} is not a directory",
                    dir.display()
                )));
            }
            return Ok(());
        }
        fs::set_permissions(dir, fs::Permissions::from_mode(PRIVATE_DIR_MODE)).map_err(
            |source| AuditError::Open {
                path: dir.display().to_string(),
                source,
            },
        )?;
        Ok(())
    }
    #[cfg(not(unix))]
    {
        fs::create_dir(dir).map_err(|source| AuditError::Open {
            path: dir.display().to_string(),
            source,
        })
    }
}

fn rotate_files(path: &Path, max_archives: usize) -> Result<(), AuditError> {
    let display = path.display().to_string();
    if max_archives == 0 {
        return remove_if_exists(path).map_err(|source| AuditError::Rotate {
            path: display,
            source,
        });
    }
    let oldest = archive_path(path, max_archives);
    remove_if_exists(&oldest).map_err(|source| AuditError::Rotate {
        path: oldest.display().to_string(),
        source,
    })?;
    for index in (1..max_archives).rev() {
        let from = archive_path(path, index);
        let to = archive_path(path, index + 1);
        rename_if_exists(&from, &to).map_err(|source| AuditError::Rotate {
            path: from.display().to_string(),
            source,
        })?;
    }
    let first = archive_path(path, 1);
    rename_if_exists(path, &first).map_err(|source| AuditError::Rotate {
        path: display,
        source,
    })?;
    Ok(())
}

fn archive_path(path: &Path, index: usize) -> PathBuf {
    let mut name = path.as_os_str().to_os_string();
    name.push(format!(".{index}"));
    PathBuf::from(name)
}

fn remove_if_exists(path: &Path) -> Result<(), std::io::Error> {
    match fs::remove_file(path) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(()),
        Err(error) => Err(error),
    }
}

fn rename_if_exists(from: &Path, to: &Path) -> Result<(), std::io::Error> {
    match fs::rename(from, to) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(()),
        Err(error) => Err(error),
    }
}

#[cfg(test)]
mod tests {
    use std::io::Read;

    use serde_json::json;
    use tempfile::tempdir;

    use super::*;
    use crate::event::AuditKind;

    fn read_lines(path: &Path) -> Vec<Value> {
        let text = fs::read_to_string(path).unwrap();
        text.lines()
            .map(|line| serde_json::from_str(line).unwrap())
            .collect()
    }

    #[test]
    fn writes_valid_jsonl_and_appends_on_reopen() {
        let root = tempdir().unwrap();
        let path = root.path().join("logs").join("audit.jsonl");
        let mut logger = AuditLogger::open(AuditConfig::new(&path)).unwrap();
        let mut event = AuditEvent::new(AuditKind::Permission, "allowed");
        event.session_id = Some("session-1".to_owned());
        event.tool_call_id = Some("call-1".to_owned());
        logger.log(&event).unwrap();
        logger
            .log_json(json!({"kind": "mode", "outcome": "blocked"}))
            .unwrap();

        let lines = read_lines(&path);
        assert_eq!(lines.len(), 2);
        assert_eq!(lines[0]["kind"], "permission");
        assert_eq!(lines[0]["sessionId"], "session-1");
        assert_eq!(lines[0]["outcome"], "allowed");
        assert_eq!(lines[1]["kind"], "mode");

        drop(logger);
        let mut reopened = AuditLogger::open(AuditConfig::new(&path)).unwrap();
        reopened.log_json(json!({"kind": "elicitation"})).unwrap();
        let lines = read_lines(&path);
        assert_eq!(lines.len(), 3);
        assert_eq!(lines[2]["kind"], "elicitation");
    }

    #[test]
    fn redacts_sensitive_keys_recursively() {
        let input = json!({
            "authorization": "Bearer secret",
            "access_token": "abc",
            "api_key": "key",
            "X-Api-Key": "key2",
            "env": {"HOME": "/home/user"},
            "headers": {"accept": "json"},
            "client_secret": "shh",
            "password": "p@ss",
            "nested": {"Password": "x", "token_count": "still text", "value": "ok"},
            "items": [{"token": "inner"}, "plain"],
            "name": "visible"
        });
        let redacted = redact_sensitive(input);
        for key in [
            "authorization",
            "access_token",
            "api_key",
            "X-Api-Key",
            "env",
            "headers",
            "client_secret",
            "password",
        ] {
            assert_eq!(redacted[key], "[REDACTED]", "{key}");
        }
        assert_eq!(redacted["nested"]["Password"], "[REDACTED]");
        assert_eq!(redacted["nested"]["value"], "ok");
        assert_eq!(redacted["items"][0]["token"], "[REDACTED]");
        assert_eq!(redacted["items"][1], "plain");
        assert_eq!(redacted["name"], "visible");
    }

    #[test]
    fn log_json_redacts_what_reaches_disk() {
        let root = tempdir().unwrap();
        let path = root.path().join("audit.jsonl");
        let mut logger = AuditLogger::open(AuditConfig::new(&path)).unwrap();
        logger
            .log_json(json!({"headers": {"authorization": "Bearer x"}, "outcome": "ok"}))
            .unwrap();
        let lines = read_lines(&path);
        assert_eq!(lines[0]["headers"], "[REDACTED]");
        assert_eq!(lines[0]["outcome"], "ok");
    }

    #[cfg(unix)]
    #[test]
    fn applies_private_permissions_on_unix() {
        use std::os::unix::fs::PermissionsExt;

        let root = tempdir().unwrap();
        let dir = root.path().join("private").join("logs");
        let path = dir.join("audit.jsonl");
        let mut logger = AuditLogger::open(AuditConfig::new(&path)).unwrap();
        logger.log_json(json!({"ok": true})).unwrap();

        let file_mode = fs::metadata(&path).unwrap().permissions().mode() & 0o777;
        assert_eq!(file_mode, 0o600);
        let dir_mode = fs::metadata(&dir).unwrap().permissions().mode() & 0o777;
        assert_eq!(dir_mode, 0o700);

        fs::set_permissions(&path, fs::Permissions::from_mode(0o644)).unwrap();
        drop(logger);
        let _reopened = AuditLogger::open(AuditConfig::new(&path)).unwrap();
        let file_mode = fs::metadata(&path).unwrap().permissions().mode() & 0o777;
        assert_eq!(file_mode, 0o600);
    }

    #[test]
    fn rotates_by_size_and_keeps_max_archives() {
        let root = tempdir().unwrap();
        let path = root.path().join("audit.jsonl");
        let config = AuditConfig {
            path: path.clone(),
            max_bytes: 100,
            max_archives: 2,
        };
        let mut logger = AuditLogger::open(config).unwrap();
        let padding = "x".repeat(60);
        for index in 0..5 {
            logger
                .log_json(json!({"index": index, "padding": padding}))
                .unwrap();
        }

        let current = read_lines(&path);
        assert_eq!(current.len(), 1);
        assert_eq!(current[0]["index"], 4);

        let first = read_lines(&archive_path(&path, 1));
        assert_eq!(first.len(), 1);
        assert_eq!(first[0]["index"], 3);

        let second = read_lines(&archive_path(&path, 2));
        assert_eq!(second.len(), 1);
        assert_eq!(second[0]["index"], 2);

        assert!(!archive_path(&path, 3).exists());
    }

    #[test]
    fn rotates_with_zero_archives() {
        let root = tempdir().unwrap();
        let path = root.path().join("audit.jsonl");
        let config = AuditConfig {
            path: path.clone(),
            max_bytes: 50,
            max_archives: 0,
        };
        let mut logger = AuditLogger::open(config).unwrap();
        logger.log_json(json!({"value": "a".repeat(40)})).unwrap();
        logger.log_json(json!({"value": "b".repeat(40)})).unwrap();
        let lines = read_lines(&path);
        assert_eq!(lines.len(), 1);
        assert!(lines[0]["value"].as_str().unwrap().starts_with('b'));
        assert!(!archive_path(&path, 1).exists());
    }

    #[test]
    fn rejects_invalid_paths_and_config() {
        let root = tempdir().unwrap();

        let empty = AuditConfig {
            path: PathBuf::new(),
            max_bytes: 1024,
            max_archives: 1,
        };
        assert!(matches!(
            AuditLogger::open(empty),
            Err(AuditError::InvalidConfig(_))
        ));

        let directory_path = root.path().join("as-directory");
        fs::create_dir(&directory_path).unwrap();
        assert!(matches!(
            AuditLogger::open(AuditConfig::new(&directory_path)),
            Err(AuditError::InvalidConfig(_))
        ));

        let parent_file = root.path().join("not-a-dir");
        File::create(&parent_file).unwrap();
        assert!(matches!(
            AuditLogger::open(AuditConfig::new(parent_file.join("audit.jsonl"))),
            Err(AuditError::InvalidConfig(_))
        ));

        let zero_budget = AuditConfig {
            path: root.path().join("audit.jsonl"),
            max_bytes: 0,
            max_archives: 1,
        };
        assert!(matches!(
            AuditLogger::open(zero_budget),
            Err(AuditError::InvalidConfig(_))
        ));

        let mut contents = String::new();
        let mut file = File::open(&parent_file).unwrap();
        file.read_to_string(&mut contents).unwrap();
        assert!(contents.is_empty());
    }

    #[cfg(unix)]
    #[test]
    fn rejects_symlink_target() {
        use std::os::unix::fs::symlink;

        let root = tempdir().unwrap();
        let target = root.path().join("target.jsonl");
        File::create(&target).unwrap();
        let link = root.path().join("link.jsonl");
        symlink(&target, &link).unwrap();
        assert!(matches!(
            AuditLogger::open(AuditConfig::new(&link)),
            Err(AuditError::InvalidConfig(_))
        ));
    }
}
