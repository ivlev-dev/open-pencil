use std::collections::{BTreeMap, BTreeSet};

use miniz_oxide::inflate::TINFLStatus;

use super::model::{DocumentFile, MetaFile, RawLayer, SharedStyle, Swatch};
use crate::{IoError, IoLimits};

const MAX_ARCHIVE_ENTRIES: usize = 65_536;
const OLDEST_FORMAT: f64 = 121.0;

pub(super) struct SketchArchive {
    pub font_references: Vec<super::model::FontReference>,
    pub pages: Vec<RawLayer>,
    pub library_symbols: Vec<RawLayer>,
    pub layer_styles: Vec<SharedStyle>,
    pub text_styles: Vec<SharedStyle>,
    pub swatches: Vec<Swatch>,
    pub files: BTreeMap<String, Vec<u8>>,
    pub display_p3: bool,
}

struct EntryMeta {
    name: String,
    uncompressed: u64,
    compressed: u64,
    method: rawzip::CompressionMethod,
    wayfinder: rawzip::ZipArchiveEntryWayfinder,
}

pub(super) fn read_archive(bytes: &[u8], limits: &IoLimits) -> Result<SketchArchive, IoError> {
    let archive = rawzip::ZipArchive::from_slice(bytes)
        .map_err(|_| IoError::InvalidSketch("not a .sketch ZIP archive"))?;
    let max_entries = u64::try_from(MAX_ARCHIVE_ENTRIES)
        .unwrap_or(u64::MAX)
        .min(u64::try_from(limits.max_records).unwrap_or(u64::MAX));
    let mut entries = Vec::new();
    let mut names = BTreeSet::new();
    let mut declared_total = 0_u64;
    for entry in archive.entries() {
        let header = entry.map_err(|_| IoError::InvalidSketch("malformed ZIP entry directory"))?;
        let name_bytes = header.file_path().as_bytes();
        let name = std::str::from_utf8(name_bytes)
            .map_err(|_| IoError::InvalidSketch("archive entry name is not UTF-8"))?
            .to_owned();
        if name.ends_with('/') {
            continue;
        }
        if !names.insert(name.clone()) {
            return Err(IoError::InvalidSketch("duplicate archive entry"));
        }
        let count = u64::try_from(entries.len().saturating_add(1)).unwrap_or(u64::MAX);
        if count > max_entries {
            return Err(IoError::LimitExceeded {
                kind: "archive entries",
                limit: max_entries,
                actual: count,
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
        entries.push(EntryMeta {
            name,
            uncompressed,
            compressed,
            method: header.compression_method(),
            wayfinder: header.wayfinder(),
        });
    }

    let mut assets = 0_u64;
    let asset_limit = u64::try_from(limits.max_assets).unwrap_or(u64::MAX);
    let mut contents = BTreeMap::new();
    for entry in &entries {
        let (limit_usize, kind) = entry_budget(&entry.name, limits);
        let limit_u64 = u64::try_from(limit_usize).unwrap_or(u64::MAX);
        let checked = entry.uncompressed.max(entry.compressed);
        if checked > limit_u64 {
            return Err(IoError::LimitExceeded {
                kind,
                limit: limit_u64,
                actual: checked,
            });
        }
        if entry.name.starts_with("images/") || entry.name.starts_with("fonts/") {
            assets = assets.saturating_add(1);
            if assets > asset_limit {
                return Err(IoError::LimitExceeded {
                    kind: "assets",
                    limit: asset_limit,
                    actual: assets,
                });
            }
        }
        let data = archive
            .get_entry(entry.wayfinder)
            .map_err(|_| IoError::InvalidSketch("malformed ZIP entry"))?
            .data();
        let bytes = match entry.method {
            rawzip::CompressionMethod::STORE => {
                if data.len() > limit_usize {
                    return Err(IoError::LimitExceeded {
                        kind,
                        limit: limit_u64,
                        actual: u64::try_from(data.len()).unwrap_or(u64::MAX),
                    });
                }
                data.to_vec()
            }
            rawzip::CompressionMethod::DEFLATE => {
                let declared = usize::try_from(entry.uncompressed).unwrap_or(usize::MAX);
                let cap = if entry.uncompressed > 0 && declared <= limit_usize {
                    declared
                } else {
                    limit_usize
                };
                miniz_oxide::inflate::decompress_to_vec_with_limit(data, cap).map_err(|error| {
                    if error.status == TINFLStatus::HasMoreOutput {
                        IoError::LimitExceeded {
                            kind,
                            limit: limit_u64,
                            actual: limit_u64.saturating_add(1),
                        }
                    } else {
                        IoError::InvalidSketch("archive entry does not decompress as deflate")
                    }
                })?
            }
            _ => return Err(IoError::InvalidSketch("unsupported ZIP compression method")),
        };
        contents.insert(entry.name.clone(), bytes);
    }

    let meta_bytes = contents
        .get("meta.json")
        .ok_or(IoError::InvalidSketch("archive is missing meta.json"))?;
    let meta: MetaFile = serde_json::from_slice(meta_bytes)
        .map_err(|_| IoError::InvalidSketch("malformed meta.json"))?;
    if !meta.version.is_finite() || meta.version < OLDEST_FORMAT {
        return Err(IoError::InvalidSketch(
            "the Sketch file format is older than Sketch 43",
        ));
    }

    let document_bytes = contents
        .get("document.json")
        .ok_or(IoError::InvalidSketch("archive is missing document.json"))?;
    let document: DocumentFile = serde_json::from_slice(document_bytes)
        .map_err(|_| IoError::InvalidSketch("malformed document.json"))?;
    let page_count = u64::try_from(document.pages.len()).unwrap_or(u64::MAX);
    let page_limit = u64::try_from(limits.max_pages).unwrap_or(u64::MAX);
    if page_count > page_limit {
        return Err(IoError::LimitExceeded {
            kind: "pages",
            limit: page_limit,
            actual: page_count,
        });
    }

    let mut pages = Vec::with_capacity(document.pages.len());
    for page_reference in &document.pages {
        let path = validate_page_path(&page_reference.reference)?;
        let page_bytes = contents
            .get(path)
            .or_else(|| contents.get(&format!("{path}.json")))
            .ok_or(IoError::InvalidSketch(
                "archive is missing a referenced page",
            ))?;
        let page: RawLayer = serde_json::from_slice(page_bytes)
            .map_err(|_| IoError::InvalidSketch("malformed page JSON"))?;
        if page.class != "page" {
            return Err(IoError::InvalidSketch("page file does not hold a page"));
        }
        if page.layers.is_none() {
            return Err(IoError::InvalidSketch("page is missing layers"));
        }
        pages.push(page);
    }

    let layer_styles = document
        .layer_styles
        .map_or_else(Vec::new, |container| container.objects);
    let mut layer_styles = layer_styles;
    for foreign in document.foreign_layer_styles {
        layer_styles.push(foreign.local_shared_style);
    }
    let mut text_styles = document
        .layer_text_styles
        .map_or_else(Vec::new, |container| container.objects);
    for foreign in document.foreign_text_styles {
        text_styles.push(foreign.local_shared_style);
    }
    for style in layer_styles.iter().chain(text_styles.iter()) {
        if style.class != "sharedStyle" {
            return Err(IoError::InvalidSketch(
                "shared style has an unexpected class",
            ));
        }
    }

    let mut swatches = document
        .shared_swatches
        .map_or_else(Vec::new, |container| container.objects);
    for foreign in document.foreign_swatches {
        swatches.push(foreign.local_swatch);
    }
    for swatch in &swatches {
        if swatch.class != "swatch" {
            return Err(IoError::InvalidSketch("swatch has an unexpected class"));
        }
    }

    let mut library_symbols = Vec::with_capacity(document.foreign_symbols.len());
    for foreign in document.foreign_symbols {
        let symbol = foreign.symbol_master;
        if symbol.class != "symbolMaster" {
            return Err(IoError::InvalidSketch(
                "foreign symbol does not hold a symbol master",
            ));
        }
        library_symbols.push(symbol);
    }

    let display_p3 = document.color_space == Some(2);
    let files = contents
        .into_iter()
        .filter(|(name, _)| !name.ends_with(".json") && !name.ends_with('/'))
        .collect();

    Ok(SketchArchive {
        font_references: document.font_references,
        pages,
        library_symbols,
        layer_styles,
        text_styles,
        swatches,
        files,
        display_p3,
    })
}

fn validate_page_path(reference: &str) -> Result<&str, IoError> {
    if reference.is_empty()
        || reference.starts_with('/')
        || reference.contains('\\')
        || reference.contains('\0')
        || reference
            .split('/')
            .any(|segment| segment == ".." || segment == "." || segment.is_empty())
    {
        return Err(IoError::InvalidSketch(
            "page reference is not a safe archive path",
        ));
    }
    Ok(reference)
}

fn entry_budget(name: &str, limits: &IoLimits) -> (usize, &'static str) {
    if name == "meta.json" {
        (limits.max_meta_bytes, "meta bytes")
    } else if name == "document.json" || name.starts_with("pages/") {
        (limits.max_message_bytes, "message bytes")
    } else if name.starts_with("previews/") {
        (limits.max_thumbnail_bytes, "thumbnail bytes")
    } else if name.ends_with(".json") {
        (limits.max_message_bytes, "message bytes")
    } else {
        (limits.max_asset_bytes, "asset bytes")
    }
}
