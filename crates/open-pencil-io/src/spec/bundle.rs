use std::collections::BTreeMap;
use std::io::Write;

use miniz_oxide::inflate::TINFLStatus;
use open_pencil_graph::{Document, SourceMetadata, VariableType, VariableValue};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use smol_str::SmolStr;

use super::design::{
    design_markdown_to_document_with_limits, export_design_markdown_with_limits, format_color,
    format_trimmed,
};
use crate::{IoError, IoLimits};

pub const SPEC_BUNDLE_FORMAT: &str = "openpencil.spec/1";
pub const SPEC_BUNDLE_ARCHIVE_FORMAT: &str = "openpencil.spec-bundle/1";
const MAX_ARCHIVE_ENTRIES: usize = 1024;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SpecBundleValue {
    pub text: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SpecBundleRow {
    pub name: String,
    pub values: Vec<SpecBundleValue>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SpecBundleTable {
    pub name: String,
    pub modes: Vec<String>,
    pub rows: Vec<SpecBundleRow>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SpecBundle {
    pub format: String,
    pub markdown: String,
    #[serde(default)]
    pub tokens: BTreeMap<String, SpecBundleValue>,
    #[serde(default)]
    pub tables: BTreeMap<String, SpecBundleTable>,
    #[serde(default)]
    pub instances: BTreeMap<String, String>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct SpecBundleArchive {
    pub bundle: SpecBundle,
    pub name: Option<String>,
    pub preview_png: Option<Vec<u8>>,
}

fn check_input(bytes: &[u8], limits: &IoLimits) -> Result<(), IoError> {
    if bytes.is_empty() {
        return Err(IoError::EmptyInput);
    }
    let actual = u64::try_from(bytes.len()).unwrap_or(u64::MAX);
    if actual > limits.max_input_bytes {
        return Err(IoError::InputTooLarge {
            actual,
            limit: limits.max_input_bytes,
        });
    }
    Ok(())
}

fn check_string(value: &str, limits: &IoLimits) -> Result<(), IoError> {
    if value.len() > limits.max_string_bytes {
        return Err(IoError::LimitExceeded {
            kind: "string bytes",
            limit: u64::try_from(limits.max_string_bytes).unwrap_or(u64::MAX),
            actual: u64::try_from(value.len()).unwrap_or(u64::MAX),
        });
    }
    Ok(())
}

fn check_output(bytes: &[u8], limits: &IoLimits) -> Result<(), IoError> {
    let actual = u64::try_from(bytes.len()).unwrap_or(u64::MAX);
    if actual > limits.max_output_bytes {
        return Err(IoError::OutputTooLarge {
            actual,
            limit: limits.max_output_bytes,
        });
    }
    Ok(())
}

fn validate_bundle(bundle: &SpecBundle, limits: &IoLimits) -> Result<(), IoError> {
    if bundle.format != SPEC_BUNDLE_FORMAT {
        return Err(IoError::InvalidSpecBundle("unsupported spec bundle format"));
    }
    check_string(&bundle.markdown, limits)?;
    let count = bundle
        .tokens
        .len()
        .saturating_add(bundle.tables.len())
        .saturating_add(bundle.instances.len());
    if count > limits.max_records {
        return Err(IoError::LimitExceeded {
            kind: "spec bundle entries",
            limit: u64::try_from(limits.max_records).unwrap_or(u64::MAX),
            actual: u64::try_from(count).unwrap_or(u64::MAX),
        });
    }
    for value in bundle.tokens.values() {
        check_string(&value.text, limits)?;
        if let Some(color) = &value.color {
            check_string(color, limits)?;
        }
    }
    for table in bundle.tables.values() {
        check_string(&table.name, limits)?;
        for mode in &table.modes {
            check_string(mode, limits)?;
        }
        for row in &table.rows {
            check_string(&row.name, limits)?;
            for value in &row.values {
                check_string(&value.text, limits)?;
                if let Some(color) = &value.color {
                    check_string(color, limits)?;
                }
            }
        }
    }
    for url in bundle.instances.values() {
        check_string(url, limits)?;
    }
    Ok(())
}

pub fn read_spec_bundle(bytes: &[u8]) -> Result<SpecBundle, IoError> {
    read_spec_bundle_with_limits(bytes, &IoLimits::default())
}

pub fn read_spec_bundle_with_limits(
    bytes: &[u8],
    limits: &IoLimits,
) -> Result<SpecBundle, IoError> {
    let archive = read_spec_bundle_archive(bytes, limits)?;
    Ok(archive.bundle)
}

pub fn read_spec_bundle_archive(
    bytes: &[u8],
    limits: &IoLimits,
) -> Result<SpecBundleArchive, IoError> {
    check_input(bytes, limits)?;
    if bytes.starts_with(b"PK\x03\x04") || bytes.starts_with(b"PK\x05\x06") {
        let entries = read_zip_entries(bytes, limits)?;
        let manifest_bytes = entries
            .get("manifest.json")
            .ok_or(IoError::InvalidSpecBundle(
                "bundle is missing manifest.json",
            ))?;
        if manifest_bytes.len() > limits.max_meta_bytes {
            return Err(IoError::LimitExceeded {
                kind: "meta bytes",
                limit: u64::try_from(limits.max_meta_bytes).unwrap_or(u64::MAX),
                actual: u64::try_from(manifest_bytes.len()).unwrap_or(u64::MAX),
            });
        }
        let manifest: Value = serde_json::from_slice(manifest_bytes)
            .map_err(|_| IoError::InvalidSpecBundle("malformed manifest.json"))?;
        let manifest = manifest.as_object().ok_or(IoError::InvalidSpecBundle(
            "bundle manifest must be an object",
        ))?;
        let format =
            manifest
                .get("format")
                .and_then(Value::as_str)
                .ok_or(IoError::InvalidSpecBundle(
                    "bundle manifest is missing format",
                ))?;
        if format != SPEC_BUNDLE_ARCHIVE_FORMAT {
            return Err(IoError::InvalidSpecBundle(
                "unsupported spec bundle archive format",
            ));
        }
        let name = manifest
            .get("name")
            .and_then(Value::as_str)
            .map(str::to_owned);
        let markdown = entries
            .get("DESIGN.md")
            .ok_or(IoError::InvalidSpecBundle("bundle is missing DESIGN.md"))?;
        let markdown = std::str::from_utf8(markdown)
            .map_err(|_| IoError::InvalidSpecBundle("DESIGN.md is not UTF-8"))?
            .to_owned();
        let (tokens, tables) = match entries.get("tokens.json") {
            Some(token_bytes) => parse_tokens_json(token_bytes)?,
            None => (BTreeMap::new(), BTreeMap::new()),
        };
        let preview_png = entries.get("preview.png").cloned();
        let bundle = SpecBundle {
            format: String::from(SPEC_BUNDLE_FORMAT),
            markdown,
            tokens,
            tables,
            instances: BTreeMap::new(),
        };
        validate_bundle(&bundle, limits)?;
        Ok(SpecBundleArchive {
            bundle,
            name,
            preview_png,
        })
    } else {
        let bundle: SpecBundle = serde_json::from_slice(bytes)
            .map_err(|_| IoError::InvalidSpecBundle("malformed or unsupported spec bundle JSON"))?;
        validate_bundle(&bundle, limits)?;
        Ok(SpecBundleArchive {
            bundle,
            name: None,
            preview_png: None,
        })
    }
}

type ParsedTokenMaps = (
    BTreeMap<String, SpecBundleValue>,
    BTreeMap<String, SpecBundleTable>,
);

fn parse_tokens_json(bytes: &[u8]) -> Result<ParsedTokenMaps, IoError> {
    let value: Value = serde_json::from_slice(bytes)
        .map_err(|_| IoError::InvalidSpecBundle("malformed tokens.json"))?;
    let object = value
        .as_object()
        .ok_or(IoError::InvalidSpecBundle("tokens.json must be an object"))?;
    let tokens = match object.get("tokens") {
        Some(value) => serde_json::from_value(value.clone())
            .map_err(|_| IoError::InvalidSpecBundle("malformed tokens in tokens.json"))?,
        None => BTreeMap::new(),
    };
    let tables = match object.get("tables") {
        Some(value) => serde_json::from_value(value.clone())
            .map_err(|_| IoError::InvalidSpecBundle("malformed tables in tokens.json"))?,
        None => BTreeMap::new(),
    };
    Ok((tokens, tables))
}

fn read_zip_entries(bytes: &[u8], limits: &IoLimits) -> Result<BTreeMap<String, Vec<u8>>, IoError> {
    let archive = rawzip::ZipArchive::from_slice(bytes)
        .map_err(|_| IoError::InvalidSpecBundle("not a ZIP archive"))?;
    let max_entries = MAX_ARCHIVE_ENTRIES.min(limits.max_records).max(1);
    let mut entries = Vec::new();
    let mut names = std::collections::BTreeSet::new();
    let mut declared_total = 0_u64;
    for entry in archive.entries() {
        let header = entry.map_err(|_| IoError::InvalidSpecBundle("malformed ZIP directory"))?;
        let name = std::str::from_utf8(header.file_path().as_bytes())
            .map_err(|_| IoError::InvalidSpecBundle("archive entry name is not UTF-8"))?
            .to_owned();
        if name.ends_with('/') {
            continue;
        }
        if name.is_empty()
            || name.starts_with('/')
            || name.contains('\\')
            || name.split('/').any(|segment| segment == "..")
        {
            return Err(IoError::InvalidSpecBundle("unsafe archive entry name"));
        }
        if !names.insert(name.clone()) {
            return Err(IoError::InvalidSpecBundle("duplicate archive entry"));
        }
        if entries.len() >= max_entries {
            return Err(IoError::LimitExceeded {
                kind: "archive entries",
                limit: u64::try_from(max_entries).unwrap_or(u64::MAX),
                actual: u64::try_from(entries.len().saturating_add(1)).unwrap_or(u64::MAX),
            });
        }
        let uncompressed = header.uncompressed_size_hint();
        let compressed = header.compressed_size_hint();
        declared_total = declared_total.saturating_add(uncompressed.max(compressed));
        if declared_total > limits.max_total_assets_bytes {
            return Err(IoError::LimitExceeded {
                kind: "archive bytes",
                limit: limits.max_total_assets_bytes,
                actual: declared_total,
            });
        }
        entries.push((
            name,
            uncompressed,
            compressed,
            header.compression_method(),
            header.wayfinder(),
        ));
    }
    let mut contents = BTreeMap::new();
    for (name, uncompressed, compressed, method, wayfinder) in entries {
        let limit = if name == "manifest.json" {
            limits.max_meta_bytes
        } else {
            limits.max_asset_bytes
        };
        let limit_u64 = u64::try_from(limit).unwrap_or(u64::MAX);
        let checked = uncompressed.max(compressed);
        if checked > limit_u64 {
            return Err(IoError::LimitExceeded {
                kind: "archive entry bytes",
                limit: limit_u64,
                actual: checked,
            });
        }
        let data = archive
            .get_entry(wayfinder)
            .map_err(|_| IoError::InvalidSpecBundle("malformed ZIP entry"))?
            .data();
        let decoded = match method {
            rawzip::CompressionMethod::STORE => {
                if data.len() > limit {
                    return Err(IoError::LimitExceeded {
                        kind: "archive entry bytes",
                        limit: limit_u64,
                        actual: u64::try_from(data.len()).unwrap_or(u64::MAX),
                    });
                }
                data.to_vec()
            }
            rawzip::CompressionMethod::DEFLATE => {
                let declared = usize::try_from(uncompressed).unwrap_or(usize::MAX);
                let cap = if uncompressed > 0 && declared <= limit {
                    declared
                } else {
                    limit
                };
                miniz_oxide::inflate::decompress_to_vec_with_limit(data, cap).map_err(|error| {
                    if error.status == TINFLStatus::HasMoreOutput {
                        IoError::LimitExceeded {
                            kind: "archive entry bytes",
                            limit: limit_u64,
                            actual: limit_u64.saturating_add(1),
                        }
                    } else {
                        IoError::InvalidSpecBundle("archive entry does not decompress")
                    }
                })?
            }
            _ => {
                return Err(IoError::InvalidSpecBundle(
                    "unsupported ZIP compression method",
                ));
            }
        };
        contents.insert(name, decoded);
    }
    Ok(contents)
}

struct ZipEntry {
    name: String,
    data: Vec<u8>,
}

fn write_zip(entries: &[ZipEntry], limits: &IoLimits) -> Result<Vec<u8>, IoError> {
    let mut output = Vec::new();
    {
        let mut archive = rawzip::ZipArchiveWriter::new(&mut output);
        for entry in entries {
            let (mut file, config) = archive
                .new_file(entry.name.as_str())
                .compression_method(rawzip::CompressionMethod::STORE)
                .start()
                .map_err(|_| IoError::InvalidSpecBundle("could not write ZIP entry"))?;
            let mut writer = config.wrap(&mut file);
            writer
                .write_all(&entry.data)
                .map_err(|_| IoError::InvalidSpecBundle("could not write ZIP entry"))?;
            let (_, descriptor) = writer
                .finish()
                .map_err(|_| IoError::InvalidSpecBundle("could not finish ZIP entry"))?;
            file.finish(descriptor)
                .map_err(|_| IoError::InvalidSpecBundle("could not finish ZIP entry"))?;
        }
        archive
            .finish()
            .map_err(|_| IoError::InvalidSpecBundle("could not finish ZIP archive"))?;
    }
    check_output(&output, limits)?;
    Ok(output)
}

fn resolve_bundle_value(
    document: &Document,
    variable: &open_pencil_graph::Variable,
    mode: Option<&open_pencil_graph::ModeId>,
) -> SpecBundleValue {
    let resolved = match mode {
        Some(mode) => document.resolve_variable(variable.id.clone(), Some(mode)),
        None => document.resolve_variable_active(variable.id.clone()),
    };
    let default_mode = document
        .get_variable_collection(&variable.collection_id)
        .map(|collection| collection.default_mode.clone());
    let fallback = default_mode
        .as_ref()
        .and_then(|mode| variable.values_by_mode.get(mode))
        .or_else(|| variable.values_by_mode.values().next())
        .cloned();
    let value = resolved.ok().or(fallback);
    match value {
        Some(VariableValue::Color(color)) => {
            let text = format_color(color);
            SpecBundleValue {
                text: text.clone(),
                color: Some(text),
            }
        }
        Some(VariableValue::Float(number)) => SpecBundleValue {
            text: format_trimmed(f64::from(number)),
            color: None,
        },
        Some(VariableValue::String(text)) => SpecBundleValue {
            text: text.to_string(),
            color: None,
        },
        Some(VariableValue::Boolean(flag)) => SpecBundleValue {
            text: if flag {
                String::from("true")
            } else {
                String::from("false")
            },
            color: None,
        },
        Some(VariableValue::Alias(alias)) => SpecBundleValue {
            text: alias.variable_id.to_string(),
            color: None,
        },
        None => SpecBundleValue {
            text: String::new(),
            color: None,
        },
    }
}

fn build_bundle(document: &Document, limits: &IoLimits) -> Result<SpecBundle, IoError> {
    let markdown = export_design_markdown_with_limits(document, limits)?;
    let mut tokens = BTreeMap::new();
    let mut collections: Vec<&open_pencil_graph::VariableCollection> =
        document.variable_collections().values().collect();
    collections.sort_by(|left, right| {
        left.name
            .cmp(&right.name)
            .then_with(|| left.id.as_str().cmp(right.id.as_str()))
    });
    let mut tables = BTreeMap::new();
    for collection in collections {
        let mut variables = document.collection_variables(&collection.id);
        variables.sort_by(|left, right| left.name.cmp(&right.name));
        let mut rows = Vec::new();
        for variable in &variables {
            tokens
                .entry(variable.name.to_string())
                .or_insert_with(|| resolve_bundle_value(document, variable, None));
            let values = collection
                .modes
                .iter()
                .map(|mode| resolve_bundle_value(document, variable, Some(&mode.id)))
                .collect();
            rows.push(SpecBundleRow {
                name: variable.name.to_string(),
                values,
            });
        }
        tables.insert(
            collection.name.to_string(),
            SpecBundleTable {
                name: collection.name.to_string(),
                modes: collection
                    .modes
                    .iter()
                    .map(|mode| mode.name.to_string())
                    .collect(),
                rows,
            },
        );
    }
    let bundle = SpecBundle {
        format: String::from(SPEC_BUNDLE_FORMAT),
        markdown,
        tokens,
        tables,
        instances: BTreeMap::new(),
    };
    validate_bundle(&bundle, limits)?;
    Ok(bundle)
}

pub fn export_spec_bundle_json(document: &Document) -> Result<String, IoError> {
    export_spec_bundle_json_with_limits(document, &IoLimits::default())
}

pub fn export_spec_bundle_json_with_limits(
    document: &Document,
    limits: &IoLimits,
) -> Result<String, IoError> {
    let bundle = build_bundle(document, limits)?;
    let text = serde_json::to_string_pretty(&bundle)
        .map_err(|_| IoError::InvalidSpecBundle("could not serialize spec bundle"))?;
    check_string(&text, limits)?;
    Ok(text)
}

pub fn export_spec_bundle(document: &Document) -> Result<Vec<u8>, IoError> {
    export_spec_bundle_with_limits(document, &IoLimits::default())
}

pub fn export_spec_bundle_with_limits(
    document: &Document,
    limits: &IoLimits,
) -> Result<Vec<u8>, IoError> {
    export_spec_bundle_archive(document, None, limits)
}

pub fn export_spec_bundle_with_preview(
    document: &Document,
    preview_png: Option<&[u8]>,
    limits: &IoLimits,
) -> Result<Vec<u8>, IoError> {
    export_spec_bundle_archive(document, preview_png, limits)
}

fn export_spec_bundle_archive(
    document: &Document,
    preview_png: Option<&[u8]>,
    limits: &IoLimits,
) -> Result<Vec<u8>, IoError> {
    let bundle = build_bundle(document, limits)?;
    let tokens_json = serde_json::to_vec_pretty(&json!({
        "tokens": bundle.tokens,
        "tables": bundle.tables,
    }))
    .map_err(|_| IoError::InvalidSpecBundle("could not serialize bundle tokens"))?;
    let mut files = Map::new();
    files.insert(String::from("markdown"), json!("DESIGN.md"));
    files.insert(String::from("tokens"), json!("tokens.json"));
    let mut manifest = Map::new();
    manifest.insert(String::from("format"), json!(SPEC_BUNDLE_ARCHIVE_FORMAT));
    manifest.insert(String::from("version"), json!(1));
    manifest.insert(String::from("name"), json!(document.name()));
    manifest.insert(String::from("spec_format"), json!(SPEC_BUNDLE_FORMAT));
    if preview_png.is_some() {
        files.insert(String::from("preview"), json!("preview.png"));
    }
    manifest.insert(String::from("files"), Value::Object(files));
    let manifest_bytes = serde_json::to_vec_pretty(&Value::Object(manifest))
        .map_err(|_| IoError::InvalidSpecBundle("could not serialize bundle manifest"))?;
    if manifest_bytes.len() > limits.max_meta_bytes {
        return Err(IoError::LimitExceeded {
            kind: "meta bytes",
            limit: u64::try_from(limits.max_meta_bytes).unwrap_or(u64::MAX),
            actual: u64::try_from(manifest_bytes.len()).unwrap_or(u64::MAX),
        });
    }
    let mut entries = vec![
        ZipEntry {
            name: String::from("manifest.json"),
            data: manifest_bytes,
        },
        ZipEntry {
            name: String::from("DESIGN.md"),
            data: bundle.markdown.into_bytes(),
        },
        ZipEntry {
            name: String::from("tokens.json"),
            data: tokens_json,
        },
    ];
    if let Some(preview) = preview_png {
        if preview.len() > limits.max_asset_bytes {
            return Err(IoError::LimitExceeded {
                kind: "asset bytes",
                limit: u64::try_from(limits.max_asset_bytes).unwrap_or(u64::MAX),
                actual: u64::try_from(preview.len()).unwrap_or(u64::MAX),
            });
        }
        entries.push(ZipEntry {
            name: String::from("preview.png"),
            data: preview.to_vec(),
        });
    }
    write_zip(&entries, limits)
}

pub fn spec_bundle_to_document(bundle: &SpecBundle) -> Result<Document, IoError> {
    spec_bundle_to_document_with_limits(bundle, &IoLimits::default())
}

pub fn spec_bundle_to_document_with_limits(
    bundle: &SpecBundle,
    limits: &IoLimits,
) -> Result<Document, IoError> {
    validate_bundle(bundle, limits)?;
    let mut document = design_markdown_to_document_with_limits(&bundle.markdown, limits)?;
    if !document.variable_collections().is_empty() || bundle.tokens.is_empty() {
        return Ok(document);
    }
    let page = document
        .default_page()
        .ok_or(IoError::InvalidValue("document has no pages"))?;
    {
        let mut transaction = document.transaction();
        let collection = transaction.create_variable_collection("Spec")?;
        let mode = transaction
            .document()
            .get_variable_collection(&collection)
            .map(|collection| collection.default_mode.clone())
            .ok_or(IoError::InvalidValue("collection is missing"))?;
        transaction.rename_variable_mode(&collection, &mode, "Mode 1")?;
        for (name, token) in &bundle.tokens {
            if let Some(color) = token.color.as_deref().and_then(crate::svg::parse_color) {
                let variable =
                    transaction.create_variable(&collection, name.as_str(), VariableType::Color)?;
                transaction.set_variable_value(&variable, &mode, VariableValue::Color(color))?;
            } else {
                let variable = transaction.create_variable(
                    &collection,
                    name.as_str(),
                    VariableType::String,
                )?;
                transaction.set_variable_value(
                    &variable,
                    &mode,
                    VariableValue::String(SmolStr::new(token.text.as_str())),
                )?;
            }
        }
        transaction.set_source(
            page,
            Some(SourceMetadata {
                format: SmolStr::new("spec"),
                external_id: None,
                raw: None,
            }),
        )?;
        transaction.commit()?;
    }
    document.validate()?;
    Ok(document)
}
