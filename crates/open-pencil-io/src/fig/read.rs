//! Reading `.fig`, `.jam` and `.deck` archives into `open-pencil-graph::Document`.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use open_pencil_fig::Schema;
use open_pencil_fig::archive::FigArchive;
use open_pencil_fig::index::{Index, RecordId};
use open_pencil_fig::manifest;
use open_pencil_graph::{
    DataValue, Document, DocumentKind, DocumentSnapshot, Node, NodeId, NodeKind,
    SNAPSHOT_SCHEMA_VERSION, SlotSnapshot, SourceMetadata,
};
use smol_str::SmolStr;

use super::shared::{self, DerivedNode};
use crate::{IoError, IoLimits};

/// Reads an archive into a validated document using the default limits.
pub(crate) fn fig_archive_to_document(
    archive: &FigArchive,
    limits: &IoLimits,
) -> Result<Document, IoError> {
    check_archive_limits(archive, limits)?;
    let schema = Schema::parse(&archive.schema)
        .map_err(|_| IoError::Fig(open_pencil_fig::Error::Schema("a valid schema")))?;
    let index = match Index::build(&schema, &archive.message) {
        Ok(index) => index,
        Err(open_pencil_fig::Error::ParentCycle) => return Err(IoError::HierarchyCycle),
        Err(error) => return Err(IoError::Fig(error)),
    };
    if index.duplicates > 0 {
        return Err(IoError::DuplicateGuid);
    }
    let message_definition = shared::schema_definition(&schema, "Message")?;
    let node_change_definition = shared::schema_definition(&schema, "NodeChange")?;
    let node_changes_field = shared::schema_field_id(&schema, message_definition, "nodeChanges")?;
    let guid_field = shared::schema_field_id(&schema, node_change_definition, "guid")?;
    let type_field_index = schema
        .field(Some(node_change_definition), "type")
        .ok_or(IoError::Fig(open_pencil_fig::Error::Schema("type")))?;
    let node_type_definition = schema.definitions[node_change_definition]
        .fields
        .get(type_field_index)
        .ok_or(IoError::Fig(open_pencil_fig::Error::Schema("type")))?
        .ty;
    let document_type = shared::schema_enum_value(&schema, node_type_definition, "DOCUMENT")?;
    let _ = guid_field;

    let message_rest = shared::split_message(
        &schema,
        &archive.message,
        message_definition,
        node_changes_field,
    )?;
    let pages_manifest = manifest::scan(&schema, &archive.message)?;
    let all_pages: Vec<&manifest::Page> = pages_manifest.iter().collect();
    let page_count = u64::try_from(all_pages.len()).unwrap_or(u64::MAX);
    let page_limit = u64::try_from(limits.max_pages).unwrap_or(u64::MAX);
    if page_count > page_limit {
        return Err(IoError::LimitExceeded {
            kind: "pages",
            limit: page_limit,
            actual: page_count,
        });
    }
    if all_pages.is_empty() {
        return Err(IoError::InvalidValue("document has no pages"));
    }

    let mut nodes: Vec<Node> = Vec::new();
    let mut guids_to_nodes: BTreeMap<u64, NodeId> = BTreeMap::new();
    let mut symbol_refs: Vec<Option<u64>> = Vec::new();
    let mut used_records: BTreeSet<usize> = BTreeSet::new();
    let mut page_ids: Vec<NodeId> = Vec::with_capacity(all_pages.len());

    for page in &all_pages {
        let record_id = index
            .find(page.guid)
            .ok_or(IoError::Fig(open_pencil_fig::Error::Schema("page record")))?;
        if !used_records.insert(usize::from(record_id)) {
            return Err(IoError::DuplicateGuid);
        }
        let nc = decode_record(
            &schema,
            &archive.message,
            &index,
            record_id,
            node_change_definition,
        )?;
        let derived = shared::derive_node(&nc, limits)?;
        let node_id = push_node(
            &mut nodes,
            &mut guids_to_nodes,
            &mut symbol_refs,
            NodeKind::Canvas,
            &derived,
            page.guid,
            None,
            &archive.message,
            &index,
            record_id,
        )?;
        if page.internal_only {
            let node_index = usize::try_from(node_id.index)
                .map_err(|_| IoError::InvalidValue("page identifier"))?;
            if let Some(node) = nodes.get_mut(node_index)
                && let Some(source) = node.source.as_mut()
                && let Some(DataValue::Object(map)) = source.raw.as_deref_mut()
            {
                map.insert(SmolStr::new("internal_only"), DataValue::Bool(true));
            }
        }
        page_ids.push(node_id);
    }

    // Depth-first traversal with an explicit stack: `(record, parent node, depth)`.
    let mut stack: Vec<(RecordId, NodeId, usize)> = Vec::new();
    for (page, parent_id) in all_pages.iter().zip(page_ids.iter()) {
        let record_id = index
            .find(page.guid)
            .ok_or(IoError::Fig(open_pencil_fig::Error::Schema("page record")))?;
        for child in index.children(record_id).iter().rev() {
            stack.push((*child, *parent_id, 1));
        }
    }

    while let Some((record_id, parent_id, depth)) = stack.pop() {
        let position = usize::from(record_id);
        if used_records.contains(&position) {
            return Err(IoError::HierarchyCycle);
        }
        used_records.insert(position);
        if depth > limits.max_depth {
            return Err(IoError::TooDeep {
                limit: limits.max_depth,
            });
        }
        let node_count = u64::try_from(nodes.len().saturating_add(1)).unwrap_or(u64::MAX);
        let node_limit = u64::try_from(limits.max_nodes).unwrap_or(u64::MAX);
        if node_count > node_limit {
            return Err(IoError::LimitExceeded {
                kind: "nodes",
                limit: node_limit,
                actual: node_count,
            });
        }
        let record = &index.records[record_id];
        let nc = decode_record(
            &schema,
            &archive.message,
            &index,
            record_id,
            node_change_definition,
        )?;
        let derived = shared::derive_node(&nc, limits)?;
        let children = index.children(record_id);
        if !children.is_empty() && !derived.kind.can_have_children() {
            return Err(IoError::InvalidValue(
                "a leaf node kind has children in the source hierarchy",
            ));
        }
        let node_id = push_node(
            &mut nodes,
            &mut guids_to_nodes,
            &mut symbol_refs,
            derived.kind,
            &derived,
            record.guid,
            Some(parent_id),
            &archive.message,
            &index,
            record_id,
        )?;
        nodes[usize::try_from(parent_id.index)
            .map_err(|_| IoError::InvalidValue("parent identifier"))?]
        .children
        .push(node_id);
        for child in children.iter().rev() {
            stack.push((*child, node_id, depth.saturating_add(1)));
        }
    }

    // Resolve component references now that every graph node has an id.
    for (node, symbol_guid) in nodes.iter_mut().zip(symbol_refs.iter()) {
        if let Some(guid) = symbol_guid
            && let Some(target) = guids_to_nodes.get(guid)
        {
            node.component_id = Some(*target);
        }
    }
    for index in 0..nodes.len() {
        if nodes[index].kind == NodeKind::Component
            && let Some(parent) = nodes[index].parent
        {
            let parent_index = usize::try_from(parent.index)
                .map_err(|_| IoError::InvalidValue("parent identifier"))?;
            if nodes
                .get(parent_index)
                .is_some_and(|parent_node| parent_node.kind == NodeKind::ComponentSet)
            {
                nodes[index].component_set_id = Some(parent);
            }
        }
    }

    // Preserve every record that is not part of the graph (document root, internal canvas,
    // variables, styles) verbatim, and locate the document root GUID.
    let mut static_records: Vec<String> = Vec::new();
    let mut document_guid = None;
    for (position, record) in index.records.iter().enumerate() {
        if record.ty == document_type && document_guid.is_none() {
            document_guid = Some(record.guid);
        }
        if used_records.contains(&position) {
            continue;
        }
        let bytes = archive
            .message
            .get(record.span.range())
            .ok_or(IoError::Fig(open_pencil_fig::Error::Truncated))?;
        static_records.push(shared::encode_b64(bytes));
    }

    let total_records = nodes.len().saturating_add(static_records.len());
    let record_limit = u64::try_from(limits.max_records).unwrap_or(u64::MAX);
    if u64::try_from(total_records).unwrap_or(u64::MAX) > record_limit {
        return Err(IoError::LimitExceeded {
            kind: "records",
            limit: record_limit,
            actual: u64::try_from(total_records).unwrap_or(u64::MAX),
        });
    }

    let meta_json = archive.meta_json.as_deref();
    let document_name = document_name_from_meta(meta_json, limits)?;

    let mut document_entries: Vec<(&str, DataValue)> = vec![
        ("version", DataValue::Number(f64::from(archive.version))),
        (
            "schema",
            DataValue::String(shared::encode_b64(&archive.schema)),
        ),
        (
            "schema_deflated",
            DataValue::String(shared::encode_b64(&archive.schema_deflated)),
        ),
        (
            "message_rest",
            DataValue::String(shared::encode_b64(&message_rest)),
        ),
        (
            "node_changes_field",
            DataValue::Number(f64::from(node_changes_field)),
        ),
        (
            "meta_json",
            archive
                .meta_json
                .as_ref()
                .map_or(DataValue::Null, |text| DataValue::String(text.clone())),
        ),
        (
            "thumbnail_png",
            archive
                .thumbnail_png
                .as_ref()
                .map_or(DataValue::Null, |bytes| {
                    DataValue::String(shared::encode_b64(bytes))
                }),
        ),
        (
            "image_order",
            DataValue::Array(
                archive
                    .images
                    .iter()
                    .map(|asset| DataValue::String(asset.name.clone()))
                    .collect(),
            ),
        ),
        ("videos", DataValue::Array(assets_to_data(&archive.videos))),
        (
            "static_records",
            DataValue::Array(static_records.into_iter().map(DataValue::String).collect()),
        ),
    ];
    if let Some(guid) = document_guid {
        document_entries.push((
            "document_guid",
            DataValue::String(shared::guid_to_string(guid)),
        ));
    }
    let mut document_map = BTreeMap::new();
    for (key, value) in document_entries {
        document_map.insert(SmolStr::new(key), value);
    }
    let document_value = DataValue::Object(document_map);
    if let Some(first_page) = page_ids.first() {
        let first_index = usize::try_from(first_page.index)
            .map_err(|_| IoError::InvalidValue("page identifier"))?;
        if let Some(node) = nodes.get_mut(first_index)
            && let Some(source) = node.source.as_mut()
            && let Some(DataValue::Object(map)) = source.raw.as_deref_mut()
        {
            map.insert(SmolStr::new("document"), document_value);
        }
    }

    let images = archive
        .images
        .iter()
        .map(|asset| {
            (
                SmolStr::new(asset.name.as_str()),
                Arc::from(asset.data.as_slice()),
            )
        })
        .collect();
    let slots = nodes
        .into_iter()
        .map(|node| SlotSnapshot {
            generation: node.id.generation,
            node: Some(node),
        })
        .collect();
    let snapshot = DocumentSnapshot {
        schema_version: SNAPSHOT_SCHEMA_VERSION,
        kind: document_kind(archive.kind),
        name: SmolStr::new(document_name),
        pages: page_ids,
        slots,
        images,
        revision: 0,
        ..Default::default()
    };
    Ok(Document::from_snapshot(snapshot)?)
}

fn check_archive_limits(archive: &FigArchive, limits: &IoLimits) -> Result<(), IoError> {
    check_len(
        "schema bytes",
        archive.schema.len(),
        limits.max_schema_bytes,
    )?;
    check_len(
        "message bytes",
        archive.message.len(),
        limits.max_message_bytes,
    )?;
    if archive.schema_deflated.len() > limits.max_schema_bytes {
        return Err(IoError::LimitExceeded {
            kind: "schema bytes",
            limit: u64::try_from(limits.max_schema_bytes).unwrap_or(u64::MAX),
            actual: u64::try_from(archive.schema_deflated.len()).unwrap_or(u64::MAX),
        });
    }
    if let Some(meta) = &archive.meta_json {
        check_len("meta.json bytes", meta.len(), limits.max_meta_bytes)?;
    }
    if let Some(thumbnail) = &archive.thumbnail_png {
        check_len(
            "thumbnail bytes",
            thumbnail.len(),
            limits.max_thumbnail_bytes,
        )?;
    }
    let asset_count = archive.images.len().saturating_add(archive.videos.len());
    let asset_limit = u64::try_from(limits.max_assets).unwrap_or(u64::MAX);
    if u64::try_from(asset_count).unwrap_or(u64::MAX) > asset_limit {
        return Err(IoError::LimitExceeded {
            kind: "assets",
            limit: asset_limit,
            actual: u64::try_from(asset_count).unwrap_or(u64::MAX),
        });
    }
    let mut total_assets = 0u64;
    for asset in archive.images.iter().chain(archive.videos.iter()) {
        check_len("asset bytes", asset.data.len(), limits.max_asset_bytes)?;
        total_assets =
            total_assets.saturating_add(u64::try_from(asset.data.len()).unwrap_or(u64::MAX));
    }
    if total_assets > limits.max_total_assets_bytes {
        return Err(IoError::LimitExceeded {
            kind: "total asset bytes",
            limit: limits.max_total_assets_bytes,
            actual: total_assets,
        });
    }
    Ok(())
}

fn check_len(kind: &'static str, actual: usize, limit: usize) -> Result<(), IoError> {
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

fn decode_record(
    schema: &Schema,
    message: &[u8],
    index: &Index,
    record_id: RecordId,
    definition: usize,
) -> Result<open_pencil_fig::model::NodeChange, IoError> {
    let record = &index.records[record_id];
    let at = usize::try_from(record.span.start)
        .map_err(|_| IoError::Fig(open_pencil_fig::Error::Truncated))?;
    shared::decode_node_change(schema, definition, message, at)
}

#[expect(
    clippy::too_many_arguments,
    reason = "node assembly needs the build state and its source record"
)]
fn push_node(
    nodes: &mut Vec<Node>,
    guids_to_nodes: &mut BTreeMap<u64, NodeId>,
    symbol_refs: &mut Vec<Option<u64>>,
    kind: NodeKind,
    derived: &DerivedNode,
    guid: u64,
    parent: Option<NodeId>,
    message: &[u8],
    index: &Index,
    record_id: RecordId,
) -> Result<NodeId, IoError> {
    if guids_to_nodes.contains_key(&guid) {
        return Err(IoError::DuplicateGuid);
    }
    let index_u32 =
        u32::try_from(nodes.len()).map_err(|_| IoError::InvalidValue("too many nodes"))?;
    let id = NodeId::new(index_u32, 1);
    let mut node = Node::new(id, kind, derived.name.clone());
    node.parent = parent;
    node.visible = derived.visible;
    node.locked = derived.locked;
    node.opacity = derived.opacity;
    node.blend_mode = derived.blend_mode;
    node.is_mask = derived.is_mask;
    node.mask_type = derived.mask_type;
    node.transform = derived.transform;
    node.corner_radius = derived.corner_radius;
    node.fills = derived.fills.clone();
    node.strokes = derived.strokes.clone();
    node.effects = derived.effects.clone();
    node.text = derived.text.clone();
    node.layout = derived.layout;
    node.clip_content = derived.clip_content;
    node.plugin_data = derived.plugin_data.clone();
    let record = &index.records[record_id];
    let raw = message
        .get(record.span.range())
        .ok_or(IoError::Fig(open_pencil_fig::Error::Truncated))?;
    node.source = Some(Box::new(SourceMetadata {
        format: SmolStr::new("fig"),
        external_id: Some(SmolStr::new(shared::guid_to_string(guid))),
        raw: Some(Box::new(shared::data_object([(
            "record",
            DataValue::String(shared::encode_b64(raw)),
        )]))),
    }));
    nodes.push(node);
    guids_to_nodes.insert(guid, id);
    symbol_refs.push(derived.symbol_id);
    Ok(id)
}

fn assets_to_data(assets: &[open_pencil_fig::ArchiveAsset]) -> Vec<DataValue> {
    assets
        .iter()
        .map(|asset| {
            shared::data_object([
                ("name", DataValue::String(asset.name.clone())),
                ("data", DataValue::String(shared::encode_b64(&asset.data))),
            ])
        })
        .collect()
}

fn document_name_from_meta(meta_json: Option<&str>, limits: &IoLimits) -> Result<String, IoError> {
    let Some(meta_json) = meta_json else {
        return Ok(String::from("Untitled"));
    };
    let Ok(value) = serde_json::from_str::<serde_json::Value>(meta_json) else {
        return Ok(String::from("Untitled"));
    };
    let Some(name) = value.get("file_name").and_then(serde_json::Value::as_str) else {
        return Ok(String::from("Untitled"));
    };
    shared::check_string(name, limits, "string bytes")?;
    Ok(name.to_owned())
}

pub(super) fn document_kind(kind: open_pencil_fig::Kind) -> DocumentKind {
    match kind {
        open_pencil_fig::Kind::Design => DocumentKind::Design,
        open_pencil_fig::Kind::Board => DocumentKind::Board,
        open_pencil_fig::Kind::Slides => DocumentKind::Slides,
    }
}
