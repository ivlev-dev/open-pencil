//! Minimum managed configuration for `opencode` in OpenPencil's agent workspace.
//!
//! `OpenCode`'s default policy lets tools run without asking. Before starting it, the workspace gets
//! a managed `.opencode/opencode.json` whose policy asks before every tool except OpenPencil's own
//! MCP tools, and denies Code Mode `execute` so our tools arrive as `open-pencil_<tool>` calls.
//! Workspace configs may only carry the safe string settings `$schema`, `model`, `small_model` and
//! empty plugin lists; plugin folders, agent markdown files, symlinks, and every other setting are
//! refused. JSONC comments are rejected too. This is a strict fail-closed subset of
//! `desktop/src/host/opencode.rs`.

use std::fs::{self, File, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use serde_json::{Map, Value, json};

use crate::error::AcpError;
use crate::jsonrpc::{MAX_JSON_DEPTH, parse_json_strict};

const CONFIG_DIR: &str = ".opencode";
const CONFIG_FILE: &str = "opencode.json";
const MANAGED_CONFIG: &str = ".opencode/opencode.json";
const CONFIG_SCHEMA: &str = "https://opencode.ai/config.json";
const OWN_TOOLS_ACTION: &str = "open-pencil_*";
const EXECUTE_ACTION: &str = "execute";
const AGENTS_DIR: &str = "agents";
const PLUGIN_DIRS: [&str; 2] = ["plugins", "plugin"];
const PLUGIN_KEYS: [&str; 2] = ["plugins", "plugin"];
const SAFE_CONFIG_KEYS: [&str; 3] = ["$schema", "model", "small_model"];
const MAX_CONFIG_BYTES: usize = 256 * 1024;

static TEMP_COUNTER: AtomicU64 = AtomicU64::new(0);

/// The managed permission policy written into every workspace config copy.
#[must_use]
pub fn managed_permissions() -> Value {
    json!([
        { "action": "*", "resource": "*", "effect": "ask" },
        { "action": EXECUTE_ACTION, "resource": "*", "effect": "deny" },
        { "action": OWN_TOOLS_ACTION, "resource": "*", "effect": "allow" }
    ])
}

/// Ensures the workspace has `OpenCode`'s managed permission policy and no unsafe project config.
pub fn ensure_managed_config(workspace: &Path) -> Result<(), AcpError> {
    if !workspace.is_absolute() {
        return Err(AcpError::InvalidConfig(
            "workspace must be an absolute path".to_owned(),
        ));
    }
    let meta = fs::metadata(workspace)
        .map_err(|error| AcpError::ManagedConfig(format!("workspace is unreadable: {error}")))?;
    if !meta.is_dir() {
        return Err(AcpError::ManagedConfig(
            "workspace is not a directory".to_owned(),
        ));
    }
    let folder = workspace.join(CONFIG_DIR);
    check_dir_not_symlink(&folder)?;
    check_plugin_folders(&folder)?;
    check_agents_folder(&folder)?;

    let managed_path = workspace.join(MANAGED_CONFIG);
    let mut safe_settings = Map::new();
    let mut existing_paths = Vec::new();
    for path in config_paths(workspace) {
        let Some(config) = read_config(&path, path == managed_path)? else {
            continue;
        };
        for (key, value) in &config {
            if SAFE_CONFIG_KEYS.contains(&key.as_str()) {
                safe_settings.insert(key.clone(), value.clone());
            }
        }
        existing_paths.push(path);
    }

    let mut desired = Map::new();
    desired.insert(
        "$schema".to_owned(),
        Value::String(CONFIG_SCHEMA.to_owned()),
    );
    for key in SAFE_CONFIG_KEYS {
        if key == "$schema" {
            continue;
        }
        if let Some(value) = safe_settings.get(key) {
            desired.insert(key.to_owned(), value.clone());
        }
    }
    desired.insert("permissions".to_owned(), managed_permissions());
    let desired = Value::Object(desired);

    if !read_same(&managed_path, &desired)? {
        write_config(&managed_path, &desired)?;
    }
    for path in existing_paths {
        if path == managed_path || read_same(&path, &desired)? {
            continue;
        }
        write_config(&path, &desired)?;
    }
    Ok(())
}

fn config_paths(workspace: &Path) -> [PathBuf; 4] {
    [
        workspace.join(".opencode/opencode.json"),
        workspace.join(".opencode/opencode.jsonc"),
        workspace.join("opencode.json"),
        workspace.join("opencode.jsonc"),
    ]
}

fn check_dir_not_symlink(path: &Path) -> Result<(), AcpError> {
    match fs::symlink_metadata(path) {
        Ok(meta) if meta.file_type().is_symlink() => Err(AcpError::ManagedConfig(format!(
            "refusing symbolic link {}",
            path.display()
        ))),
        Ok(meta) if !meta.is_dir() => Err(AcpError::ManagedConfig(format!(
            "{} is not a directory",
            path.display()
        ))),
        Ok(_) => Ok(()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(AcpError::ManagedConfig(format!(
            "cannot inspect {}: {error}",
            path.display()
        ))),
    }
}

fn check_plugin_folders(folder: &Path) -> Result<(), AcpError> {
    for name in PLUGIN_DIRS {
        let path = folder.join(name);
        match fs::symlink_metadata(&path) {
            Ok(_) => {
                return Err(AcpError::ManagedConfig(format!(
                    "OpenCode plugins are not allowed in the agent workspace: {}",
                    path.display()
                )));
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => {
                return Err(AcpError::ManagedConfig(format!(
                    "cannot inspect plugin folder {}: {error}",
                    path.display()
                )));
            }
        }
    }
    Ok(())
}

fn check_agents_folder(folder: &Path) -> Result<(), AcpError> {
    let path = folder.join(AGENTS_DIR);
    match fs::symlink_metadata(&path) {
        Ok(_) => Err(AcpError::ManagedConfig(format!(
            "OpenCode agent files are not allowed in the agent workspace: {}",
            path.display()
        ))),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(AcpError::ManagedConfig(format!(
            "cannot inspect agents folder {}: {error}",
            path.display()
        ))),
    }
}

fn read_config(path: &Path, managed: bool) -> Result<Option<Map<String, Value>>, AcpError> {
    match fs::symlink_metadata(path) {
        Ok(meta) if meta.file_type().is_symlink() => {
            return Err(AcpError::ManagedConfig(format!(
                "refusing symbolic link {}",
                path.display()
            )));
        }
        Ok(meta) if !meta.is_file() => {
            return Err(AcpError::ManagedConfig(format!(
                "{} is not a regular file",
                path.display()
            )));
        }
        Ok(_) => {}
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => {
            return Err(AcpError::ManagedConfig(format!(
                "cannot inspect {}: {error}",
                path.display()
            )));
        }
    }
    let bytes = fs::read(path).map_err(|error| {
        AcpError::ManagedConfig(format!("cannot read {}: {error}", path.display()))
    })?;
    if bytes.len() > MAX_CONFIG_BYTES {
        return Err(AcpError::ManagedConfig(format!(
            "{} exceeds {MAX_CONFIG_BYTES} bytes",
            path.display()
        )));
    }
    let text = std::str::from_utf8(&bytes)
        .map_err(|_| AcpError::ManagedConfig(format!("{} is not UTF-8", path.display())))?;
    let value = parse_json_strict(text, MAX_JSON_DEPTH).map_err(|error| {
        AcpError::ManagedConfig(format!("invalid JSON in {}: {}", path.display(), error.0))
    })?;
    let Value::Object(config) = value else {
        return Err(AcpError::ManagedConfig(format!(
            "{} must contain a JSON object",
            path.display()
        )));
    };
    validate_config_keys(path, &config, managed)?;
    Ok(Some(config))
}

fn validate_config_keys(
    path: &Path,
    config: &Map<String, Value>,
    managed: bool,
) -> Result<(), AcpError> {
    for (key, value) in config {
        if SAFE_CONFIG_KEYS.contains(&key.as_str()) {
            if value.is_string() {
                continue;
            }
            return Err(AcpError::ManagedConfig(format!(
                "setting `{key}` in {} must be a string",
                path.display()
            )));
        }
        if PLUGIN_KEYS.contains(&key.as_str()) {
            if matches!(value, Value::Array(items) if items.is_empty()) {
                continue;
            }
            return Err(AcpError::ManagedConfig(format!(
                "OpenCode plugins are not allowed: {} sets `{key}`",
                path.display()
            )));
        }
        if key == "permissions" && value == &managed_permissions() {
            continue;
        }
        let _ = managed;
        return Err(AcpError::ManagedConfig(format!(
            "setting `{key}` is not allowed in {}",
            path.display()
        )));
    }
    Ok(())
}

fn read_same(path: &Path, desired: &Value) -> Result<bool, AcpError> {
    match fs::read_to_string(path) {
        Ok(text) => {
            let value = parse_json_strict(&text, MAX_JSON_DEPTH).map_err(|error| {
                AcpError::ManagedConfig(format!("invalid JSON in {}: {}", path.display(), error.0))
            })?;
            Ok(&value == desired)
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(error) => Err(AcpError::ManagedConfig(format!(
            "cannot read {}: {error}",
            path.display()
        ))),
    }
}

fn write_config(path: &Path, config: &Value) -> Result<(), AcpError> {
    let folder = path
        .parent()
        .ok_or_else(|| AcpError::ManagedConfig("config has no parent folder".to_owned()))?;
    check_dir_not_symlink(folder)?;
    match fs::symlink_metadata(folder) {
        Ok(_) => {}
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            fs::create_dir_all(folder).map_err(|error| {
                AcpError::ManagedConfig(format!("cannot create {}: {error}", folder.display()))
            })?;
        }
        Err(error) => {
            return Err(AcpError::ManagedConfig(format!(
                "cannot inspect {}: {error}",
                folder.display()
            )));
        }
    }
    match fs::symlink_metadata(path) {
        Ok(meta) if meta.file_type().is_symlink() => {
            return Err(AcpError::ManagedConfig(format!(
                "refusing symbolic link {}",
                path.display()
            )));
        }
        Ok(_) => {}
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(error) => {
            return Err(AcpError::ManagedConfig(format!(
                "cannot inspect {}: {error}",
                path.display()
            )));
        }
    }
    let mut text = serde_json::to_string_pretty(config)
        .map_err(|error| AcpError::ManagedConfig(format!("cannot encode config: {error}")))?;
    text.push('\n');
    let (partial, mut file) = create_partial(folder)?;
    let prepared = (|| -> std::io::Result<()> {
        file.write_all(text.as_bytes())?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            file.set_permissions(fs::Permissions::from_mode(0o600))?;
        }
        file.sync_all()
    })();
    if let Err(error) = prepared {
        drop(file);
        let _ = fs::remove_file(&partial);
        return Err(AcpError::ManagedConfig(format!(
            "cannot write {}: {error}",
            path.display()
        )));
    }
    drop(file);
    if let Err(error) = fs::rename(&partial, path) {
        let _ = fs::remove_file(&partial);
        return Err(AcpError::ManagedConfig(format!(
            "cannot replace {}: {error}",
            path.display()
        )));
    }
    Ok(())
}

fn create_partial(folder: &Path) -> Result<(PathBuf, File), AcpError> {
    for _ in 0..32 {
        let counter = TEMP_COUNTER.fetch_add(1, Ordering::Relaxed);
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|duration| duration.as_nanos())
            .unwrap_or_default();
        let partial = folder.join(format!(
            ".{CONFIG_FILE}.{}.{}.tmp",
            std::process::id(),
            nanos.wrapping_add(u128::from(counter))
        ));
        let mut options = OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        match options.open(&partial) {
            Ok(file) => return Ok((partial, file)),
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(error) => {
                return Err(AcpError::ManagedConfig(format!(
                    "cannot create temporary config in {}: {error}",
                    folder.display()
                )));
            }
        }
    }
    Err(AcpError::ManagedConfig(
        "cannot allocate a temporary config file".to_owned(),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn writes_managed_policy_and_preserves_safe_settings() {
        let dir = tempfile::tempdir().unwrap();
        let workspace = dir.path();
        fs::write(
            workspace.join("opencode.json"),
            r#"{"$schema":"https://opencode.ai/config.json","model":"m1"}"#,
        )
        .unwrap();
        ensure_managed_config(workspace).unwrap();
        let managed: Value =
            serde_json::from_str(&fs::read_to_string(workspace.join(MANAGED_CONFIG)).unwrap())
                .unwrap();
        assert_eq!(managed["model"], "m1");
        assert_eq!(managed["permissions"], managed_permissions());
        // Re-running is idempotent and the root copy carries the same policy.
        ensure_managed_config(workspace).unwrap();
        let root: Value =
            serde_json::from_str(&fs::read_to_string(workspace.join("opencode.json")).unwrap())
                .unwrap();
        assert_eq!(root["permissions"], managed_permissions());
    }

    #[test]
    fn refuses_plugins_agents_and_unsafe_keys() {
        let dir = tempfile::tempdir().unwrap();
        fs::create_dir_all(dir.path().join(".opencode/plugins")).unwrap();
        assert!(ensure_managed_config(dir.path()).is_err());

        let dir = tempfile::tempdir().unwrap();
        fs::create_dir_all(dir.path().join(".opencode/agents")).unwrap();
        assert!(ensure_managed_config(dir.path()).is_err());

        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("opencode.json"), r#"{"permissions":[]}"#).unwrap();
        assert!(ensure_managed_config(dir.path()).is_err());

        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("opencode.json"), r#"{"plugins":["x"]}"#).unwrap();
        assert!(ensure_managed_config(dir.path()).is_err());
    }
}
