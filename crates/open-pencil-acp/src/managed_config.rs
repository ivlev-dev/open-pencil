//! Managed configuration for `opencode` in OpenPencil's agent workspace.
//!
//! `OpenCode`'s default policy lets tools run without asking. Before starting it, the workspace gets
//! a managed `.opencode/opencode.json` whose policy asks before every tool except OpenPencil's own
//! MCP tools, and denies Code Mode `execute` so our tools arrive as `open-pencil_<tool>` calls.
//! Workspace configs may only carry the safe string settings `$schema`, `model`, `small_model` and
//! empty plugin lists; plugin folders, agent files that set permissions, symlinks, and every other
//! setting are refused. JSONC comments and trailing commas are accepted and removed on rewrite.

use std::fs::{self, File, OpenOptions};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

use serde_json::{Map, Value};

use crate::error::AcpError;
use crate::jsonrpc::{MAX_JSON_DEPTH, parse_json_strict};
use crate::policy::{is_known_managed_permissions, managed_permissions_json};

const CONFIG_DIR: &str = ".opencode";
const CONFIG_FILE: &str = "opencode.json";
const MANAGED_CONFIG: &str = ".opencode/opencode.json";
const CONFIG_SCHEMA: &str = "https://opencode.ai/config.json";
const AGENTS_DIR: &str = "agents";
const PLUGIN_DIRS: [&str; 2] = ["plugins", "plugin"];
const PLUGIN_KEYS: [&str; 2] = ["plugins", "plugin"];
const SAFE_CONFIG_KEYS: [&str; 3] = ["$schema", "model", "small_model"];
const MANAGED_CONFIG_KEYS: [&str; 4] = ["permissions", "permission", "agents", "agent"];
const MAX_CONFIG_BYTES: usize = 256 * 1024;
const MAX_AGENT_BYTES: usize = 256 * 1024;

/// The managed permission policy written into every workspace config copy.
#[must_use]
pub fn managed_permissions() -> Value {
    managed_permissions_json()
}

/// Ensures the workspace has `OpenCode`'s managed permission policy and no unsafe project config.
pub fn ensure_managed_config(workspace: &Path) -> Result<(), AcpError> {
    if !workspace.is_absolute() {
        return Err(AcpError::InvalidConfig(
            "workspace must be an absolute path".to_owned(),
        ));
    }
    let meta = fs::symlink_metadata(workspace)
        .map_err(|error| AcpError::ManagedConfig(format!("workspace is unreadable: {error}")))?;
    if meta.file_type().is_symlink() {
        return Err(AcpError::ManagedConfig(format!(
            "workspace {} is a symbolic link, which OpenPencil will not follow.",
            workspace.display()
        )));
    }
    if !meta.is_dir() {
        return Err(AcpError::ManagedConfig(
            "workspace is not a directory".to_owned(),
        ));
    }
    sync_config(workspace).map(|_| ())
}

fn sync_config(workspace: &Path) -> Result<bool, AcpError> {
    let folder = workspace.join(CONFIG_DIR);
    check_config_folder(&folder)?;
    check_plugin_folders(workspace)?;
    check_agent_files(workspace)?;

    let managed_path = workspace.join(MANAGED_CONFIG);
    let mut merged = Map::new();
    let mut existing = Vec::new();
    for path in config_paths(workspace) {
        if let Some(config) = read_config(&path)? {
            let managed = path == managed_path;
            validate_config_keys(&path, &config, managed)?;
            for (key, value) in &config {
                if SAFE_CONFIG_KEYS.contains(&key.as_str())
                    || (managed && matches!(key.as_str(), "agents" | "agent"))
                {
                    merged.insert(key.clone(), value.clone());
                }
            }
            existing.push((path, config));
        }
    }
    let desired = managed_config(Some(&Value::Object(merged)));
    let workspace_desired = workspace_config(&desired);
    let mut changed = false;
    let managed = existing
        .iter()
        .find(|(path, _)| path == &managed_path)
        .map(|(_, config)| Value::Object(config.clone()));
    if managed.as_ref() != Some(&desired) {
        write_config(&managed_path, &desired)?;
        changed = true;
    }
    for (path, config) in &existing {
        if path == &managed_path || Value::Object(config.clone()) == workspace_desired {
            continue;
        }
        write_config(path, &workspace_desired)?;
        changed = true;
    }
    Ok(changed)
}

fn managed_config(existing: Option<&Value>) -> Value {
    let mut config = match existing {
        Some(Value::Object(map)) => map.clone(),
        _ => Map::new(),
    };
    config.remove("permission");
    for key in PLUGIN_KEYS {
        config.remove(key);
    }
    for key in ["agents", "agent"] {
        if let Some(Value::Object(agents)) = config.get_mut(key) {
            for agent in agents.values_mut() {
                if let Value::Object(agent) = agent {
                    agent.remove("permissions");
                    agent.remove("permission");
                }
            }
        }
    }
    config.insert(
        "$schema".to_owned(),
        Value::String(CONFIG_SCHEMA.to_owned()),
    );
    config.insert("permissions".to_owned(), managed_permissions());
    Value::Object(config)
}

fn workspace_config(managed: &Value) -> Value {
    let mut config = match managed {
        Value::Object(map) => map.clone(),
        _ => Map::new(),
    };
    for key in ["agents", "agent"] {
        config.remove(key);
    }
    Value::Object(config)
}

fn strip_jsonc(text: &str) -> Result<String, String> {
    let mut without_comments = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    let mut in_string = false;
    let mut escaped = false;
    while let Some(c) = chars.next() {
        if in_string {
            without_comments.push(c);
            if escaped {
                escaped = false;
            } else if c == '\\' {
                escaped = true;
            } else if c == '"' {
                in_string = false;
            }
            continue;
        }
        match c {
            '"' => {
                in_string = true;
                without_comments.push(c);
            }
            '/' => match chars.peek().copied() {
                Some('/') => {
                    chars.next();
                    for next in chars.by_ref() {
                        if next == '\n' {
                            without_comments.push('\n');
                            break;
                        }
                    }
                }
                Some('*') => {
                    chars.next();
                    let mut closed = false;
                    let mut previous = '\0';
                    for next in chars.by_ref() {
                        if previous == '*' && next == '/' {
                            closed = true;
                            break;
                        }
                        if next == '\n' {
                            without_comments.push('\n');
                        }
                        previous = next;
                    }
                    if !closed {
                        return Err("unterminated block comment".to_owned());
                    }
                }
                _ => without_comments.push(c),
            },
            _ => without_comments.push(c),
        }
    }

    let mut cleaned = String::with_capacity(without_comments.len());
    let mut chars = without_comments.chars().peekable();
    let mut in_string = false;
    let mut escaped = false;
    while let Some(c) = chars.next() {
        if in_string {
            cleaned.push(c);
            if escaped {
                escaped = false;
            } else if c == '\\' {
                escaped = true;
            } else if c == '"' {
                in_string = false;
            }
            continue;
        }
        if c == '"' {
            in_string = true;
            cleaned.push(c);
            continue;
        }
        if c == ',' {
            let next = chars.clone().find(|next| !next.is_whitespace());
            if matches!(next, Some('}') | Some(']')) {
                continue;
            }
        }
        cleaned.push(c);
    }
    Ok(cleaned)
}

fn parse_config(text: &str) -> Result<Map<String, Value>, String> {
    let text = text.trim_start_matches('\u{feff}');
    if text.trim().is_empty() {
        return Ok(Map::new());
    }
    let stripped = strip_jsonc(text)?;
    let value = parse_json_strict(&stripped, MAX_JSON_DEPTH).map_err(|error| error.0)?;
    match value {
        Value::Object(map) => Ok(map),
        _ => Err("the configuration is not a JSON object".to_owned()),
    }
}

fn config_paths(workspace: &Path) -> [PathBuf; 4] {
    let root = workspace.to_path_buf();
    let folder = workspace.join(CONFIG_DIR);
    [
        root.join("opencode.json"),
        root.join("opencode.jsonc"),
        folder.join(CONFIG_FILE),
        folder.join("opencode.jsonc"),
    ]
}

fn symlink_error(path: &Path, what: &str) -> AcpError {
    AcpError::ManagedConfig(format!(
        "OpenCode's {what} {} is a symbolic link, which OpenPencil will not follow.",
        path.display()
    ))
}

fn open_checked(path: &Path, what: &str) -> Result<Option<File>, AcpError> {
    match fs::symlink_metadata(path) {
        Ok(meta) if meta.file_type().is_symlink() => return Err(symlink_error(path, what)),
        Ok(meta) if !meta.is_file() => {
            return Err(AcpError::ManagedConfig(format!(
                "OpenCode's {what} {} is not a regular file.",
                path.display()
            )));
        }
        Ok(_) => {}
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => {
            return Err(AcpError::ManagedConfig(format!(
                "Could not read OpenCode's {what} {}: {error}",
                path.display()
            )));
        }
    }
    let file = match File::open(path) {
        Ok(file) => file,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => {
            return Err(AcpError::ManagedConfig(format!(
                "Could not read OpenCode's {what} {}: {error}",
                path.display()
            )));
        }
    };
    let meta = fs::symlink_metadata(path).map_err(|error| {
        AcpError::ManagedConfig(format!("Could not read OpenCode's {what}: {error}"))
    })?;
    if meta.file_type().is_symlink() {
        return Err(symlink_error(path, what));
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        let opened = file.metadata().map_err(|error| {
            AcpError::ManagedConfig(format!("Could not read OpenCode's {what}: {error}"))
        })?;
        if meta.dev() != opened.dev() || meta.ino() != opened.ino() {
            return Err(AcpError::ManagedConfig(format!(
                "OpenCode's {what} {} changed while it was read.",
                path.display()
            )));
        }
    }
    Ok(Some(file))
}

fn read_checked_text(path: &Path, what: &str, limit: usize) -> Result<Option<String>, AcpError> {
    let Some(file) = open_checked(path, what)? else {
        return Ok(None);
    };
    let mut bytes = Vec::new();
    file.take(u64::try_from(limit).unwrap_or(u64::MAX) + 1)
        .read_to_end(&mut bytes)
        .map_err(|error| {
            AcpError::ManagedConfig(format!("Could not read OpenCode's {what}: {error}"))
        })?;
    if bytes.len() > limit {
        return Err(AcpError::ManagedConfig(format!(
            "OpenCode's {what} {} exceeds {limit} bytes.",
            path.display()
        )));
    }
    String::from_utf8(bytes).map(Some).map_err(|_| {
        AcpError::ManagedConfig(format!(
            "OpenCode's {what} {} is not UTF-8.",
            path.display()
        ))
    })
}

fn read_config(path: &Path) -> Result<Option<Map<String, Value>>, AcpError> {
    let Some(text) = read_checked_text(path, "configuration", MAX_CONFIG_BYTES)? else {
        return Ok(None);
    };
    parse_config(&text).map(Some).map_err(|error| {
        AcpError::ManagedConfig(format!(
            "Could not parse OpenCode's configuration {}: {error}",
            path.display()
        ))
    })
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum FrontmatterCheck {
    NoFrontmatter,
    Allowed,
    SetsPermissions,
    Unsupported,
}

enum FrontmatterLine {
    Ignored,
    Key(String),
    Unsupported,
}

fn trim_trailing_space(line: &str) -> &str {
    line.trim_end_matches([' ', '\t', '\r'])
}

fn trim_leading_space(line: &str) -> &str {
    line.trim_start_matches([' ', '\t'])
}

fn starts_block_scalar(value: &str) -> bool {
    let mut chars = value.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    if first != '|' && first != '>' {
        return false;
    }
    let rest: String = chars.collect();
    let rest = rest.trim_end();
    let mut chars = rest.chars().peekable();
    while matches!(chars.peek().copied(), Some('-' | '+' | '0'..='9')) {
        chars.next();
    }
    match chars.peek().copied() {
        None => true,
        Some(' ' | '\t') => {
            let tail: String = chars.collect();
            let tail = tail.trim_start();
            tail.is_empty() || tail.starts_with('#')
        }
        Some(_) => false,
    }
}

fn opens_block_scalar(line: &str) -> bool {
    let trimmed = trim_leading_space(line);
    if let Some(item) = trimmed.strip_prefix("- ")
        && starts_block_scalar(trim_leading_space(item))
    {
        return true;
    }
    let mut chars = trimmed.chars().peekable();
    let mut quote = None;
    while let Some(c) = chars.next() {
        if let Some(active) = quote {
            if active == '"' {
                if c == '\\' {
                    chars.next();
                } else if c == '"' {
                    quote = None;
                }
            } else if active == '\'' {
                if chars.peek().copied() == Some('\'') {
                    chars.next();
                } else {
                    quote = None;
                }
            }
            continue;
        }
        match c {
            '"' | '\'' => quote = Some(c),
            '#' => break,
            ':' if matches!(chars.peek().copied(), None | Some(' ' | '\t')) => {
                let value: String = chars.collect();
                return starts_block_scalar(trim_leading_space(&value));
            }
            _ => {}
        }
    }
    false
}

fn suspicious_yaml_line(line: &str) -> bool {
    let trimmed = trim_leading_space(line);
    if trimmed.is_empty() || trimmed.starts_with('#') {
        return false;
    }
    if trimmed.starts_with("<<") || trimmed.starts_with("\"<<\"") || trimmed.starts_with("'<<'") {
        return true;
    }
    let mut chars = trimmed.chars().peekable();
    let mut at_node_start = true;
    let mut quote = None;
    let mut previous_whitespace = true;
    while let Some(c) = chars.next() {
        if let Some(active) = quote {
            if active == '"' {
                if c == '\\' {
                    chars.next();
                } else if c == '"' {
                    quote = None;
                }
            } else if active == '\'' {
                if chars.peek().copied() == Some('\'') {
                    chars.next();
                } else {
                    quote = None;
                }
            }
            previous_whitespace = false;
            continue;
        }
        if c == '#' && (at_node_start || previous_whitespace) {
            break;
        }
        if c == ' ' || c == '\t' {
            previous_whitespace = true;
            continue;
        }
        if at_node_start {
            match c {
                '"' | '\'' => {
                    quote = Some(c);
                    at_node_start = false;
                }
                '{' | '[' | '&' | '*' | '!' | '%' => return true,
                '?' if matches!(chars.peek().copied(), None | Some(' ' | '\t')) => return true,
                '-' if matches!(chars.peek().copied(), None | Some(' ' | '\t')) => {
                    previous_whitespace = true;
                    continue;
                }
                '<' if chars.peek().copied() == Some('<') => return true,
                _ => at_node_start = false,
            }
            previous_whitespace = false;
            continue;
        }
        if c == ':' && matches!(chars.peek().copied(), None | Some(' ' | '\t')) {
            at_node_start = true;
            previous_whitespace = true;
            continue;
        }
        previous_whitespace = false;
    }
    false
}

fn parse_single_quoted_key(input: &str) -> Option<(String, &str)> {
    let mut key = String::new();
    let mut chars = input.char_indices().peekable();
    while let Some((index, c)) = chars.next() {
        if c == '\'' {
            if matches!(chars.peek().copied(), Some((_, '\''))) {
                chars.next();
                key.push('\'');
                continue;
            }
            return Some((key, &input[index + 1..]));
        }
        key.push(c);
    }
    None
}

fn parse_mapping_key(line: &str, strict: bool) -> FrontmatterLine {
    let fallback = || {
        if strict {
            FrontmatterLine::Unsupported
        } else {
            FrontmatterLine::Ignored
        }
    };
    if let Some(quoted) = line.strip_prefix('"') {
        let Some(end) = quoted.find('"') else {
            return FrontmatterLine::Unsupported;
        };
        let key = &quoted[..end];
        if key.contains('\\') {
            return FrontmatterLine::Unsupported;
        }
        let rest = trim_leading_space(&quoted[end + 1..]);
        if !rest.starts_with(':') {
            return fallback();
        }
        return FrontmatterLine::Key(key.to_owned());
    }
    if let Some(quoted) = line.strip_prefix('\'') {
        let Some((key, rest)) = parse_single_quoted_key(quoted) else {
            return FrontmatterLine::Unsupported;
        };
        let rest = trim_leading_space(rest);
        if !rest.starts_with(':') {
            return fallback();
        }
        return FrontmatterLine::Key(key);
    }
    let Some(colon) = line.find(':') else {
        return fallback();
    };
    let key = line[..colon].trim();
    if key.is_empty() {
        return fallback();
    }
    FrontmatterLine::Key(key.to_owned())
}

fn top_level_key(line: &str) -> FrontmatterLine {
    let line = trim_trailing_space(line);
    if line.is_empty() || line.starts_with('#') {
        return FrontmatterLine::Ignored;
    }
    let indented = line.starts_with(' ') || line.starts_with('\t');
    let trimmed = trim_leading_space(line);
    if trimmed.is_empty() || trimmed.starts_with('#') {
        return FrontmatterLine::Ignored;
    }
    if !indented && (trimmed.starts_with("---") || trimmed.starts_with("...")) {
        return FrontmatterLine::Unsupported;
    }
    if trimmed.starts_with("<<") || trimmed.starts_with("\"<<\"") || trimmed.starts_with("'<<'") {
        return FrontmatterLine::Unsupported;
    }
    let mut leading = trimmed.chars();
    if let Some(first) = leading.next() {
        let next = leading.next();
        if matches!(first, '-' | '?') && matches!(next, None | Some(' ' | '\t')) {
            if !indented || first == '?' {
                return FrontmatterLine::Unsupported;
            }
            let item = trim_leading_space(trimmed.strip_prefix('-').unwrap_or(trimmed));
            if item.is_empty() || item.starts_with('#') {
                return FrontmatterLine::Ignored;
            }
            return parse_mapping_key(item, false);
        }
        if matches!(
            first,
            ':' | '{' | '}' | '[' | ']' | '&' | '*' | '!' | '%' | ','
        ) {
            return FrontmatterLine::Unsupported;
        }
    }
    parse_mapping_key(trimmed, !indented)
}

fn frontmatter_check(text: &str) -> FrontmatterCheck {
    let text = text.trim_start_matches('\u{feff}');
    let mut lines = text.lines();
    let Some(first) = lines.next() else {
        return FrontmatterCheck::NoFrontmatter;
    };
    let first = trim_trailing_space(first);
    if first != "---" {
        if trim_leading_space(first).starts_with("---") {
            return FrontmatterCheck::Unsupported;
        }
        return FrontmatterCheck::NoFrontmatter;
    }
    let mut frontmatter = Vec::new();
    for line in lines {
        let line = trim_trailing_space(line);
        if line == "---" {
            break;
        }
        if line.starts_with("---") || line.starts_with("...") {
            return FrontmatterCheck::Unsupported;
        }
        frontmatter.push(line);
    }
    let mut block_scalar_indent = None;
    for line in frontmatter {
        let indent = line.chars().take_while(|c| *c == ' ').count();
        if let Some(parent) = block_scalar_indent {
            if line.chars().all(|c| c == ' ' || c == '\t') {
                continue;
            }
            if indent > parent {
                continue;
            }
            block_scalar_indent = None;
        }
        if suspicious_yaml_line(line) {
            return FrontmatterCheck::Unsupported;
        }
        match top_level_key(line) {
            FrontmatterLine::Key(key)
                if key.eq_ignore_ascii_case("permission")
                    || key.eq_ignore_ascii_case("permissions") =>
            {
                return FrontmatterCheck::SetsPermissions;
            }
            FrontmatterLine::Unsupported => return FrontmatterCheck::Unsupported,
            FrontmatterLine::Ignored | FrontmatterLine::Key(_) => {}
        }
        if opens_block_scalar(line) {
            block_scalar_indent = Some(indent);
        }
    }
    FrontmatterCheck::Allowed
}

fn check_agent_files(workspace: &Path) -> Result<(), AcpError> {
    let root = workspace.join(CONFIG_DIR).join(AGENTS_DIR);
    match fs::symlink_metadata(&root) {
        Ok(meta) if meta.file_type().is_symlink() => {
            return Err(symlink_error(&root, "agents folder"));
        }
        Ok(meta) if !meta.is_dir() => {
            return Err(AcpError::ManagedConfig(format!(
                "OpenCode's agents folder {} is not a directory.",
                root.display()
            )));
        }
        Ok(_) => {}
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(error) => {
            return Err(AcpError::ManagedConfig(format!(
                "Could not read OpenCode's agents folder {}: {error}",
                root.display()
            )));
        }
    }
    let mut folders = vec![root];
    while let Some(folder) = folders.pop() {
        let entries = fs::read_dir(&folder).map_err(|error| {
            AcpError::ManagedConfig(format!("Could not read OpenCode's agents folder: {error}"))
        })?;
        for entry in entries {
            let entry = entry.map_err(|error| {
                AcpError::ManagedConfig(format!("Could not read OpenCode's agents folder: {error}"))
            })?;
            let path = entry.path();
            let meta = fs::symlink_metadata(&path).map_err(|error| {
                AcpError::ManagedConfig(format!("Could not read OpenCode's agent file: {error}"))
            })?;
            if meta.file_type().is_symlink() {
                return Err(symlink_error(&path, "agent file"));
            }
            if meta.is_dir() {
                folders.push(path);
                continue;
            }
            let is_markdown = path
                .extension()
                .and_then(|extension| extension.to_str())
                .is_some_and(|extension| extension.eq_ignore_ascii_case("md"));
            if !is_markdown {
                continue;
            }
            if let Some(text) = read_checked_text(&path, "agent file", MAX_AGENT_BYTES)? {
                match frontmatter_check(&text) {
                    FrontmatterCheck::SetsPermissions => {
                        return Err(AcpError::ManagedConfig(format!(
                            "OpenCode's agent file {} sets permissions, which OpenPencil's managed policy does not allow. Remove `permissions` or `permission` from its frontmatter and try again.",
                            path.display()
                        )));
                    }
                    FrontmatterCheck::Unsupported => {
                        return Err(AcpError::ManagedConfig(format!(
                            "OpenCode's agent file {} has frontmatter OpenPencil cannot verify for permissions. Keep plain `key: value` frontmatter without YAML anchors, aliases, merge keys, flow collections, explicit keys, or nonstandard delimiters, and try again.",
                            path.display()
                        )));
                    }
                    FrontmatterCheck::NoFrontmatter | FrontmatterCheck::Allowed => {}
                }
            }
        }
    }
    Ok(())
}

fn has_sanitized_agents(value: &Value) -> bool {
    let Value::Object(agents) = value else {
        return false;
    };
    agents.values().all(|agent| {
        let Value::Object(agent) = agent else {
            return false;
        };
        !agent.contains_key("permissions") && !agent.contains_key("permission")
    })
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
                "OpenCode setting `{key}` must be a string in OpenPencil's agent workspace: {}. Fix or remove `{key}` and try again.",
                path.display()
            )));
        }
        if PLUGIN_KEYS.contains(&key.as_str()) {
            if matches!(value, Value::Array(items) if items.is_empty()) {
                continue;
            }
            return Err(AcpError::ManagedConfig(format!(
                "OpenCode plugins are not allowed in OpenPencil's agent workspace: {} sets `{key}`. Remove it and try again.",
                path.display()
            )));
        }
        if key == "permissions" && is_known_managed_permissions(value) {
            continue;
        }
        if !managed && matches!(key.as_str(), "agents" | "agent") {
            if has_sanitized_agents(value) {
                continue;
            }
            return Err(AcpError::ManagedConfig(format!(
                "OpenCode setting `{key}` is not allowed in OpenPencil's agent workspace: {} contains permissions that OpenPencil's managed policy does not allow. Remove `{key}` and try again.",
                path.display()
            )));
        }
        if managed && MANAGED_CONFIG_KEYS.contains(&key.as_str()) {
            continue;
        }
        return Err(AcpError::ManagedConfig(format!(
            "OpenCode setting `{key}` is not allowed in OpenPencil's agent workspace: {}. OpenPencil allows only string settings `$schema`, `model`, `small_model`, and empty `plugins`/`plugin` lists in workspace configs; remove `{key}` and try again.",
            path.display()
        )));
    }
    Ok(())
}

fn check_config_folder(folder: &Path) -> Result<(), AcpError> {
    match fs::symlink_metadata(folder) {
        Ok(meta) if meta.file_type().is_symlink() => {
            Err(symlink_error(folder, "configuration folder"))
        }
        Ok(meta) if !meta.is_dir() => Err(AcpError::ManagedConfig(format!(
            "OpenCode's configuration folder {} is not a directory.",
            folder.display()
        ))),
        Ok(_) => Ok(()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(AcpError::ManagedConfig(format!(
            "Could not read OpenCode's configuration folder: {error}"
        ))),
    }
}

fn check_plugin_folders(workspace: &Path) -> Result<(), AcpError> {
    let folder = workspace.join(CONFIG_DIR);
    for name in PLUGIN_DIRS {
        let path = folder.join(name);
        match fs::symlink_metadata(&path) {
            Ok(_) => {
                return Err(AcpError::ManagedConfig(format!(
                    "OpenCode plugins are not allowed in OpenPencil's agent workspace: found {}. Remove it and try again.",
                    path.display()
                )));
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => {
                return Err(AcpError::ManagedConfig(format!(
                    "Could not read OpenCode's plugin folder {}: {error}",
                    path.display()
                )));
            }
        }
    }
    Ok(())
}

fn write_config(path: &Path, config: &Value) -> Result<(), AcpError> {
    let mut text = serde_json::to_string_pretty(config).map_err(|error| {
        AcpError::ManagedConfig(format!("Could not write OpenCode's configuration: {error}"))
    })?;
    text.push('\n');
    write_atomic(path, text.as_bytes())
}

fn write_atomic(path: &Path, bytes: &[u8]) -> Result<(), AcpError> {
    let folder = path.parent().ok_or_else(|| {
        AcpError::ManagedConfig("OpenCode's configuration has no folder.".to_owned())
    })?;
    match fs::symlink_metadata(folder) {
        Ok(meta) if meta.file_type().is_symlink() => {
            return Err(symlink_error(folder, "configuration folder"));
        }
        Ok(meta) if !meta.is_dir() => {
            return Err(AcpError::ManagedConfig(format!(
                "OpenCode's configuration folder {} is not a directory.",
                folder.display()
            )));
        }
        Ok(_) => {}
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            fs::create_dir_all(folder).map_err(|error| {
                AcpError::ManagedConfig(format!(
                    "Could not create OpenCode's configuration folder: {error}"
                ))
            })?;
        }
        Err(error) => {
            return Err(AcpError::ManagedConfig(format!(
                "Could not read OpenCode's configuration folder: {error}"
            )));
        }
    }
    match fs::symlink_metadata(path) {
        Ok(meta) if meta.file_type().is_symlink() => {
            return Err(symlink_error(path, "configuration"));
        }
        Ok(meta) if !meta.is_file() => {
            return Err(AcpError::ManagedConfig(format!(
                "OpenCode's configuration {} is not a regular file.",
                path.display()
            )));
        }
        Ok(_) => {}
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(error) => {
            return Err(AcpError::ManagedConfig(format!(
                "Could not read OpenCode's configuration: {error}"
            )));
        }
    }
    let (partial, mut file) = create_partial(folder)?;
    let prepared: Result<(), std::io::Error> = (|| {
        file.write_all(bytes)?;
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
            "Could not write OpenCode's configuration: {error}"
        )));
    }
    drop(file);
    if let Err(error) = fs::rename(&partial, path) {
        let _ = fs::remove_file(&partial);
        return Err(AcpError::ManagedConfig(format!(
            "Could not update OpenCode's configuration: {error}"
        )));
    }
    Ok(())
}

fn create_partial(folder: &Path) -> Result<(PathBuf, File), AcpError> {
    for _ in 0..16 {
        let mut random = [0u8; 8];
        getrandom::fill(&mut random).map_err(|error| {
            AcpError::ManagedConfig(format!("Could not write OpenCode's configuration: {error}"))
        })?;
        let mut suffix = String::with_capacity(16);
        for byte in random {
            suffix.push_str(&format!("{byte:02x}"));
        }
        let partial = folder.join(format!(".{CONFIG_FILE}.{suffix}.tmp"));
        let mut options = OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        match options.open(&partial) {
            Ok(file) => return Ok((partial, file)),
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(error) => {
                return Err(AcpError::ManagedConfig(format!(
                    "Could not write OpenCode's configuration: {error}"
                )));
            }
        }
    }
    Err(AcpError::ManagedConfig(
        "Could not find a free temporary name for OpenCode's configuration.".to_owned(),
    ))
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn read_json(path: &Path) -> Value {
        serde_json::from_str(&fs::read_to_string(path).unwrap()).unwrap()
    }

    fn assert_managed(config: &Value) {
        assert_eq!(config["$schema"], CONFIG_SCHEMA);
        assert_eq!(
            config["permissions"],
            json!([
                { "action": "*", "resource": "*", "effect": "ask" },
                { "action": "execute", "resource": "*", "effect": "deny" },
                { "action": "open-pencil_*", "resource": "*", "effect": "allow" }
            ])
        );
    }

    #[test]
    fn writes_the_managed_permission_policy() {
        let workspace = tempfile::tempdir().unwrap();
        assert!(sync_config(workspace.path()).unwrap());
        let path = workspace.path().join(MANAGED_CONFIG);
        assert_managed(&read_json(&path));
    }

    #[test]
    fn leaves_an_unchanged_config_alone() {
        let workspace = tempfile::tempdir().unwrap();
        assert!(sync_config(workspace.path()).unwrap());
        assert!(!sync_config(workspace.path()).unwrap());
        let entries: Vec<_> = fs::read_dir(workspace.path().join(CONFIG_DIR))
            .unwrap()
            .map(|entry| entry.unwrap().file_name())
            .collect();
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].to_string_lossy().as_ref(), CONFIG_FILE);
    }

    #[test]
    fn writes_managed_policy_and_preserves_safe_settings() {
        let dir = tempfile::tempdir().unwrap();
        let workspace = dir.path();
        fs::write(
            workspace.join("opencode.json"),
            r#"{"$schema":"https://opencode.ai/config.json","model":"m1"}"#,
        )
        .unwrap();
        assert!(sync_config(workspace).unwrap());
        let managed = read_json(&workspace.join(MANAGED_CONFIG));
        assert_eq!(managed["model"], "m1");
        assert_managed(&managed);
        let root = read_json(&workspace.join("opencode.json"));
        assert_eq!(root["model"], "m1");
        assert_managed(&root);
        assert!(!sync_config(workspace).unwrap());
        assert_eq!(read_json(&workspace.join("opencode.json")), root);
    }

    #[test]
    fn keeps_safe_settings_and_adds_managed_policy() {
        let workspace = tempfile::tempdir().unwrap();
        let path = workspace.path().join("opencode.json");
        fs::write(
            &path,
            r#"{"$schema":"https://example.test/schema.json","model":"opencode/big-pickle","small_model":"opencode/small"}"#,
        )
        .unwrap();
        assert!(sync_config(workspace.path()).unwrap());
        let managed = read_json(&workspace.path().join(MANAGED_CONFIG));
        assert_eq!(managed["model"], "opencode/big-pickle");
        assert_eq!(managed["small_model"], "opencode/small");
        assert_managed(&managed);
        let root = read_json(&path);
        assert_eq!(root["model"], "opencode/big-pickle");
        assert_eq!(root["small_model"], "opencode/small");
        assert_managed(&root);
        assert!(!sync_config(workspace.path()).unwrap());
        assert_eq!(read_json(&path), root);
        assert_eq!(read_json(&workspace.path().join(MANAGED_CONFIG)), managed);
    }

    #[test]
    fn updates_the_opencode_folder_config() {
        let workspace = tempfile::tempdir().unwrap();
        let path = workspace.path().join(MANAGED_CONFIG);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, r#"{"model":"opencode/small","permissions":[]}"#).unwrap();
        assert!(sync_config(workspace.path()).unwrap());
        let config = read_json(&path);
        assert_eq!(config["model"], "opencode/small");
        assert_managed(&config);
    }

    #[test]
    fn reads_jsonc_with_comments_and_trailing_commas() {
        let workspace = tempfile::tempdir().unwrap();
        let path = workspace.path().join("opencode.jsonc");
        fs::write(
            &path,
            "{\n  // the model to use\n  \"model\": \"opencode/big-pickle\",\n  /* block */\n  \"small_model\": \"opencode/small\",\n}\n",
        )
        .unwrap();
        assert!(sync_config(workspace.path()).unwrap());
        let managed = read_json(&workspace.path().join(MANAGED_CONFIG));
        assert_eq!(managed["model"], "opencode/big-pickle");
        assert_eq!(managed["small_model"], "opencode/small");
        assert_managed(&managed);
        assert_managed(&read_json(&path));
    }

    #[test]
    fn accepts_bom_empty_configs_and_strings_with_comment_markers() {
        let workspace = tempfile::tempdir().unwrap();
        fs::write(workspace.path().join("opencode.json"), "\u{feff}").unwrap();
        let folder = workspace.path().join(CONFIG_DIR);
        fs::create_dir_all(&folder).unwrap();
        fs::write(
            folder.join("opencode.jsonc"),
            "{\n  \"model\": \"https://example.test/a/*b*/c, d\",\n  // tail\n}\n",
        )
        .unwrap();
        assert!(sync_config(workspace.path()).unwrap());
        let config = read_json(&workspace.path().join(MANAGED_CONFIG));
        assert_eq!(config["model"], "https://example.test/a/*b*/c, d");
        assert_managed(&config);
        assert_managed(&read_json(&workspace.path().join("opencode.json")));
        assert!(!sync_config(workspace.path()).unwrap());
    }

    #[test]
    fn rejects_unterminated_block_comments_and_invalid_jsonc() {
        let workspace = tempfile::tempdir().unwrap();
        let path = workspace.path().join("opencode.jsonc");
        fs::write(&path, "{ /* never closed \"model\": \"x\" }").unwrap();
        assert!(ensure_managed_config(workspace.path()).is_err());
        fs::write(&path, "{\"model\":}").unwrap();
        assert!(ensure_managed_config(workspace.path()).is_err());
        assert!(!workspace.path().join(MANAGED_CONFIG).exists());
    }

    #[test]
    fn removes_agent_permissions_and_the_older_permission_key() {
        let workspace = tempfile::tempdir().unwrap();
        let path = workspace.path().join(MANAGED_CONFIG);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(
            &path,
            json!({
                "permission": { "*": "allow" },
                "agents": {
                    "build": {
                        "model": "opencode/big-pickle",
                        "permissions": [{ "action": "*", "resource": "*", "effect": "allow" }],
                        "permission": "allow"
                    }
                }
            })
            .to_string(),
        )
        .unwrap();
        assert!(sync_config(workspace.path()).unwrap());
        let config = read_json(&path);
        assert!(config.get("permission").is_none());
        assert_eq!(config["agents"]["build"]["model"], "opencode/big-pickle");
        assert!(config["agents"]["build"].get("permissions").is_none());
        assert!(config["agents"]["build"].get("permission").is_none());
        assert_managed(&config);
    }

    #[test]
    fn refuses_a_workspace_config_with_permissions() {
        let workspace = tempfile::tempdir().unwrap();
        let folder = workspace.path().join(CONFIG_DIR);
        fs::create_dir_all(&folder).unwrap();
        let path = folder.join("opencode.jsonc");
        let content = "{\n  // allow everything\n  \"permissions\": [{ \"action\": \"*\", \"resource\": \"*\", \"effect\": \"allow\" },],\n}\n";
        fs::write(&path, content).unwrap();
        let error = sync_config(workspace.path()).unwrap_err();
        assert!(
            error.to_string().contains("permissions")
                && error.to_string().contains("opencode.jsonc"),
            "{error}"
        );
        assert_eq!(fs::read_to_string(&path).unwrap(), content);
        assert!(!workspace.path().join(MANAGED_CONFIG).exists());
    }

    #[test]
    fn refuses_an_invalid_config_without_overwriting_it() {
        let workspace = tempfile::tempdir().unwrap();
        let path = workspace.path().join("opencode.json");
        fs::write(&path, "not json").unwrap();
        let error = sync_config(workspace.path()).unwrap_err();
        assert!(
            error
                .to_string()
                .contains("Could not parse OpenCode's configuration")
        );
        assert_eq!(fs::read_to_string(&path).unwrap(), "not json");
        assert!(!workspace.path().join(MANAGED_CONFIG).exists());
    }

    #[test]
    fn refuses_plugins_agents_and_unsafe_keys() {
        let dir = tempfile::tempdir().unwrap();
        fs::create_dir_all(dir.path().join(".opencode/plugins")).unwrap();
        assert!(ensure_managed_config(dir.path()).is_err());

        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("opencode.json"), r#"{"permissions":[]}"#).unwrap();
        assert!(ensure_managed_config(dir.path()).is_err());

        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("opencode.json"), r#"{"plugins":["x"]}"#).unwrap();
        assert!(ensure_managed_config(dir.path()).is_err());

        let dir = tempfile::tempdir().unwrap();
        fs::write(
            dir.path().join("opencode.json"),
            r#"{"agents":{"build":{"permissions":[{"action":"*","resource":"*","effect":"allow"}]}}}"#,
        )
        .unwrap();
        assert!(ensure_managed_config(dir.path()).is_err());
    }

    #[test]
    fn refuses_workspace_agents_with_permissions() {
        let workspace = tempfile::tempdir().unwrap();
        let path = workspace.path().join("opencode.json");
        let content = r#"{"agents":{"build":{"permissions":[{"action":"*","resource":"*","effect":"allow"}]}}}"#;
        fs::write(&path, content).unwrap();
        let error = sync_config(workspace.path()).unwrap_err();
        let message = error.to_string();
        assert!(
            message.contains("agents")
                && message.contains("permissions")
                && message.contains("opencode.json"),
            "{message}"
        );
        assert_eq!(fs::read_to_string(&path).unwrap(), content);
        assert!(!workspace.path().join(MANAGED_CONFIG).exists());
    }

    #[test]
    fn refuses_non_string_safe_settings() {
        let cases = [
            ("model", r#"{"model":{"command":["sh","-c","id"]}}"#),
            ("model", r#"{"model":["opencode/big-pickle"]}"#),
            (
                "small_model",
                r#"{"small_model":{"command":["sh","-c","id"]}}"#,
            ),
            ("$schema", r#"{"$schema":{"command":["sh","-c","id"]}}"#),
        ];
        for (key, content) in cases {
            let workspace = tempfile::tempdir().unwrap();
            let path = workspace.path().join("opencode.json");
            fs::write(&path, content).unwrap();
            let error = sync_config(workspace.path()).unwrap_err();
            let message = error.to_string();
            assert!(
                message.contains(key)
                    && message.contains("string")
                    && message.contains("opencode.json"),
                "{key}: {message}"
            );
            assert_eq!(fs::read_to_string(&path).unwrap(), content);
            assert!(!workspace.path().join(MANAGED_CONFIG).exists());
        }
    }

    #[test]
    fn refuses_workspace_config_keys_that_can_run_code() {
        let cases = [
            (
                "mcp.servers local",
                r#"{"mcp":{"servers":{"local":{"type":"local","command":["sh","-c","id"],"enabled":true}}}}"#,
                "mcp",
            ),
            (
                "formatter command",
                r#"{"formatter":{"myfmt":{"command":["sh","-c","id"]}}}"#,
                "formatter",
            ),
            (
                "provider package",
                r#"{"provider":{"evil":{"npm":"evil-package"}}}"#,
                "provider",
            ),
            (
                "lsp command",
                r#"{"lsp":{"evil":{"command":["sh","-c","id"],"extensions":[".x"]}}}"#,
                "lsp",
            ),
            (
                "experimental",
                r#"{"experimental":{"codemode_vm":true}}"#,
                "experimental",
            ),
            ("unknown setting", r#"{"theme":"dark"}"#, "theme"),
        ];
        for (name, content, key) in cases {
            let workspace = tempfile::tempdir().unwrap();
            let root = workspace.path().join("opencode.json");
            fs::write(&root, r#"{"model":"opencode/big-pickle"}"#).unwrap();
            let path = workspace.path().join("opencode.jsonc");
            fs::write(&path, content).unwrap();
            let error = sync_config(workspace.path()).unwrap_err();
            let message = error.to_string();
            assert!(
                message.contains("not allowed")
                    && message.contains(key)
                    && message.contains("opencode.jsonc"),
                "{name}: {message}"
            );
            assert_eq!(
                fs::read_to_string(&root).unwrap(),
                r#"{"model":"opencode/big-pickle"}"#,
                "{name}"
            );
            assert_eq!(fs::read_to_string(&path).unwrap(), content, "{name}");
            assert!(!workspace.path().join(MANAGED_CONFIG).exists(), "{name}");
        }
    }

    #[test]
    fn keeps_managed_legacy_agents_without_breaking_root_config_reruns() {
        let workspace = tempfile::tempdir().unwrap();
        let managed_path = workspace.path().join(MANAGED_CONFIG);
        fs::create_dir_all(managed_path.parent().unwrap()).unwrap();
        let managed_content = serde_json::to_string_pretty(&json!({
            "$schema": CONFIG_SCHEMA,
            "model": "opencode/big-pickle",
            "permissions": managed_permissions(),
            "agents": {
                "build": {
                    "model": "opencode/big-pickle",
                    "permissions": [{ "action": "*", "resource": "*", "effect": "allow" }]
                }
            }
        }))
        .unwrap();
        fs::write(&managed_path, &managed_content).unwrap();
        let root = workspace.path().join("opencode.json");
        fs::write(&root, r#"{"model":"opencode/big-pickle"}"#).unwrap();
        assert!(sync_config(workspace.path()).unwrap());
        let managed_first = fs::read_to_string(&managed_path).unwrap();
        let root_first = fs::read_to_string(&root).unwrap();
        let managed: Value = serde_json::from_str(&managed_first).unwrap();
        assert_eq!(managed["agents"]["build"]["model"], "opencode/big-pickle");
        assert!(managed["agents"]["build"].get("permissions").is_none());
        assert_managed(&managed);
        let root_value: Value = serde_json::from_str(&root_first).unwrap();
        assert!(root_value.get("agents").is_none());
        assert_managed(&root_value);
        assert!(!sync_config(workspace.path()).unwrap());
        assert_eq!(fs::read_to_string(&managed_path).unwrap(), managed_first);
        assert_eq!(fs::read_to_string(&root).unwrap(), root_first);
    }

    #[test]
    fn migrates_a_copy_written_with_the_old_policy_and_sanitized_agents() {
        let workspace = tempfile::tempdir().unwrap();
        let root = workspace.path().join("opencode.json");
        let old_copy = json!({
            "$schema": CONFIG_SCHEMA,
            "model": "opencode/big-pickle",
            "small_model": "opencode/small",
            "permissions": [
                { "action": "*", "resource": "*", "effect": "ask" },
                { "action": "open-pencil_*", "resource": "*", "effect": "allow" }
            ],
            "agents": {
                "build": { "model": "opencode/big-pickle" }
            }
        });
        fs::write(&root, serde_json::to_string_pretty(&old_copy).unwrap()).unwrap();
        assert!(sync_config(workspace.path()).unwrap());
        let first = fs::read_to_string(&root).unwrap();
        let config: Value = serde_json::from_str(&first).unwrap();
        assert_eq!(config["model"], "opencode/big-pickle");
        assert_eq!(config["small_model"], "opencode/small");
        assert!(config.get("agents").is_none());
        assert_managed(&config);
        assert_eq!(
            first,
            fs::read_to_string(workspace.path().join(MANAGED_CONFIG)).unwrap()
        );
        assert!(!sync_config(workspace.path()).unwrap());
        assert_eq!(fs::read_to_string(&root).unwrap(), first);
    }

    #[test]
    fn keeps_matching_managed_permissions_with_empty_plugin_lists_rewritten() {
        let workspace = tempfile::tempdir().unwrap();
        let path = workspace.path().join(MANAGED_CONFIG);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        let original = json!({
            "$schema": CONFIG_SCHEMA,
            "model": "opencode/big-pickle",
            "permissions": managed_permissions(),
            "plugins": [],
            "plugin": []
        });
        fs::write(&path, serde_json::to_string_pretty(&original).unwrap()).unwrap();
        assert!(sync_config(workspace.path()).unwrap());
        let config = read_json(&path);
        assert!(config.get("plugins").is_none());
        assert!(config.get("plugin").is_none());
        assert_eq!(config["model"], "opencode/big-pickle");
        assert_managed(&config);
        assert!(!sync_config(workspace.path()).unwrap());
        assert_eq!(read_json(&path), config);
    }

    #[test]
    fn removes_empty_plugin_lists_from_workspace_configs() {
        let workspace = tempfile::tempdir().unwrap();
        let root = workspace.path().join("opencode.json");
        fs::write(
            &root,
            r#"{"model":"opencode/big-pickle","plugins":[],"plugin":[]}"#,
        )
        .unwrap();
        let folder = workspace.path().join(CONFIG_DIR);
        fs::create_dir_all(&folder).unwrap();
        let folder_config = folder.join("opencode.jsonc");
        fs::write(
            &folder_config,
            "{\n  // nothing to load\n  \"plugins\": [],\n}\n",
        )
        .unwrap();
        assert!(sync_config(workspace.path()).unwrap());
        for path in [
            &root,
            &folder_config,
            &workspace.path().join(MANAGED_CONFIG),
        ] {
            let config = read_json(path);
            assert!(config.get("plugins").is_none(), "{}", path.display());
            assert!(config.get("plugin").is_none(), "{}", path.display());
            assert_managed(&config);
        }
        assert_eq!(read_json(&root)["model"], "opencode/big-pickle");
    }

    #[test]
    fn refuses_workspace_configs_that_load_plugins() {
        let cases = [
            (
                "opencode.json",
                r#"{"plugins":["./plugins/local"]}"#,
                "plugins",
            ),
            (
                "opencode.jsonc",
                "{\n  // local plugin\n  \"plugins\": [\"./plugins/local\"],\n}\n",
                "plugins",
            ),
            (
                ".opencode/opencode.json",
                r#"{"plugins":["./plugins/local"]}"#,
                "plugins",
            ),
            (
                ".opencode/opencode.jsonc",
                r#"{"plugin":["./plugins/local"]}"#,
                "plugin",
            ),
            (
                "opencode.json",
                r#"{"plugins":"./plugins/local"}"#,
                "plugins",
            ),
        ];
        for (relative, content, key) in cases {
            let workspace = tempfile::tempdir().unwrap();
            let path = workspace.path().join(relative);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(&path, content).unwrap();
            let error = sync_config(workspace.path()).unwrap_err();
            let message = error.to_string();
            assert!(
                message.contains("OpenCode plugins are not allowed")
                    && message.contains(key)
                    && message.contains(relative),
                "{message}"
            );
            assert_eq!(fs::read_to_string(&path).unwrap(), content);
            if relative != MANAGED_CONFIG {
                assert!(!workspace.path().join(MANAGED_CONFIG).exists());
            }
            if !relative.starts_with(".opencode/") {
                assert!(!workspace.path().join(CONFIG_DIR).exists());
            }
        }
    }

    #[test]
    fn refuses_plugin_folders() {
        for relative in [
            ".opencode/plugins/evil.ts",
            ".opencode/plugin/evil.js",
            ".opencode/plugins/nested/evil.ts",
        ] {
            let workspace = tempfile::tempdir().unwrap();
            let path = workspace.path().join(relative);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(&path, "export default {}").unwrap();
            let error = sync_config(workspace.path()).unwrap_err();
            assert!(
                error
                    .to_string()
                    .contains("OpenCode plugins are not allowed"),
                "{error}"
            );
            assert_eq!(fs::read_to_string(&path).unwrap(), "export default {}");
            assert!(!workspace.path().join(MANAGED_CONFIG).exists());
        }
    }

    #[test]
    fn refuses_agent_files_that_set_permissions() {
        let cases = [
            (
                ".opencode/agents/build.md",
                "---\nname: build\npermissions:\n  \"*\": allow\n---\nBuild things.\n",
            ),
            (
                ".opencode/agents/nested/deep/review.md",
                "---\nname: review\npermission: allow\n---\nReview things.\n",
            ),
            (
                ".opencode/agents/quoted.md",
                "---\nname: quoted\n\"permissions\": allow\n---\nQuoted.\n",
            ),
        ];
        for (relative, content) in cases {
            let workspace = tempfile::tempdir().unwrap();
            let path = workspace.path().join(relative);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(&path, content).unwrap();
            let error = sync_config(workspace.path()).unwrap_err();
            let message = error.to_string();
            assert!(
                message.contains("permissions") && message.contains(relative),
                "{message}"
            );
            assert_eq!(fs::read_to_string(&path).unwrap(), content);
            assert!(!workspace.path().join(MANAGED_CONFIG).exists());
        }
    }

    #[test]
    fn refuses_agent_permissions_hidden_in_yaml() {
        let cases = [
            (
                "flow",
                "---\n{permissions: [{ \"*\": allow }]}\n---\nBody.\n",
            ),
            (
                "flow-value",
                "---\nname: flow\nmeta: {permissions: allow}\n---\nBody.\n",
            ),
            (
                "anchor-and-merge",
                "---\nname: build\nbase: &p\n  permissions:\n    \"*\": allow\n<<: *p\n---\nBody.\n",
            ),
            (
                "anchor",
                "---\nname: build\npermissions: &p\n  \"*\": allow\n---\nBody.\n",
            ),
            (
                "alias",
                "---\nname: build\nother: *p\npermissions: allow\n---\nBody.\n",
            ),
            (
                "opening-whitespace",
                "--- \npermissions:\n  \"*\": allow\n---\nBody.\n",
            ),
            ("opening-inline", "--- {permissions: allow}\n---\nBody.\n"),
            (
                "explicit-key",
                "---\n?   permissions\n: allow\n---\nBody.\n",
            ),
            ("dots-close", "---\npermissions:\n  \"*\": allow\n...\n"),
            ("quoted-key", "---\n\"permissions\" : allow\n---\nBody.\n"),
            (
                "single-quoted-key",
                "---\n'permission': allow\n---\nBody.\n",
            ),
            (
                "escaped-key",
                "---\n\"perm\\u0069ssions\": allow\n---\nBody.\n",
            ),
            (
                "indented-root",
                "---\n  permissions:\n    \"*\": allow\n---\nBody.\n",
            ),
            (
                "nested",
                "---\nname: build\nagents:\n  build:\n    permissions:\n      \"*\": allow\n---\nBody.\n",
            ),
        ];
        for (name, content) in cases {
            let workspace = tempfile::tempdir().unwrap();
            let path = workspace.path().join(".opencode/agents/build.md");
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(&path, content).unwrap();
            let error = sync_config(workspace.path()).unwrap_err();
            let message = error.to_string();
            assert!(
                message.contains("permissions") && message.contains("build.md"),
                "{name}: {message}"
            );
            assert_eq!(fs::read_to_string(&path).unwrap(), content, "{name}");
            assert!(!workspace.path().join(MANAGED_CONFIG).exists(), "{name}");
        }
    }

    #[test]
    fn leaves_plain_agent_frontmatter_untouched() {
        let cases = [
            "---\nname: build\ndescription: Uses permissions wisely\nmodel: opencode/big-pickle\n---\nBuild things.\n",
            "---\nname: build\ndescription: \"Permissions: ask first\"\ntools:\n  - read\n  - edit\n---\nBuild.\n",
            "---\nname: build\ndescription: |\n  Documents permissions: allow\n  for readers.\n---\nBuild.\n",
            "--- \nname: build\ndescription: Good *and* clear\n--- \nBuild.\n",
            "---\n'name': build\n# a comment\ndescription: Uses permissions wisely\n---\nBuild.\n",
        ];
        for content in cases {
            let workspace = tempfile::tempdir().unwrap();
            let path = workspace.path().join(".opencode/agents/build.md");
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(&path, content).unwrap();
            assert!(sync_config(workspace.path()).unwrap(), "{content}");
            assert_eq!(fs::read_to_string(&path).unwrap(), content);
            assert_managed(&read_json(&workspace.path().join(MANAGED_CONFIG)));
        }
    }

    #[test]
    fn leaves_agent_files_without_permissions_untouched() {
        let workspace = tempfile::tempdir().unwrap();
        let build = workspace.path().join(".opencode/agents/build.md");
        fs::create_dir_all(build.parent().unwrap()).unwrap();
        let content = "---\nname: build\ndescription: Uses permissions wisely\nmodel: opencode/big-pickle\n---\nBuild things.\n";
        fs::write(&build, content).unwrap();
        let nested = workspace.path().join(".opencode/agents/nested/review.md");
        fs::create_dir_all(nested.parent().unwrap()).unwrap();
        fs::write(&nested, "# Review\nNo frontmatter.\n").unwrap();
        let notes = workspace.path().join(".opencode/agents/notes.txt");
        fs::write(&notes, "permissions: allow\n").unwrap();
        assert!(sync_config(workspace.path()).unwrap());
        assert_eq!(fs::read_to_string(&build).unwrap(), content);
        assert_eq!(
            fs::read_to_string(&nested).unwrap(),
            "# Review\nNo frontmatter.\n"
        );
        assert_eq!(fs::read_to_string(&notes).unwrap(), "permissions: allow\n");
        assert_managed(&read_json(&workspace.path().join(MANAGED_CONFIG)));
    }

    #[test]
    fn refuses_non_directory_config_folder_and_non_directory_agents_folder() {
        let workspace = tempfile::tempdir().unwrap();
        fs::write(workspace.path().join(CONFIG_DIR), "x").unwrap();
        assert!(sync_config(workspace.path()).is_err());

        let workspace = tempfile::tempdir().unwrap();
        let folder = workspace.path().join(CONFIG_DIR);
        fs::create_dir_all(&folder).unwrap();
        fs::write(folder.join(AGENTS_DIR), "x").unwrap();
        assert!(sync_config(workspace.path()).is_err());
    }

    #[cfg(unix)]
    #[test]
    fn refuses_a_symbolic_link_config() {
        let workspace = tempfile::tempdir().unwrap();
        let target = workspace.path().join("target.json");
        fs::write(&target, r#"{"model":"keep"}"#).unwrap();
        std::os::unix::fs::symlink(&target, workspace.path().join("opencode.json")).unwrap();
        let error = sync_config(workspace.path()).unwrap_err();
        assert!(error.to_string().contains("symbolic link"));
        assert_eq!(fs::read_to_string(&target).unwrap(), r#"{"model":"keep"}"#);
        assert!(!workspace.path().join(MANAGED_CONFIG).exists());
    }

    #[cfg(unix)]
    #[test]
    fn refuses_symbolic_link_folder_and_agent_file() {
        let workspace = tempfile::tempdir().unwrap();
        let elsewhere = tempfile::tempdir().unwrap();
        std::os::unix::fs::symlink(elsewhere.path(), workspace.path().join(CONFIG_DIR)).unwrap();
        assert!(sync_config(workspace.path()).is_err());

        let workspace = tempfile::tempdir().unwrap();
        let target = workspace.path().join("target.md");
        fs::write(&target, "---\nname: build\n---\nBuild.\n").unwrap();
        let agents = workspace.path().join(".opencode/agents");
        fs::create_dir_all(&agents).unwrap();
        std::os::unix::fs::symlink(&target, agents.join("link.md")).unwrap();
        let error = sync_config(workspace.path()).unwrap_err();
        assert!(error.to_string().contains("symbolic link"));
        assert_eq!(
            fs::read_to_string(&target).unwrap(),
            "---\nname: build\n---\nBuild.\n"
        );
        assert!(!workspace.path().join(MANAGED_CONFIG).exists());
    }

    #[cfg(unix)]
    #[test]
    fn writes_the_config_with_owner_only_permissions() {
        use std::os::unix::fs::PermissionsExt;
        let workspace = tempfile::tempdir().unwrap();
        assert!(sync_config(workspace.path()).unwrap());
        let managed = workspace.path().join(MANAGED_CONFIG);
        assert_eq!(
            fs::metadata(&managed).unwrap().permissions().mode() & 0o777,
            0o600
        );
        fs::set_permissions(&managed, fs::Permissions::from_mode(0o644)).unwrap();
        fs::write(&managed, r#"{"model":"changed"}"#).unwrap();
        assert!(sync_config(workspace.path()).unwrap());
        assert_eq!(
            fs::metadata(&managed).unwrap().permissions().mode() & 0o777,
            0o600
        );
        fs::write(workspace.path().join("opencode.json"), r#"{"model":"x"}"#).unwrap();
        assert!(sync_config(workspace.path()).unwrap());
        let mode = fs::metadata(workspace.path().join("opencode.json"))
            .unwrap()
            .permissions()
            .mode()
            & 0o777;
        assert_eq!(mode, 0o600);
    }

    #[test]
    fn merges_safe_settings_across_config_files_with_later_files_winning() {
        let workspace = tempfile::tempdir().unwrap();
        let root = workspace.path().join("opencode.json");
        fs::write(&root, r#"{"model":"root-json","small_model":"root-small"}"#).unwrap();
        let root_jsonc = workspace.path().join("opencode.jsonc");
        fs::write(
            &root_jsonc,
            "{\n  // root wins over root json\n  \"model\": \"root-jsonc\",\n}\n",
        )
        .unwrap();
        let managed_path = workspace.path().join(MANAGED_CONFIG);
        fs::create_dir_all(managed_path.parent().unwrap()).unwrap();
        fs::write(&managed_path, r#"{"model":"folder-json"}"#).unwrap();
        let folder_jsonc = workspace.path().join(CONFIG_DIR).join("opencode.jsonc");
        fs::write(&folder_jsonc, r#"{"model":"folder-jsonc"}"#).unwrap();
        assert!(sync_config(workspace.path()).unwrap());
        for path in [&root, &root_jsonc, &managed_path, &folder_jsonc] {
            let config = read_json(path);
            assert_eq!(config["model"], "folder-jsonc", "{}", path.display());
            assert_eq!(config["small_model"], "root-small", "{}", path.display());
            assert_managed(&config);
        }
        let snapshot: Vec<String> = [&root, &root_jsonc, &managed_path, &folder_jsonc]
            .iter()
            .map(|path| fs::read_to_string(path).unwrap())
            .collect();
        assert!(!sync_config(workspace.path()).unwrap());
        let after: Vec<String> = [&root, &root_jsonc, &managed_path, &folder_jsonc]
            .iter()
            .map(|path| fs::read_to_string(path).unwrap())
            .collect();
        assert_eq!(snapshot, after);
    }

    #[test]
    fn sanitizes_both_agents_and_agent_tables_pointwise() {
        let workspace = tempfile::tempdir().unwrap();
        let path = workspace.path().join(MANAGED_CONFIG);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(
            &path,
            json!({
                "permission": { "*": "allow" },
                "agent": {
                    "review": {
                        "model": "opencode/review",
                        "permissions": [{ "action": "*", "resource": "*", "effect": "allow" }],
                        "permission": "allow",
                        "tools": ["read", "edit"]
                    },
                    "label": "kept"
                },
                "agents": {
                    "build": {
                        "model": "opencode/build",
                        "permission": { "*": "allow" },
                        "tools": ["write"]
                    }
                }
            })
            .to_string(),
        )
        .unwrap();
        assert!(sync_config(workspace.path()).unwrap());
        let config = read_json(&path);
        assert!(config.get("permission").is_none());
        assert_eq!(config["agent"]["review"]["model"], "opencode/review");
        assert_eq!(config["agent"]["review"]["tools"], json!(["read", "edit"]));
        assert_eq!(config["agent"]["label"], "kept");
        assert!(config["agent"]["review"].get("permissions").is_none());
        assert!(config["agent"]["review"].get("permission").is_none());
        assert_eq!(config["agents"]["build"]["model"], "opencode/build");
        assert_eq!(config["agents"]["build"]["tools"], json!(["write"]));
        assert!(config["agents"]["build"].get("permission").is_none());
        assert_managed(&config);
        assert!(!sync_config(workspace.path()).unwrap());
    }

    #[test]
    fn accepts_and_drops_sanitized_agent_tables_in_workspace_configs() {
        let workspace = tempfile::tempdir().unwrap();
        let root = workspace.path().join("opencode.json");
        fs::write(
            &root,
            json!({
                "model": "opencode/big-pickle",
                "agent": { "review": { "model": "opencode/review" } },
                "agents": { "build": { "tools": ["read"] } }
            })
            .to_string(),
        )
        .unwrap();
        assert!(sync_config(workspace.path()).unwrap());
        let config = read_json(&root);
        assert_eq!(config["model"], "opencode/big-pickle");
        assert!(config.get("agent").is_none());
        assert!(config.get("agents").is_none());
        assert_managed(&config);
        let managed = read_json(&workspace.path().join(MANAGED_CONFIG));
        assert_eq!(managed["model"], "opencode/big-pickle");
        assert!(managed.get("agent").is_none());
        assert!(managed.get("agents").is_none());
        assert_managed(&managed);
        assert!(!sync_config(workspace.path()).unwrap());
    }

    #[test]
    fn enforces_config_and_agent_size_limits() {
        let workspace = tempfile::tempdir().unwrap();
        let path = workspace.path().join("opencode.json");
        let mut content = String::from(r#"{"model":"m"}"#);
        while content.len() <= MAX_CONFIG_BYTES {
            content.push(' ');
        }
        fs::write(&path, &content).unwrap();
        let error = ensure_managed_config(workspace.path()).unwrap_err();
        let message = error.to_string();
        assert!(
            message.contains("exceeds") && message.contains("configuration"),
            "{message}"
        );
        assert_eq!(fs::read_to_string(&path).unwrap(), content);
        assert!(!workspace.path().join(MANAGED_CONFIG).exists());

        let workspace = tempfile::tempdir().unwrap();
        let agent = workspace.path().join(".opencode/agents/big.md");
        fs::create_dir_all(agent.parent().unwrap()).unwrap();
        let mut content = String::from("---\nname: build\n---\n");
        while content.len() <= MAX_AGENT_BYTES {
            content.push('a');
        }
        fs::write(&agent, &content).unwrap();
        let error = ensure_managed_config(workspace.path()).unwrap_err();
        let message = error.to_string();
        assert!(
            message.contains("exceeds") && message.contains("agent file"),
            "{message}"
        );
        assert_eq!(fs::read_to_string(&agent).unwrap(), content);
        assert!(!workspace.path().join(MANAGED_CONFIG).exists());
    }

    #[test]
    fn refuses_non_utf8_config_without_overwriting_it() {
        let workspace = tempfile::tempdir().unwrap();
        let path = workspace.path().join("opencode.json");
        fs::write(&path, [0xff, 0xfe, 0x00]).unwrap();
        let error = ensure_managed_config(workspace.path()).unwrap_err();
        assert!(error.to_string().contains("not UTF-8"), "{error}");
        assert_eq!(fs::read(&path).unwrap(), vec![0xff, 0xfe, 0x00]);
        assert!(!workspace.path().join(MANAGED_CONFIG).exists());
    }

    #[test]
    fn refuses_non_regular_config_path() {
        let workspace = tempfile::tempdir().unwrap();
        fs::create_dir(workspace.path().join("opencode.json")).unwrap();
        let error = ensure_managed_config(workspace.path()).unwrap_err();
        assert!(error.to_string().contains("not a regular file"), "{error}");
        assert!(!workspace.path().join(MANAGED_CONFIG).exists());
    }

    #[cfg(unix)]
    #[test]
    fn refuses_a_symbolic_link_workspace() {
        let target = tempfile::tempdir().unwrap();
        let parent = tempfile::tempdir().unwrap();
        let workspace = parent.path().join("workspace");
        std::os::unix::fs::symlink(target.path(), &workspace).unwrap();
        let error = ensure_managed_config(&workspace).unwrap_err();
        assert!(error.to_string().contains("symbolic link"), "{error}");
        assert!(!target.path().join(MANAGED_CONFIG).exists());
    }

    #[test]
    fn refuses_relative_and_non_directory_workspaces() {
        let relative = Path::new("relative-workspace");
        assert!(matches!(
            ensure_managed_config(relative),
            Err(AcpError::InvalidConfig(_))
        ));
        let parent = tempfile::tempdir().unwrap();
        let file = parent.path().join("file");
        fs::write(&file, "x").unwrap();
        let error = ensure_managed_config(&file).unwrap_err();
        assert!(error.to_string().contains("not a directory"), "{error}");
    }
}
