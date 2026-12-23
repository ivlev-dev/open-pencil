//! Local library commands backed by `open-pencil-store`.

use std::fs::File;
use std::io::{BufReader, Read, Write};
use std::path::Path;

use open_pencil_io::read_document;
use open_pencil_store::{
    BundleLimits, Catalog, CatalogQuery, Design, DesignId, DesignKind, MAX_THUMBNAIL_DIMENSION,
    Project, ProjectId, Store, StoreError,
};
use serde::Serialize;
use serde_json::{Value, json};

use crate::cli::{
    BundleAction, BundleArgs, DocumentsArgs, RecentArgs, SettingsAction, SettingsArgs,
    ThumbnailsAction, ThumbnailsArgs,
};
use crate::commands::{print_json, write_output_bytes};
use crate::error::CliError;

const SETTING_THEME: &str = "ui.theme";
const SETTING_SELECTED_PROJECT: &str = "ui.last_project";
const SETTING_LAST_DESIGN: &str = "ui.last_opened_design";
const DEFAULT_THEME: &str = "system";

#[derive(Debug, Serialize)]
struct ProjectEntry {
    id: String,
    name: String,
    created_at: u64,
    updated_at: u64,
    document_count: usize,
}

#[derive(Debug, Serialize)]
struct DocumentEntry {
    id: String,
    name: String,
    project_id: String,
    project: String,
    kind: &'static str,
    size: u64,
    created_at: u64,
    updated_at: u64,
}

#[derive(Debug, Serialize)]
struct RecentEntry {
    id: String,
    name: String,
    project_id: String,
    project: String,
    kind: &'static str,
    size: u64,
    updated_at: u64,
    last_opened_at: Option<u64>,
}

#[derive(Debug, Serialize)]
struct ThumbnailGenerated {
    design_id: String,
    name: String,
    thumbnail: Option<String>,
}

#[derive(Debug, Serialize)]
struct ThumbnailSkipped {
    design_id: String,
    name: String,
}

#[derive(Debug, Serialize)]
struct DocumentsPayload {
    data_dir: String,
    projects: Vec<ProjectEntry>,
    documents: Vec<DocumentEntry>,
}

fn open_store(data_dir: Option<&Path>) -> Result<Store, CliError> {
    match data_dir {
        Some(dir) => Ok(Store::open(dir)?),
        None => Ok(Store::open_default()?),
    }
}

fn kind_name(kind: DesignKind) -> &'static str {
    match kind {
        DesignKind::Design => "design",
        DesignKind::Board => "board",
        DesignKind::Slides => "slides",
    }
}

fn resolve_project(catalog: &Catalog, spec: &str) -> Result<Project, CliError> {
    let trimmed = spec.trim();
    if trimmed.is_empty() {
        return Err(CliError::Usage(String::from("--project must not be empty")));
    }
    if let Ok(id) = trimmed.parse::<ProjectId>() {
        return catalog
            .get_project(id)?
            .ok_or_else(|| CliError::Message(format!("project not found: {spec}")));
    }
    let projects = catalog.list_projects()?;
    if let Some(project) = projects.iter().find(|project| project.name == trimmed) {
        return Ok(project.clone());
    }
    let matches: Vec<&Project> = projects
        .iter()
        .filter(|project| project.name.eq_ignore_ascii_case(trimmed))
        .collect();
    match matches.as_slice() {
        [project] => Ok((*project).clone()),
        [] => Err(CliError::Message(format!("project not found: {spec}"))),
        _ => Err(CliError::Usage(format!(
            "project name is ambiguous: {spec}; use the project id"
        ))),
    }
}

fn project_names(catalog: &Catalog) -> Result<Vec<(ProjectId, String)>, CliError> {
    Ok(catalog
        .list_projects()?
        .into_iter()
        .map(|project| (project.id, project.name))
        .collect())
}

fn project_name(names: &[(ProjectId, String)], id: ProjectId) -> String {
    names
        .iter()
        .find(|(candidate, _)| *candidate == id)
        .map(|(_, name)| name.clone())
        .unwrap_or_else(|| id.to_string())
}

fn resolve_design(catalog: &Catalog, spec: &str) -> Result<Design, CliError> {
    let trimmed = spec.trim();
    if trimmed.is_empty() {
        return Err(CliError::Usage(String::from("--design must not be empty")));
    }
    if let Ok(id) = trimmed.parse::<DesignId>() {
        return catalog
            .get_design(id)?
            .ok_or_else(|| CliError::Message(format!("design not found: {spec}")));
    }
    let designs = catalog.query_designs(&CatalogQuery::default())?;
    if let Some(design) = designs.iter().find(|design| design.name == trimmed) {
        return Ok(design.clone());
    }
    let matches: Vec<&Design> = designs
        .iter()
        .filter(|design| design.name.eq_ignore_ascii_case(trimmed))
        .collect();
    match matches.as_slice() {
        [design] => Ok((*design).clone()),
        [] => Err(CliError::Message(format!("design not found: {spec}"))),
        _ => Err(CliError::Usage(format!(
            "design name is ambiguous: {spec}; use the design id"
        ))),
    }
}

/// Runs `recent`.
pub fn recent(args: &RecentArgs) -> Result<(), CliError> {
    let store = open_store(args.data_dir.as_deref())?;
    let catalog = store.catalog();
    let names = project_names(catalog)?;
    let designs = store.list_recent(args.limit)?;
    let entries: Vec<RecentEntry> = designs
        .iter()
        .map(|design| RecentEntry {
            id: design.id.to_string(),
            name: design.name.clone(),
            project_id: design.project_id.to_string(),
            project: project_name(&names, design.project_id),
            kind: kind_name(design.kind),
            size: design.size,
            updated_at: design.updated_at,
            last_opened_at: design.last_opened_at,
        })
        .collect();
    if args.json {
        let payload = json!({
            "data_dir": store.files().root().display().to_string(),
            "recent": entries,
        });
        return print_json(&payload);
    }
    let stdout = std::io::stdout();
    let mut out = stdout.lock();
    writeln!(out, "Recent:").map_err(|error| CliError::io("write stdout", &error))?;
    if entries.is_empty() {
        writeln!(out, "  (none)").map_err(|error| CliError::io("write stdout", &error))?;
    } else {
        for entry in &entries {
            writeln!(
                out,
                "  {}\t{}\tproject={}\tkind={}\tupdated={}",
                entry.id, entry.name, entry.project, entry.kind, entry.updated_at
            )
            .map_err(|error| CliError::io("write stdout", &error))?;
        }
    }
    Ok(())
}

/// Runs `bundle`.
pub fn bundle(args: &BundleArgs) -> Result<(), CliError> {
    let store = open_store(args.data_dir.as_deref())?;
    match &args.action {
        BundleAction::Export { project, output } => {
            if output == "-" && args.json {
                return Err(CliError::Usage(String::from(
                    "--json cannot be combined with --output '-'",
                )));
            }
            let selected = resolve_project(store.catalog(), project)?;
            let designs = store.catalog().list_designs(selected.id)?;
            let bytes = store.export_project_bundle(selected.id)?;
            write_output_bytes(output, &bytes)?;
            if args.json {
                let payload = json!({
                    "data_dir": store.files().root().display().to_string(),
                    "output": output,
                    "project_id": selected.id.to_string(),
                    "project": selected.name,
                    "designs": designs.len(),
                    "bytes": bytes.len(),
                });
                print_json(&payload)?;
            }
            Ok(())
        }
        BundleAction::Import { input } => {
            let bytes = read_bundle_input(input)?;
            let report = store.import_project_bundle(&bytes)?;
            let designs: Vec<Value> = report
                .designs
                .iter()
                .map(|design| {
                    json!({
                        "id": design.id.to_string(),
                        "name": design.name,
                        "kind": kind_name(design.kind),
                    })
                })
                .collect();
            if args.json {
                let payload = json!({
                    "data_dir": store.files().root().display().to_string(),
                    "project_id": report.project.id.to_string(),
                    "project": report.project.name,
                    "designs": designs,
                    "remapped_project": report.remapped_project,
                    "remapped_designs": report.remapped_designs,
                });
                return print_json(&payload);
            }
            print_line(&format!(
                "imported {} ({}) with {} designs",
                report.project.name,
                report.project.id,
                report.designs.len()
            ))
        }
    }
}

fn read_bundle_input(input: &str) -> Result<Vec<u8>, CliError> {
    let limit = BundleLimits::default().max_bundle_bytes;
    let read_limit = limit.saturating_add(1);
    let mut bytes = Vec::new();
    if input == "-" {
        let stdin = std::io::stdin();
        let mut reader = stdin.lock().take(read_limit);
        reader
            .read_to_end(&mut bytes)
            .map_err(|error| CliError::io("read stdin", &error))?;
    } else {
        let file = File::open(input).map_err(|error| CliError::io("open bundle", &error))?;
        let mut reader = BufReader::new(file).take(read_limit);
        reader
            .read_to_end(&mut bytes)
            .map_err(|error| CliError::io("read bundle", &error))?;
    }
    let actual = u64::try_from(bytes.len()).unwrap_or(u64::MAX);
    if actual > limit {
        return Err(CliError::Message(format!(
            "bundle exceeds the limit of {limit} bytes"
        )));
    }
    Ok(bytes)
}

/// Runs `thumbnails`.
pub fn thumbnails(args: &ThumbnailsArgs) -> Result<(), CliError> {
    let store = open_store(args.data_dir.as_deref())?;
    match &args.action {
        ThumbnailsAction::Generate {
            project,
            design,
            size,
        } => {
            if *size == 0 || *size > MAX_THUMBNAIL_DIMENSION {
                return Err(CliError::Usage(format!(
                    "--size must be between 1 and {MAX_THUMBNAIL_DIMENSION}"
                )));
            }
            let catalog = store.catalog();
            let project_filter = match project {
                Some(spec) => Some(resolve_project(catalog, spec)?.id),
                None => None,
            };
            let mut designs = catalog.query_designs(&CatalogQuery {
                project_id: project_filter,
                ..CatalogQuery::default()
            })?;
            if let Some(spec) = design {
                let selected = resolve_design(catalog, spec)?;
                if let Some(project_id) = project_filter
                    && selected.project_id != project_id
                {
                    return Err(CliError::Message(format!(
                        "design not found in project: {spec}"
                    )));
                }
                designs.retain(|candidate| candidate.id == selected.id);
            }
            let mut generated = Vec::new();
            let mut skipped = Vec::new();
            for entry in designs {
                let bytes = match store.load_document(entry.id) {
                    Ok(bytes) => bytes,
                    Err(StoreError::DocumentNotFound(_)) => {
                        skipped.push(ThumbnailSkipped {
                            design_id: entry.id.to_string(),
                            name: entry.name.clone(),
                        });
                        continue;
                    }
                    Err(error) => return Err(CliError::Store(error)),
                };
                let document = read_document(&bytes).map_err(|error| {
                    CliError::Message(format!(
                        "thumbnail generation failed for {}: {error}",
                        entry.name
                    ))
                })?;
                let updated = store
                    .regenerate_thumbnail(entry.id, &document, *size)
                    .map_err(|error| {
                        CliError::Message(format!(
                            "thumbnail generation failed for {}: {error}",
                            entry.name
                        ))
                    })?;
                generated.push(ThumbnailGenerated {
                    design_id: updated.id.to_string(),
                    name: updated.name,
                    thumbnail: updated.thumbnail,
                });
            }
            if args.json {
                let payload = json!({
                    "data_dir": store.files().root().display().to_string(),
                    "generated": generated,
                    "skipped": skipped,
                });
                return print_json(&payload);
            }
            let stdout = std::io::stdout();
            let mut out = stdout.lock();
            for entry in &generated {
                writeln!(out, "generated\t{}\t{}", entry.design_id, entry.name)
                    .map_err(|error| CliError::io("write stdout", &error))?;
            }
            for entry in &skipped {
                writeln!(out, "skipped\t{}\t{}", entry.design_id, entry.name)
                    .map_err(|error| CliError::io("write stdout", &error))?;
            }
            Ok(())
        }
        ThumbnailsAction::Cleanup { max_bytes } => {
            let report = store.cleanup_cache(*max_bytes)?;
            if args.json {
                let payload = json!({
                    "data_dir": store.files().root().display().to_string(),
                    "removed_temp_files": report.removed_temp_files,
                    "removed_orphan_thumbnails": report.removed_orphan_thumbnails,
                    "removed_oversized_thumbnails": report.removed_oversized_thumbnails,
                    "bytes_freed": report.bytes_freed,
                });
                return print_json(&payload);
            }
            let stdout = std::io::stdout();
            let mut out = stdout.lock();
            for path in &report.removed_temp_files {
                writeln!(out, "removed-temp\t{path}")
                    .map_err(|error| CliError::io("write stdout", &error))?;
            }
            for path in &report.removed_orphan_thumbnails {
                writeln!(out, "removed-orphan\t{path}")
                    .map_err(|error| CliError::io("write stdout", &error))?;
            }
            for path in &report.removed_oversized_thumbnails {
                writeln!(out, "removed-oversized\t{path}")
                    .map_err(|error| CliError::io("write stdout", &error))?;
            }
            writeln!(out, "freed={} bytes", report.bytes_freed)
                .map_err(|error| CliError::io("write stdout", &error))
        }
    }
}

/// Runs `documents`.
pub fn documents(args: &DocumentsArgs) -> Result<(), CliError> {
    let store = open_store(args.data_dir.as_deref())?;
    let catalog = store.catalog();
    let mut projects = catalog.list_projects()?;
    let mut designs = catalog.query_designs(&CatalogQuery::default())?;
    if let Some(spec) = &args.project {
        let selected = resolve_project(catalog, spec)?;
        projects.retain(|project| project.id == selected.id);
        designs.retain(|design| design.project_id == selected.id);
    }
    let project_names: Vec<(ProjectId, String)> = catalog
        .list_projects()?
        .into_iter()
        .map(|project| (project.id, project.name))
        .collect();
    let project_name = |id: ProjectId| -> String {
        project_names
            .iter()
            .find(|(candidate, _)| *candidate == id)
            .map(|(_, name)| name.clone())
            .unwrap_or_else(|| id.to_string())
    };
    let entries: Vec<ProjectEntry> = projects
        .iter()
        .map(|project| ProjectEntry {
            id: project.id.to_string(),
            name: project.name.clone(),
            created_at: project.created_at,
            updated_at: project.updated_at,
            document_count: designs
                .iter()
                .filter(|design| design.project_id == project.id)
                .count(),
        })
        .collect();
    let document_entries: Vec<DocumentEntry> = designs
        .iter()
        .map(|design: &Design| DocumentEntry {
            id: design.id.to_string(),
            name: design.name.clone(),
            project_id: design.project_id.to_string(),
            project: project_name(design.project_id),
            kind: kind_name(design.kind),
            size: design.size,
            created_at: design.created_at,
            updated_at: design.updated_at,
        })
        .collect();
    if args.json {
        let payload = DocumentsPayload {
            data_dir: store.files().root().display().to_string(),
            projects: entries,
            documents: document_entries,
        };
        let text = serde_json::to_string_pretty(&payload)
            .map_err(|error| CliError::Serialization(error.to_string()))?;
        return print_line(&text);
    }
    let stdout = std::io::stdout();
    let mut out = stdout.lock();
    writeln!(out, "Projects:").map_err(|error| CliError::io("write stdout", &error))?;
    if entries.is_empty() {
        writeln!(out, "  (none)").map_err(|error| CliError::io("write stdout", &error))?;
    } else {
        for entry in &entries {
            writeln!(
                out,
                "  {}\t{}\tdocuments={}\tupdated={}",
                entry.id, entry.name, entry.document_count, entry.updated_at
            )
            .map_err(|error| CliError::io("write stdout", &error))?;
        }
    }
    writeln!(out, "Documents:").map_err(|error| CliError::io("write stdout", &error))?;
    if document_entries.is_empty() {
        writeln!(out, "  (none)").map_err(|error| CliError::io("write stdout", &error))?;
    } else {
        for entry in &document_entries {
            writeln!(
                out,
                "  {}\t{}\tproject={}\tkind={}\tsize={}\tupdated={}",
                entry.id, entry.name, entry.project, entry.kind, entry.size, entry.updated_at
            )
            .map_err(|error| CliError::io("write stdout", &error))?;
        }
    }
    Ok(())
}

fn validate_key(key: &str) -> Result<&'static str, CliError> {
    match key {
        SETTING_THEME => Ok(SETTING_THEME),
        SETTING_SELECTED_PROJECT => Ok(SETTING_SELECTED_PROJECT),
        SETTING_LAST_DESIGN => Ok(SETTING_LAST_DESIGN),
        _ => Err(CliError::Usage(format!("unknown setting key: {key}"))),
    }
}

fn validate_value(key: &str, value: &str) -> Result<Value, CliError> {
    match validate_key(key)? {
        SETTING_THEME => match value {
            "system" | "light" | "dark" => Ok(Value::String(value.to_owned())),
            _ => Err(CliError::Usage(format!(
                "invalid value for {SETTING_THEME}: {value}; expected system, light, or dark"
            ))),
        },
        SETTING_SELECTED_PROJECT => {
            let id = value.parse::<ProjectId>().map_err(|_| {
                CliError::Usage(format!(
                    "invalid value for {SETTING_SELECTED_PROJECT}: expected a project UUID"
                ))
            })?;
            Ok(Value::String(id.to_string()))
        }
        SETTING_LAST_DESIGN => {
            let id = value.parse::<DesignId>().map_err(|_| {
                CliError::Usage(format!(
                    "invalid value for {SETTING_LAST_DESIGN}: expected a design UUID"
                ))
            })?;
            Ok(Value::String(id.to_string()))
        }
        _ => Err(CliError::Usage(format!("unknown setting key: {key}"))),
    }
}

fn display_value(value: &Value) -> String {
    match value {
        Value::String(text) => text.clone(),
        other => other.to_string(),
    }
}

/// Runs `settings`.
pub fn settings(args: &SettingsArgs) -> Result<(), CliError> {
    let store = open_store(args.data_dir.as_deref())?;
    let catalog = store.catalog();
    match &args.action {
        None => {
            let settings = catalog.list_settings()?;
            if args.json {
                let payload = serde_json::json!({"settings": settings});
                let text = serde_json::to_string_pretty(&payload)
                    .map_err(|error| CliError::Serialization(error.to_string()))?;
                print_line(&text)
            } else {
                let stdout = std::io::stdout();
                let mut out = stdout.lock();
                for (key, value) in &settings {
                    writeln!(out, "{key}={}", display_value(value))
                        .map_err(|error| CliError::io("write stdout", &error))?;
                }
                Ok(())
            }
        }
        Some(SettingsAction::Get { key }) => {
            let key = validate_key(key)?;
            let value = match catalog.get_setting(key)? {
                Some(value) => value,
                None if key == SETTING_THEME => Value::String(DEFAULT_THEME.to_owned()),
                None => {
                    return Err(CliError::Message(format!("setting is not set: {key}")));
                }
            };
            if args.json {
                let payload = serde_json::json!({"key": key, "value": value});
                let text = serde_json::to_string_pretty(&payload)
                    .map_err(|error| CliError::Serialization(error.to_string()))?;
                print_line(&text)
            } else {
                print_line(&display_value(&value))
            }
        }
        Some(SettingsAction::Set { key, value }) => {
            let key = validate_key(key)?;
            let stored = validate_value(key, value)?;
            catalog.set_setting(key, &stored)?;
            if args.json {
                let payload = serde_json::json!({"key": key, "value": stored});
                let text = serde_json::to_string_pretty(&payload)
                    .map_err(|error| CliError::Serialization(error.to_string()))?;
                print_line(&text)
            } else {
                print_line(&format!("{key}={}", display_value(&stored)))
            }
        }
    }
}

fn print_line(text: &str) -> Result<(), CliError> {
    let stdout = std::io::stdout();
    let mut out = stdout.lock();
    writeln!(out, "{text}").map_err(|error| CliError::io("write stdout", &error))
}
