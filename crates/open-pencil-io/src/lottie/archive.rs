use std::collections::{BTreeMap, BTreeSet};
use std::io::Write;

use miniz_oxide::inflate::TINFLStatus;
use open_pencil_graph::Document;
use serde_json::{Value, json};

use super::read;
use super::write;
use crate::{IoError, IoLimits};

const MAX_ARCHIVE_ENTRIES: usize = 1024;
const MANIFEST_NAME: &str = "manifest.json";
const ANIMATION_ENTRY: &str = "animations/animation.json";

pub(super) fn export(document: &Document, limits: &IoLimits) -> Result<Vec<u8>, IoError> {
    let animation = write::export_json(document, limits)?;
    let manifest = serde_json::to_vec_pretty(&json!({
        "version": "1.0",
        "generator": "OpenPencil",
        "animations": [{"id": "animation", "loop": true, "speed": 1}],
        "revision": 1
    }))
    .map_err(|_| IoError::InvalidLottie("could not serialize dotLottie manifest"))?;
    let manifest_limit = u64::try_from(limits.max_meta_bytes).unwrap_or(u64::MAX);
    let manifest_bytes = u64::try_from(manifest.len()).unwrap_or(u64::MAX);
    if manifest_bytes > manifest_limit {
        return Err(IoError::LimitExceeded {
            kind: "meta bytes",
            limit: manifest_limit,
            actual: manifest_bytes,
        });
    }
    let entries = [
        (MANIFEST_NAME, manifest.as_slice()),
        (ANIMATION_ENTRY, animation.as_bytes()),
    ];
    write_zip(&entries, limits)
}

fn write_zip(entries: &[(&str, &[u8])], limits: &IoLimits) -> Result<Vec<u8>, IoError> {
    let mut output = Vec::new();
    {
        let mut archive = rawzip::ZipArchiveWriter::new(&mut output);
        for (name, data) in entries {
            let (mut file, config) = archive
                .new_file(*name)
                .compression_method(rawzip::CompressionMethod::STORE)
                .start()
                .map_err(|_| IoError::InvalidLottie("could not write dotLottie ZIP entry"))?;
            let mut writer = config.wrap(&mut file);
            writer
                .write_all(data)
                .map_err(|_| IoError::InvalidLottie("could not write dotLottie ZIP entry"))?;
            let (_, descriptor) = writer
                .finish()
                .map_err(|_| IoError::InvalidLottie("could not finish dotLottie ZIP entry"))?;
            file.finish(descriptor)
                .map_err(|_| IoError::InvalidLottie("could not finish dotLottie ZIP entry"))?;
        }
        archive
            .finish()
            .map_err(|_| IoError::InvalidLottie("could not finish dotLottie ZIP archive"))?;
    }
    let actual = u64::try_from(output.len()).unwrap_or(u64::MAX);
    if actual > limits.max_output_bytes {
        return Err(IoError::OutputTooLarge {
            actual,
            limit: limits.max_output_bytes,
        });
    }
    Ok(output)
}

pub(super) fn read(bytes: &[u8], limits: &IoLimits) -> Result<Document, IoError> {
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
    let entries = read_zip_entries(bytes, limits)?;
    let manifest_bytes = entries.get(MANIFEST_NAME).ok_or(IoError::InvalidLottie(
        "dotLottie archive is missing manifest.json",
    ))?;
    let manifest: Value = serde_json::from_slice(manifest_bytes)
        .map_err(|_| IoError::InvalidLottie("malformed dotLottie manifest.json"))?;
    let manifest = manifest.as_object().ok_or(IoError::InvalidLottie(
        "dotLottie manifest must be an object",
    ))?;
    let animations =
        manifest
            .get("animations")
            .and_then(Value::as_array)
            .ok_or(IoError::InvalidLottie(
                "dotLottie manifest is missing animations",
            ))?;
    if animations.is_empty() {
        return Err(IoError::InvalidLottie(
            "dotLottie manifest has no animations",
        ));
    }
    let animation_id = animations
        .first()
        .and_then(Value::as_object)
        .and_then(|animation| animation.get("id"))
        .and_then(Value::as_str)
        .filter(|id| !id.is_empty());
    let animation_bytes = if let Some(id) = animation_id {
        entries
            .get(&format!("animations/{id}.json"))
            .or_else(|| entries.get(ANIMATION_ENTRY))
    } else {
        entries.get(ANIMATION_ENTRY)
    }
    .or_else(|| {
        entries
            .iter()
            .find(|(name, _)| name.starts_with("animations/") && name.ends_with(".json"))
            .map(|(_, data)| data)
    })
    .ok_or(IoError::InvalidLottie(
        "dotLottie archive is missing an animation JSON",
    ))?;
    read::read_json(animation_bytes, limits)
}

fn read_zip_entries(bytes: &[u8], limits: &IoLimits) -> Result<BTreeMap<String, Vec<u8>>, IoError> {
    let archive = rawzip::ZipArchive::from_slice(bytes)
        .map_err(|_| IoError::InvalidLottie("not a dotLottie ZIP archive"))?;
    let max_entries = MAX_ARCHIVE_ENTRIES.min(limits.max_records).max(1);
    let mut entries = Vec::new();
    let mut names = BTreeSet::new();
    let mut declared_total = 0_u64;
    for entry in archive.entries() {
        let header =
            entry.map_err(|_| IoError::InvalidLottie("malformed dotLottie ZIP directory"))?;
        let name = std::str::from_utf8(header.file_path().as_bytes())
            .map_err(|_| IoError::InvalidLottie("archive entry name is not UTF-8"))?
            .to_owned();
        if name.ends_with('/') {
            continue;
        }
        if name.is_empty()
            || name.starts_with('/')
            || name.contains('\\')
            || name.split('/').any(|segment| segment == "..")
        {
            return Err(IoError::InvalidLottie("unsafe dotLottie entry name"));
        }
        if !names.insert(name.clone()) {
            return Err(IoError::InvalidLottie("duplicate dotLottie archive entry"));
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
        let limit = if name == MANIFEST_NAME {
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
            .map_err(|_| IoError::InvalidLottie("malformed dotLottie ZIP entry"))?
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
                        IoError::InvalidLottie("dotLottie entry does not decompress")
                    }
                })?
            }
            _ => {
                return Err(IoError::InvalidLottie(
                    "unsupported dotLottie ZIP compression method",
                ));
            }
        };
        contents.insert(name, decoded);
    }
    Ok(contents)
}
