//! Writing `open-pencil-graph::Document` back to `.fig`, `.jam` and `.deck` archives.

use std::collections::{BTreeMap, BTreeSet};

use open_pencil_fig::archive::{ArchiveAsset, FigArchive};
use open_pencil_fig::container::Compression;
use open_pencil_fig::kiwi::Schema;
use open_pencil_fig::model;
use open_pencil_graph::{DataValue, Document, Node, NodeId, NodeKind};

use super::shared::{self, DerivedNode};
use crate::{DocumentFormat, IoError, IoLimits};

/// Default Kiwi schema for documents that have no preserved source metadata.
const DEFAULT_SCHEMA: &[u8] = include_bytes!("../../assets/fig_schema.bin");

const DEFAULT_META_JSON: &str = "{\"file_name\":\"Untitled\"}";

struct DocumentMeta {
    version: u32,
    schema: Vec<u8>,
    schema_deflated: Vec<u8>,
    message_rest: Vec<u8>,
    node_changes_field: u32,
    document_guid: Option<u64>,
    meta_json: Option<String>,
    thumbnail_png: Option<Vec<u8>>,
    image_order: Vec<String>,
    images: Vec<ArchiveAsset>,
    videos: Vec<ArchiveAsset>,
    static_records: Vec<Vec<u8>>,
}

struct WorkNode {
    id: NodeId,
    record: model::NodeChange,
    had_raw: bool,
    guid: Option<u64>,
    orig_parent: Option<(u64, String)>,
    derived: DerivedNode,
}

/// Converts a document into an archive of the requested kind.
pub(crate) fn document_to_fig_archive(
    document: &Document,
    format: Option<DocumentFormat>,
    limits: &IoLimits,
) -> Result<FigArchive, IoError> {
    document.validate()?;
    let resolved_format = match format {
        Some(format) if !format.is_supported() => {
            return Err(IoError::UnsupportedFormat(format));
        }
        Some(format) => format,
        None => DocumentFormat::from_document_kind(document.kind()),
    };
    let kind = resolved_format
        .fig_kind()
        .ok_or(IoError::UnsupportedFormat(resolved_format))?;

    let node_count = u64::try_from(document.node_count()).unwrap_or(u64::MAX);
    let node_limit = u64::try_from(limits.max_nodes).unwrap_or(u64::MAX);
    if node_count > node_limit {
        return Err(IoError::LimitExceeded {
            kind: "nodes",
            limit: node_limit,
            actual: node_count,
        });
    }
    let page_count = u64::try_from(document.pages().len()).unwrap_or(u64::MAX);
    let page_limit = u64::try_from(limits.max_pages).unwrap_or(u64::MAX);
    if page_count > page_limit {
        return Err(IoError::LimitExceeded {
            kind: "pages",
            limit: page_limit,
            actual: page_count,
        });
    }

    let first_page = document
        .pages()
        .first()
        .copied()
        .ok_or(IoError::InvalidValue("document has no pages"))?;
    let first_node = document
        .get(first_page)
        .ok_or(IoError::InvalidValue("document page is missing"))?;
    let (mut meta, had_document_meta) = load_meta(first_node, limits)?;
    let mut schema_bytes = meta.schema.clone();
    let mut schema = Schema::parse(&schema_bytes)
        .map_err(|_| IoError::InvalidSourceMetadata("invalid Kiwi schema"))?;
    if meta.message_rest.len() > limits.max_message_bytes {
        return Err(IoError::LimitExceeded {
            kind: "message bytes",
            limit: u64::try_from(limits.max_message_bytes).unwrap_or(u64::MAX),
            actual: u64::try_from(meta.message_rest.len()).unwrap_or(u64::MAX),
        });
    }

    if !had_document_meta {
        schema_bytes = DEFAULT_SCHEMA.to_vec();
        schema = Schema::parse(&schema_bytes)
            .map_err(|_| IoError::InvalidSourceMetadata("invalid default Kiwi schema"))?;
        meta.version = open_pencil_fig::container::FIG_KIWI_DEFAULT_VERSION;
        meta.schema = schema_bytes.clone();
        meta.schema_deflated = Vec::new();
        meta.message_rest = Vec::new();
        meta.node_changes_field = 0;
        meta.document_guid = Some(0);
        meta.meta_json = Some(default_meta_json(document.name())?);
        meta.thumbnail_png = None;
        meta.image_order.clear();
        meta.images.clear();
        meta.videos.clear();
        meta.static_records.clear();
    }
    sync_document_images(&mut meta.images, &meta.image_order, document, limits)?;
    let message_definition = shared::schema_definition(&schema, "Message")?;
    let node_change_definition = shared::schema_definition(&schema, "NodeChange")?;
    if !had_document_meta {
        meta.node_changes_field =
            shared::schema_field_id(&schema, message_definition, "nodeChanges")?;
    }
    let node_changes_field = meta.node_changes_field;
    let guid_field = shared::schema_field_id(&schema, node_change_definition, "guid")?;

    let mut order: Vec<NodeId> = Vec::with_capacity(document.node_count());
    let mut stack: Vec<NodeId> = document.pages().iter().rev().copied().collect();
    while let Some(id) = stack.pop() {
        let node = document
            .get(id)
            .ok_or(IoError::InvalidValue("document node is missing"))?;
        order.push(id);
        for child in node.children.iter().rev() {
            stack.push(*child);
        }
    }
    if order.len() != document.node_count() {
        return Err(IoError::Document(
            open_pencil_graph::DocumentError::Invariant {
                reason: String::from("document contains unreachable nodes"),
            },
        ));
    }

    let mut node_index: BTreeMap<NodeId, usize> = BTreeMap::new();
    let mut work: Vec<WorkNode> = Vec::with_capacity(order.len());
    let mut used_guids: BTreeSet<u64> = BTreeSet::new();
    for (position, id) in order.iter().enumerate() {
        node_index.insert(*id, position);
    }
    for id in &order {
        let node = document
            .get(*id)
            .ok_or(IoError::InvalidValue("document node is missing"))?;
        let raw_bytes = node_record_bytes(node)?;
        let (record, had_raw) = match raw_bytes {
            Some(bytes) => {
                let record =
                    shared::decode_node_change(&schema, node_change_definition, &bytes, 0)?;
                (record, true)
            }
            None => (model::NodeChange::default(), false),
        };
        let derived = shared::derive_node(&record, limits)?;
        let orig_parent = record.parent_index().map(|parent| {
            (
                shared::guid_from_model(&parent.guid),
                parent.position.clone(),
            )
        });
        let existing_guid = record
            .guid()
            .map(shared::guid_from_model)
            .filter(|guid| *guid != shared::NO_GUID)
            .or_else(|| {
                node.source
                    .as_deref()
                    .and_then(|source| source.external_id.as_deref())
                    .and_then(shared::parse_guid)
            });
        if let Some(guid) = existing_guid
            && !used_guids.insert(guid)
        {
            return Err(IoError::DuplicateGuid);
        }
        work.push(WorkNode {
            id: *id,
            record,
            had_raw,
            guid: existing_guid,
            orig_parent,
            derived,
        });
    }

    for record in &meta.static_records {
        if let Some(guid) =
            shared::peek_record_guid(&schema, node_change_definition, guid_field, record)?
            && guid != shared::NO_GUID
            && !used_guids.insert(guid)
        {
            return Err(IoError::DuplicateGuid);
        }
    }
    let total_records = work
        .len()
        .saturating_add(meta.static_records.len())
        .saturating_add(1);
    let record_limit = u64::try_from(limits.max_records).unwrap_or(u64::MAX);
    if u64::try_from(total_records).unwrap_or(u64::MAX) > record_limit {
        return Err(IoError::LimitExceeded {
            kind: "records",
            limit: record_limit,
            actual: u64::try_from(total_records).unwrap_or(u64::MAX),
        });
    }

    let max_session = used_guids
        .iter()
        .map(|guid| u32::try_from(guid >> 32).unwrap_or(0))
        .max()
        .unwrap_or(0);
    let new_session = max_session.checked_add(1).unwrap_or(1);
    let mut next_local = 1u32;
    let mut next_guid = |used: &mut BTreeSet<u64>| -> Result<u64, IoError> {
        loop {
            let local = next_local;
            next_local = next_local
                .checked_add(1)
                .ok_or(IoError::InvalidValue("exhausted GUID local ids"))?;
            let guid = u64::from(new_session) << 32 | u64::from(local);
            if guid != shared::NO_GUID && used.insert(guid) {
                return Ok(guid);
            }
        }
    };
    for item in &mut work {
        let guid = match item.guid {
            Some(guid) => guid,
            None => next_guid(&mut used_guids)?,
        };
        item.guid = Some(guid);
    }

    let document_guid = meta.document_guid;
    let mut needs_document_record = !had_document_meta;
    let document_guid = match document_guid {
        Some(guid) => {
            if !had_document_meta {
                needs_document_record = true;
            }
            guid
        }
        None => {
            needs_document_record = true;
            next_guid(&mut used_guids)?
        }
    };
    if needs_document_record && meta.document_guid.is_some() {
        // The preserved document GUID was taken from metadata, so add it to the used set.
        used_guids.insert(document_guid);
    }

    let mut positions: BTreeMap<NodeId, String> = BTreeMap::new();
    assign_positions(
        document.pages(),
        document_guid,
        &work,
        &node_index,
        &mut positions,
    );
    for item in &work {
        let node = document
            .get(item.id)
            .ok_or(IoError::InvalidValue("document node is missing"))?;
        if !node.children.is_empty() {
            let parent_guid = item
                .guid
                .ok_or(IoError::InvalidValue("missing node GUID"))?;
            assign_positions(
                &node.children,
                parent_guid,
                &work,
                &node_index,
                &mut positions,
            );
        }
    }

    let mut records: Vec<Vec<u8>> = Vec::with_capacity(total_records);
    if needs_document_record {
        let mut document_record = model::NodeChange::default();
        document_record.set_guid(Some(shared::guid_to_model(document_guid)));
        document_record.set_type(Some(model::NodeType::Document));
        document_record.set_name(Some(String::from("Document")));
        document_record.set_phase(Some(model::NodePhase::Created));
        records.push(shared::encode_node_change(
            &schema,
            node_change_definition,
            &document_record,
        )?);
    }
    records.extend(meta.static_records.iter().cloned());

    for index in 0..work.len() {
        let item_id = work[index].id;
        let node = document
            .get(item_id)
            .ok_or(IoError::InvalidValue("document node is missing"))?;
        let parent_guid = match node.parent {
            Some(parent) => work
                .get(
                    *node_index
                        .get(&parent)
                        .ok_or(IoError::InvalidValue("parent missing"))?,
                )
                .and_then(|parent| parent.guid)
                .ok_or(IoError::InvalidValue("parent missing"))?,
            None => document_guid,
        };
        let position = positions
            .get(&item_id)
            .ok_or(IoError::InvalidValue("missing sibling order key"))?
            .clone();
        let component_guid = node.component_id.and_then(|component| {
            node_index
                .get(&component)
                .and_then(|index| work.get(*index))
                .and_then(|item| item.guid)
        });
        let item = &mut work[index];
        let item_guid = item
            .guid
            .ok_or(IoError::InvalidValue("missing node GUID"))?;
        let derived = item.derived.clone();
        let had_raw = item.had_raw;
        patch_node(
            &mut item.record,
            node,
            &derived,
            !had_raw,
            item_guid,
            parent_guid,
            &position,
            component_guid,
            limits,
        )?;
        let bytes = shared::encode_node_change(&schema, node_change_definition, &item.record)?;
        records.push(bytes);
    }

    let message = shared::assemble_message(&meta.message_rest, node_changes_field, &records)?;
    if message.len() > limits.max_message_bytes {
        return Err(IoError::LimitExceeded {
            kind: "message bytes",
            limit: u64::try_from(limits.max_message_bytes).unwrap_or(u64::MAX),
            actual: u64::try_from(message.len()).unwrap_or(u64::MAX),
        });
    }
    let meta_json = update_meta_json(meta.meta_json.as_deref(), document.name(), limits)?;
    let schema_deflated = if meta.schema_deflated.is_empty() {
        open_pencil_fig::container::deflate_raw(&schema_bytes)
    } else {
        meta.schema_deflated
    };
    Ok(FigArchive {
        kind,
        version: meta.version,
        schema_deflated,
        schema: schema_bytes,
        message,
        thumbnail_png: meta.thumbnail_png,
        meta_json,
        images: meta.images,
        videos: meta.videos,
    })
}

pub(crate) fn write_archive_bytes(
    archive: &FigArchive,
    limits: &IoLimits,
) -> Result<Vec<u8>, IoError> {
    let bytes = archive.write_with(Compression::default())?;
    let actual = u64::try_from(bytes.len()).unwrap_or(u64::MAX);
    if actual > limits.max_output_bytes {
        return Err(IoError::OutputTooLarge {
            actual,
            limit: limits.max_output_bytes,
        });
    }
    Ok(bytes)
}

fn assign_positions(
    children: &[NodeId],
    parent_guid: u64,
    work: &[WorkNode],
    node_index: &BTreeMap<NodeId, usize>,
    positions: &mut BTreeMap<NodeId, String>,
) {
    let mut existing: Vec<Option<String>> = Vec::with_capacity(children.len());
    let mut valid = true;
    let mut previous: Option<String> = None;
    for child in children {
        let item = node_index.get(child).and_then(|index| work.get(*index));
        let position = item
            .filter(|item| item.had_raw)
            .and_then(|item| item.orig_parent.as_ref())
            .filter(|(guid, _)| *guid == parent_guid)
            .map(|(_, position)| position.clone());
        if let Some(position) = &position {
            if let Some(previous) = &previous
                && previous.as_str() >= position.as_str()
            {
                valid = false;
            }
            previous = Some(position.clone());
        } else {
            valid = false;
        }
        existing.push(position);
    }
    if valid {
        for (child, position) in children.iter().zip(existing) {
            if let Some(position) = position {
                positions.insert(*child, position);
            }
        }
    } else {
        for (index, child) in children.iter().enumerate() {
            positions.insert(*child, shared::fractional_position(index));
        }
    }
}

fn load_meta(node: &Node, limits: &IoLimits) -> Result<(DocumentMeta, bool), IoError> {
    let default_meta = DocumentMeta {
        version: open_pencil_fig::container::FIG_KIWI_DEFAULT_VERSION,
        schema: DEFAULT_SCHEMA.to_vec(),
        schema_deflated: Vec::new(),
        message_rest: Vec::new(),
        node_changes_field: 0,
        document_guid: Some(0),
        meta_json: Some(String::from(DEFAULT_META_JSON)),
        thumbnail_png: None,
        image_order: Vec::new(),
        images: Vec::new(),
        videos: Vec::new(),
        static_records: Vec::new(),
    };
    let Some(source) = node.source.as_deref() else {
        return Ok((default_meta, false));
    };
    let Some(raw) = source.raw.as_deref() else {
        return Ok((default_meta, false));
    };
    let Some(document_value) = shared::object_get(raw, "document") else {
        return Ok((default_meta, false));
    };
    let schema_text = shared::object_str(document_value, "schema")
        .ok_or(IoError::InvalidSourceMetadata("missing schema"))?;
    let schema = shared::decode_b64(schema_text)?;
    check_bytes("schema bytes", schema.len(), limits.max_schema_bytes)?;
    let schema_deflated = match shared::object_str(document_value, "schema_deflated") {
        Some(text) => {
            let bytes = shared::decode_b64(text)?;
            check_bytes("schema bytes", bytes.len(), limits.max_schema_bytes)?;
            bytes
        }
        None => Vec::new(),
    };
    let message_rest = match shared::object_str(document_value, "message_rest") {
        Some(text) => shared::decode_b64(text)?,
        None => Vec::new(),
    };
    let node_changes_field = shared::object_u64(document_value, "node_changes_field")
        .and_then(|value| u32::try_from(value).ok())
        .ok_or(IoError::InvalidSourceMetadata(
            "missing nodeChanges field id",
        ))?;
    let version = shared::object_u64(document_value, "version")
        .and_then(|value| u32::try_from(value).ok())
        .unwrap_or(open_pencil_fig::container::FIG_KIWI_DEFAULT_VERSION);
    let document_guid =
        shared::object_str(document_value, "document_guid").and_then(shared::parse_guid);
    let meta_json = match shared::object_get(document_value, "meta_json") {
        Some(DataValue::String(text)) => Some(text.clone()),
        _ => None,
    };
    if let Some(meta) = &meta_json {
        check_bytes("meta.json bytes", meta.len(), limits.max_meta_bytes)?;
    }
    let thumbnail_png = match shared::object_get(document_value, "thumbnail_png") {
        Some(DataValue::String(text)) => {
            let bytes = shared::decode_b64(text)?;
            check_bytes("thumbnail bytes", bytes.len(), limits.max_thumbnail_bytes)?;
            Some(bytes)
        }
        _ => None,
    };
    let image_order = match shared::object_get(document_value, "image_order") {
        Some(DataValue::Array(items)) => items
            .iter()
            .filter_map(|item| match item {
                DataValue::String(name) => Some(name.clone()),
                _ => None,
            })
            .collect(),
        _ => Vec::new(),
    };
    let images = load_assets(document_value, "images", limits)?;
    let videos = load_assets(document_value, "videos", limits)?;
    let static_records = match shared::object_get(document_value, "static_records") {
        Some(DataValue::Array(items)) => {
            let mut output = Vec::with_capacity(items.len());
            for item in items {
                let DataValue::String(text) = item else {
                    return Err(IoError::InvalidSourceMetadata(
                        "static record is not a string",
                    ));
                };
                output.push(shared::decode_b64(text)?);
            }
            output
        }
        _ => Vec::new(),
    };
    Ok((
        DocumentMeta {
            version,
            schema,
            schema_deflated,
            message_rest,
            node_changes_field,
            document_guid,
            meta_json,
            thumbnail_png,
            image_order,
            images,
            videos,
            static_records,
        },
        true,
    ))
}

fn sync_document_images(
    images: &mut Vec<ArchiveAsset>,
    image_order: &[String],
    document: &Document,
    limits: &IoLimits,
) -> Result<(), IoError> {
    let mut merged: BTreeMap<String, Vec<u8>> = images
        .drain(..)
        .map(|asset| (asset.name, asset.data))
        .collect();
    for (name, bytes) in document.images() {
        merged.insert(name.to_owned(), bytes.to_vec());
    }
    let count = u64::try_from(merged.len()).unwrap_or(u64::MAX);
    if count > u64::try_from(limits.max_assets).unwrap_or(u64::MAX) {
        return Err(IoError::LimitExceeded {
            kind: "assets",
            limit: u64::try_from(limits.max_assets).unwrap_or(u64::MAX),
            actual: count,
        });
    }
    let mut ordered: Vec<(String, Vec<u8>)> = Vec::with_capacity(merged.len());
    for name in image_order {
        if let Some(bytes) = merged.remove(name) {
            ordered.push((name.clone(), bytes));
        }
    }
    ordered.extend(merged);
    let mut total = 0u64;
    for (name, bytes) in ordered {
        let len = u64::try_from(bytes.len()).unwrap_or(u64::MAX);
        if len > u64::try_from(limits.max_asset_bytes).unwrap_or(u64::MAX) {
            return Err(IoError::LimitExceeded {
                kind: "asset bytes",
                limit: u64::try_from(limits.max_asset_bytes).unwrap_or(u64::MAX),
                actual: len,
            });
        }
        total = total.saturating_add(len);
        if total > limits.max_total_assets_bytes {
            return Err(IoError::LimitExceeded {
                kind: "total assets bytes",
                limit: limits.max_total_assets_bytes,
                actual: total,
            });
        }
        images.push(ArchiveAsset { name, data: bytes });
    }
    Ok(())
}

fn load_assets(
    document_value: &DataValue,
    key: &'static str,
    limits: &IoLimits,
) -> Result<Vec<ArchiveAsset>, IoError> {
    let Some(DataValue::Array(items)) = shared::object_get(document_value, key) else {
        return Ok(Vec::new());
    };
    if items.len() > limits.max_assets {
        return Err(IoError::LimitExceeded {
            kind: "assets",
            limit: u64::try_from(limits.max_assets).unwrap_or(u64::MAX),
            actual: u64::try_from(items.len()).unwrap_or(u64::MAX),
        });
    }
    let mut output = Vec::with_capacity(items.len());
    for item in items {
        let name = shared::object_str(item, "name")
            .ok_or(IoError::InvalidSourceMetadata("asset has no name"))?;
        let data = shared::object_str(item, "data")
            .ok_or(IoError::InvalidSourceMetadata("asset has no data"))?;
        let data = shared::decode_b64(data)?;
        check_bytes("asset bytes", data.len(), limits.max_asset_bytes)?;
        output.push(ArchiveAsset {
            name: name.to_owned(),
            data,
        });
    }
    Ok(output)
}

fn check_bytes(kind: &'static str, actual: usize, limit: usize) -> Result<(), IoError> {
    let actual = u64::try_from(actual).unwrap_or(u64::MAX);
    let limit_u64 = u64::try_from(limit).unwrap_or(u64::MAX);
    if actual > limit_u64 {
        return Err(IoError::LimitExceeded {
            kind,
            limit: limit_u64,
            actual,
        });
    }
    Ok(())
}

fn node_record_bytes(node: &Node) -> Result<Option<Vec<u8>>, IoError> {
    let Some(raw) = node
        .source
        .as_deref()
        .and_then(|source| source.raw.as_deref())
    else {
        return Ok(None);
    };
    let Some(record) = shared::object_get(raw, "record") else {
        return Ok(None);
    };
    match record {
        DataValue::String(text) => Ok(Some(shared::decode_b64(text)?)),
        _ => Err(IoError::InvalidSourceMetadata("record is not a string")),
    }
}

fn default_meta_json(name: &str) -> Result<String, IoError> {
    let mut object = serde_json::Map::new();
    object.insert(
        "file_name".to_owned(),
        serde_json::Value::String(name.to_owned()),
    );
    let value = serde_json::Value::Object(object);
    serde_json::to_string(&value).map_err(|_| IoError::InvalidValue("document name"))
}

fn update_meta_json(
    current: Option<&str>,
    document_name: &str,
    limits: &IoLimits,
) -> Result<Option<String>, IoError> {
    let Some(current) = current else {
        return Ok(Some(default_meta_json(document_name)?));
    };
    let Ok(mut value) = serde_json::from_str::<serde_json::Value>(current) else {
        return Ok(Some(current.to_owned()));
    };
    let Some(object) = value.as_object_mut() else {
        return Ok(Some(current.to_owned()));
    };
    let current_name = object
        .get("file_name")
        .and_then(serde_json::Value::as_str)
        .unwrap_or("");
    if current_name == document_name {
        return Ok(Some(current.to_owned()));
    }
    object.insert(
        "file_name".to_owned(),
        serde_json::Value::String(document_name.to_owned()),
    );
    let serialized =
        serde_json::to_string(&value).map_err(|_| IoError::InvalidValue("document metadata"))?;
    check_bytes("meta.json bytes", serialized.len(), limits.max_meta_bytes)?;
    Ok(Some(serialized))
}

#[expect(
    clippy::too_many_arguments,
    reason = "patching one record needs the graph node, its derived fields, and its placement"
)]
fn patch_node(
    record: &mut model::NodeChange,
    node: &Node,
    derived: &DerivedNode,
    force: bool,
    guid: u64,
    parent_guid: u64,
    position: &str,
    component_guid: Option<u64>,
    limits: &IoLimits,
) -> Result<(), IoError> {
    record.set_guid(Some(shared::guid_to_model(guid)));
    record.set_parent_index(Some(model::ParentIndex {
        guid: shared::guid_to_model(parent_guid),
        position: position.to_owned(),
    }));
    if force {
        record.set_phase(Some(model::NodePhase::Created));
    }
    if force || node.name.as_str() != derived.name {
        shared::check_kiwi_string(&node.name)?;
        record.set_name(Some(node.name.to_string()));
    }
    if force || node.plugin_data != derived.plugin_data {
        let entries = shared::plugin_data_to_model(&node.plugin_data, limits)?;
        if entries.is_empty() {
            record.set_plugin_data(None);
        } else {
            record.set_plugin_data(Some(entries));
        }
    }
    if force || node.kind != derived.kind {
        apply_kind(record, node.kind)?;
    }
    if force || node.visible != derived.visible {
        record.set_visible(Some(node.visible));
    }
    if force || node.locked != derived.locked {
        record.set_locked(Some(node.locked));
    }
    if force || node.opacity != derived.opacity {
        record.set_opacity(Some(f64::from(node.opacity)));
    }
    if force || node.blend_mode != derived.blend_mode {
        record.set_blend_mode(Some(shared::model_blend_mode(node.blend_mode)));
    }
    if force || node.is_mask != derived.is_mask {
        record.set_mask(Some(node.is_mask));
    }
    if force || node.is_mask != derived.is_mask || node.mask_type != derived.mask_type {
        record.set_mask_type(
            node.is_mask
                .then_some(shared::model_mask_type(node.mask_type)),
        );
    }
    if force || node.transform != derived.transform {
        record.set_size(Some(model::Vector {
            x: f64::from(node.transform.width),
            y: f64::from(node.transform.height),
        }));
        record.set_transform(Some(shared::transform_to_matrix(node.transform, node.kind)));
    }
    if force || node.corner_radius != derived.corner_radius {
        patch_corner_radius(record, node);
    }
    if force || node.fills != derived.fills {
        let paints = node
            .fills
            .iter()
            .map(|paint| shared::paint_to_model(paint, node.transform.width, node.transform.height))
            .collect();
        record.set_fill_paints(Some(paints));
    }
    if force || node.strokes != derived.strokes {
        patch_strokes(record, node);
    }
    if force || node.effects != derived.effects {
        record.set_effects(Some(shared::effects_to_model(&node.effects)));
    }
    if force || node.text != derived.text {
        match node.text.as_deref() {
            Some(text) => {
                let preserve_layout = !force && derived.text.is_some();
                shared::apply_text(record, text, limits, preserve_layout)?;
            }
            None => {
                record.set_text_data(None);
                record.set_font_name(None);
                record.set_font_size(None);
                record.set_line_height(None);
                record.set_letter_spacing(None);
                record.set_text_align_horizontal(None);
                record.set_text_align_vertical(None);
                record.set_text_auto_resize(None);
                record.set_derived_text_data(None);
            }
        }
    }
    if force || node.layout != derived.layout {
        patch_layout(record, node.layout);
    }
    if force || node.clip_content != derived.clip_content {
        record.set_frame_mask_disabled(Some(!node.clip_content));
        if node.clip_content {
            record.set_resize_to_fit(Some(false));
        }
    }
    if let Some(target_guid) = component_guid {
        let current = record
            .symbol_data()
            .and_then(|symbol| symbol.symbol_id.as_ref())
            .map(shared::guid_from_model);
        if force || current != Some(target_guid) {
            let mut symbol = record.symbol_data().cloned().unwrap_or_default();
            symbol.symbol_id = Some(shared::guid_to_model(target_guid));
            record.set_symbol_data(Some(symbol));
        }
    }
    Ok(())
}

fn apply_kind(record: &mut model::NodeChange, kind: NodeKind) -> Result<(), IoError> {
    match kind {
        NodeKind::Group => {
            record.set_type(Some(model::NodeType::Frame));
            record.set_resize_to_fit(Some(true));
            record.set_stack_mode(Some(model::StackMode::None));
        }
        NodeKind::ComponentSet => {
            record.set_type(Some(model::NodeType::Frame));
            shared::ensure_plugin_entry(record, "nodeType", "COMPONENT_SET");
        }
        NodeKind::Spec => {
            record.set_type(Some(model::NodeType::Frame));
            shared::ensure_plugin_entry(record, "nodeType", "SPEC");
        }
        _ => record.set_type(Some(shared::model_node_type(kind))),
    }
    Ok(())
}

fn patch_corner_radius(record: &mut model::NodeChange, node: &Node) {
    let radius = node.corner_radius;
    let uniform = radius.top_left == radius.top_right
        && radius.top_right == radius.bottom_right
        && radius.bottom_right == radius.bottom_left;
    if uniform {
        record.set_corner_radius(Some(f64::from(radius.top_left)));
        record.set_rectangle_top_left_corner_radius(None);
        record.set_rectangle_top_right_corner_radius(None);
        record.set_rectangle_bottom_left_corner_radius(None);
        record.set_rectangle_bottom_right_corner_radius(None);
        record.set_rectangle_corner_radii_independent(None);
    } else {
        record.set_corner_radius(Some(0.0));
        record.set_rectangle_top_left_corner_radius(Some(f64::from(radius.top_left)));
        record.set_rectangle_top_right_corner_radius(Some(f64::from(radius.top_right)));
        record.set_rectangle_bottom_left_corner_radius(Some(f64::from(radius.bottom_left)));
        record.set_rectangle_bottom_right_corner_radius(Some(f64::from(radius.bottom_right)));
        record.set_rectangle_corner_radii_independent(Some(true));
    }
}

fn patch_strokes(record: &mut model::NodeChange, node: &Node) {
    let paints = node
        .strokes
        .iter()
        .map(|stroke| {
            shared::paint_to_model(&stroke.paint, node.transform.width, node.transform.height)
        })
        .collect();
    record.set_stroke_paints(Some(paints));
    if let Some(first) = node.strokes.first() {
        record.set_stroke_weight(Some(f64::from(first.weight)));
        record.set_stroke_align(Some(match first.align {
            open_pencil_graph::StrokeAlign::Center => model::StrokeAlign::Center,
            open_pencil_graph::StrokeAlign::Inside => model::StrokeAlign::Inside,
            open_pencil_graph::StrokeAlign::Outside => model::StrokeAlign::Outside,
        }));
        record.set_stroke_cap(Some(match first.cap {
            open_pencil_graph::StrokeCap::Butt => model::StrokeCap::None,
            open_pencil_graph::StrokeCap::Round => model::StrokeCap::Round,
            open_pencil_graph::StrokeCap::Square => model::StrokeCap::Square,
        }));
        record.set_stroke_join(Some(match first.join {
            open_pencil_graph::StrokeJoin::Miter => model::StrokeJoin::Miter,
            open_pencil_graph::StrokeJoin::Round => model::StrokeJoin::Round,
            open_pencil_graph::StrokeJoin::Bevel => model::StrokeJoin::Bevel,
        }));
        record.set_dash_pattern(if first.dash_pattern.is_empty() {
            None
        } else {
            Some(
                first
                    .dash_pattern
                    .iter()
                    .map(|value| f64::from(*value))
                    .collect(),
            )
        });
    } else {
        record.set_stroke_weight(None);
        record.set_stroke_align(None);
        record.set_stroke_cap(None);
        record.set_stroke_join(None);
        record.set_dash_pattern(None);
    }
}

fn patch_layout(record: &mut model::NodeChange, layout: open_pencil_graph::AutoLayout) {
    record.set_stack_mode(Some(shared::model_stack_mode(layout.mode)));
    record.set_stack_spacing(Some(f64::from(layout.gap)));
    record.set_stack_padding(Some(f64::from(layout.padding.top)));
    record.set_stack_vertical_padding(Some(f64::from(layout.padding.top)));
    record.set_stack_horizontal_padding(Some(f64::from(layout.padding.left)));
    record.set_stack_padding_right(Some(f64::from(layout.padding.right)));
    record.set_stack_padding_bottom(Some(f64::from(layout.padding.bottom)));
    record.set_stack_primary_align_items(Some(shared::model_primary_align(layout.primary_align)));
    record.set_stack_counter_align_items(None);
    record.set_stack_counter_align(Some(shared::model_counter_align(layout.counter_align)));
    record.set_stack_wrap(Some(if layout.wrap {
        model::StackWrap::Wrap
    } else {
        model::StackWrap::NoWrap
    }));
    let (primary, counter) = match layout.mode {
        open_pencil_graph::LayoutMode::Vertical => {
            (layout.vertical_sizing, layout.horizontal_sizing)
        }
        _ => (layout.horizontal_sizing, layout.vertical_sizing),
    };
    record.set_stack_primary_sizing(Some(shared::model_stack_size(primary)));
    record.set_stack_counter_sizing(Some(shared::model_stack_size(counter)));
    record.set_grid_row_gap(Some(f64::from(layout.row_gap)));
    record.set_grid_column_gap(Some(f64::from(layout.column_gap)));
}
