//! The page manifest a `.fig` file lists, scanned from its Kiwi message without decoding the
//! records into objects. Follows `extractFigPageManifest` in
//! `packages/kiwi/src/fig/page-manifest.ts`: only document and canvas records are allocated, and
//! every other value is skipped in the message bytes.

use crate::container;
use crate::kiwi::{Reader, Schema, Span, text};
use crate::{Error, Result};

/// One page in a `.fig` file's saved order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Page {
    /// The canvas record's GUID, packed as `session << 32 | local`.
    pub guid: u64,
    pub name: String,
    pub position: Option<String>,
    pub internal_only: bool,
}

struct Ids {
    message: usize,
    node_changes: usize,
    node_change: usize,
    guid: usize,
    parent: usize,
    phase: usize,
    ty: usize,
    name: usize,
    internal_only: usize,
    parent_guid: usize,
    parent_position: usize,
    document: u32,
    canvas: u32,
    removed: u32,
}

impl Ids {
    fn resolve(schema: &Schema) -> Result<Self> {
        let message = schema
            .definition("Message")
            .ok_or(Error::Schema("Message"))?;
        let node_change = schema
            .definition("NodeChange")
            .ok_or(Error::Schema("NodeChange"))?;
        let field = |definition: usize, name: &'static str| {
            schema
                .field(Some(definition), name)
                .ok_or(Error::Schema(name))
        };
        let node_changes = field(message, "nodeChanges")?;
        let guid = field(node_change, "guid")?;
        let parent = field(node_change, "parentIndex")?;
        let phase = field(node_change, "phase")?;
        let ty = field(node_change, "type")?;
        let name = field(node_change, "name")?;
        let internal_only = field(node_change, "internalOnly")?;
        let node_type = schema.definitions[node_change].fields[ty].ty;
        let node_phase = schema.definitions[node_change].fields[phase].ty;
        let enum_member = |definition: i32, member: &'static str| -> Result<u32> {
            let definition = usize::try_from(definition).map_err(|_| Error::Schema(member))?;
            schema
                .enum_value(Some(definition), member)
                .ok_or(Error::Schema(member))
        };
        let document = enum_member(node_type, "DOCUMENT")?;
        let canvas = enum_member(node_type, "CANVAS")?;
        let removed = enum_member(node_phase, "REMOVED")?;
        let parent_type = usize::try_from(schema.definitions[node_change].fields[parent].ty)
            .map_err(|_| Error::Schema("ParentIndex"))?;
        let parent_guid = schema
            .field(Some(parent_type), "guid")
            .ok_or(Error::Schema("guid"))?;
        let parent_position = schema
            .field(Some(parent_type), "position")
            .ok_or(Error::Schema("position"))?;
        Ok(Self {
            message,
            node_changes,
            node_change,
            guid,
            parent,
            phase,
            ty,
            name,
            internal_only,
            parent_guid,
            parent_position,
            document,
            canvas,
            removed,
        })
    }
}

struct Candidate {
    guid: u64,
    parent: Option<u64>,
    name: Option<String>,
    position: Option<String>,
    phase: u32,
    ty: u32,
    internal_only: bool,
}

/// Scans a Kiwi message's document and canvas records without materializing the rest.
pub fn scan(schema: &Schema, message: &[u8]) -> Result<Vec<Page>> {
    let ids = Ids::resolve(schema)?;
    let mut candidates = Vec::new();
    let mut reader = Reader::new(message);
    reader
        .message(schema, ids.message, |reader, field| {
            if field != ids.node_changes {
                return Ok(false);
            }
            reader.array(|reader| {
                if let Some(candidate) = scan_record(reader, schema, &ids, message)
                    .map_err(|_| crate::kiwi::Malformed)?
                {
                    candidates.push(candidate);
                }
                Ok(())
            })?;
            Ok(true)
        })
        .map_err(|_| Error::Message)?;

    let document_id = candidates
        .iter()
        .find(|candidate| candidate.ty == ids.document && candidate.phase != ids.removed)
        .map(|candidate| candidate.guid);
    let mut pages: Vec<Candidate> = candidates
        .into_iter()
        .filter(|candidate| {
            candidate.ty == ids.canvas
                && candidate.phase != ids.removed
                && document_id.is_none_or(|document| candidate.parent == Some(document))
        })
        .collect();
    pages.sort_by(|a, b| {
        let a = a.position.as_deref().unwrap_or("");
        let b = b.position.as_deref().unwrap_or("");
        a.cmp(b)
    });
    Ok(pages
        .into_iter()
        .map(|page| Page {
            guid: page.guid,
            name: page.name.unwrap_or_else(|| String::from("Page")),
            position: page.position,
            internal_only: page.internal_only,
        })
        .collect())
}

fn scan_record(
    reader: &mut Reader<'_>,
    schema: &Schema,
    ids: &Ids,
    message: &[u8],
) -> Result<Option<Candidate>> {
    let mut guid: Option<u64> = None;
    let mut parent: Option<u64> = None;
    let mut position: Option<String> = None;
    let mut phase = 0u32;
    let mut ty = u32::MAX;
    let mut name_span: Option<Span> = None;
    let mut internal_only = false;
    reader
        .message(schema, ids.node_change, |reader, field| {
            if field == ids.guid {
                guid = Some(reader.guid()?);
            } else if field == ids.parent {
                let parent_type =
                    usize::try_from(schema.definitions[ids.node_change].fields[field].ty)
                        .map_err(|_| crate::kiwi::Malformed)?;
                let definition = &schema.definitions[parent_type];
                let mut parent_guid: Option<u64> = None;
                let mut parent_position: Option<Span> = None;
                for (at, inner) in definition.fields.iter().enumerate() {
                    if at == ids.parent_guid {
                        parent_guid = Some(reader.guid()?);
                    } else if at == ids.parent_position {
                        parent_position = Some(reader.span()?);
                    } else {
                        reader.skip_field(schema, inner)?;
                    }
                }
                parent = parent_guid;
                position = parent_position.map(|span| decode_text(message, span));
            } else if field == ids.phase {
                phase = reader.varuint()?;
            } else if field == ids.ty {
                ty = reader.varuint()?;
            } else if field == ids.name {
                name_span = Some(reader.span()?);
            } else if field == ids.internal_only {
                internal_only = reader.bool()?;
            } else {
                return Ok(false);
            }
            Ok(true)
        })
        .map_err(|_| Error::Message)?;
    let Some(guid) = guid else {
        return Ok(None);
    };
    if ty != ids.document && ty != ids.canvas {
        return Ok(None);
    }
    let name = name_span.map(|span| decode_text(message, span));
    Ok(Some(Candidate {
        guid,
        parent,
        name,
        position,
        phase,
        ty,
        internal_only,
    }))
}

fn decode_text(bytes: &[u8], span: Span) -> String {
    let start = span.start as usize;
    let end = start.saturating_add(span.length as usize).min(bytes.len());
    text(bytes.get(start..end).unwrap_or_default()).into_owned()
}

/// Reads a `.fig` file's page manifest without building its record index.
pub fn read_file(file: &[u8]) -> Result<Vec<Page>> {
    let canvas = container::read_canvas(file)?;
    let schema = Schema::parse(&canvas.schema).map_err(|_| Error::Schema("a valid schema"))?;
    scan(&schema, &canvas.message)
}

#[cfg(test)]
mod tests {
    use super::*;

    const FILE: &[u8] = include_bytes!("../../../../tests/fixtures/gold-preview.fig");

    #[test]
    fn reads_the_pages_the_document_index_lists() {
        let document = crate::Document::open(FILE).unwrap();
        let pages = document.page_manifest().unwrap();
        assert_eq!(pages, read_file(FILE).unwrap());
        assert_eq!(pages.len(), 2);
        assert_eq!(pages[0].guid, u64::from(1u32));
        assert_eq!(pages[0].name, "Page 1");
        assert_eq!(pages[0].position.as_deref(), Some("!"));
        assert!(!pages[0].internal_only);
        assert!(pages[1].internal_only);
    }

    #[test]
    fn refuses_a_file_without_a_canvas() {
        assert_eq!(read_file(b"not a design").err(), Some(Error::NotFig));
    }
}
