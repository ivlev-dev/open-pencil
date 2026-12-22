//! Reading and writing complete `.fig`, `.jam`, and `.deck` archives: the ZIP container around
//! `canvas.fig` (or a bare legacy canvas), its `thumbnail.png` and `meta.json`, and the
//! `images/` and `videos/` entries. Follows the TypeScript archive reader and writer in
//! `packages/fig/src/archive/index.ts` and `packages/kiwi/src/fig/container.ts`.

use std::borrow::Cow;
use std::io::Write;

use rustc_hash::FxHashSet;

use crate::container::{self, Canvas, Compression, Kind, WriteError};
use crate::{Document, Error, Result};

/// The PNG signature a `.fig` thumbnail starts with.
const PNG_SIGNATURE: &[u8] = b"\x89PNG\r\n\x1a\n";

/// The most zip entries an archive may list; a real `.fig` holds a canvas, metadata, a thumbnail,
/// and its images, while a hostile archive could list millions of empty entries.
const MAX_ARCHIVE_ENTRIES: usize = 65_536;

/// One asset stored in an archive's `images/` or `videos/` folder.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ArchiveAsset {
    /// The name inside the folder, such as a content hash. It holds no path separator.
    pub name: String,
    pub data: Vec<u8>,
}

/// A `.fig`, `.jam`, or `.deck` file's parts: its canvas and the resources stored beside it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FigArchive {
    pub kind: Kind,
    pub version: u32,
    /// The deflated Kiwi schema chunk exactly as `canvas.fig` stores it.
    pub schema_deflated: Vec<u8>,
    /// The inflated binary Kiwi schema.
    pub schema: Vec<u8>,
    /// The inflated Kiwi message.
    pub message: Vec<u8>,
    pub thumbnail_png: Option<Vec<u8>>,
    pub meta_json: Option<String>,
    /// Images under `images/`, their names relative to that folder.
    pub images: Vec<ArchiveAsset>,
    /// Videos under `videos/`, their names relative to that folder.
    pub videos: Vec<ArchiveAsset>,
}

impl FigArchive {
    /// Reads a `.fig`/`.jam`/`.deck` file, zipped or a bare canvas.
    pub fn read(file: &[u8]) -> Result<Self> {
        if Kind::of(file).is_some() {
            let parsed = parse_chunks(file)?;
            let schema =
                container::inflate_within(parsed.schema_deflated, container::MAX_DECOMPRESSED)?;
            let message = container::decompress(parsed.message_chunk)?;
            let thumbnail_png = parsed
                .extra
                .iter()
                .find(|chunk| chunk.starts_with(PNG_SIGNATURE))
                .map(|chunk| chunk.to_vec());
            return Ok(Self {
                kind: parsed.kind,
                version: parsed.version,
                schema_deflated: parsed.schema_deflated.to_vec(),
                schema,
                message,
                thumbnail_png,
                meta_json: None,
                images: Vec::new(),
                videos: Vec::new(),
            });
        }
        Self::read_zip(file)
    }

    fn read_zip(file: &[u8]) -> Result<Self> {
        let archive = rawzip::ZipArchive::from_slice(file).map_err(|_| Error::NotFig)?;
        let mut entries = Vec::new();
        for entry in archive.entries() {
            if entries.len() >= MAX_ARCHIVE_ENTRIES {
                return Err(Error::TooLarge);
            }
            let entry = entry.map_err(|_| Error::Archive)?;
            entries.push(ZipEntryMeta {
                name: entry.file_path().as_bytes().to_vec(),
                size: entry.uncompressed_size_hint(),
                method: entry.compression_method(),
                wayfinder: entry.wayfinder(),
            });
        }
        let chosen = choose_canvas(&entries).ok_or(Error::NoCanvas)?;
        let canvas_bytes = entry_bytes(&archive, &entries[chosen])?;
        let parsed = parse_chunks(&canvas_bytes)?;
        let schema =
            container::inflate_within(parsed.schema_deflated, container::MAX_DECOMPRESSED)?;
        let message = container::decompress(parsed.message_chunk)?;
        let schema_deflated = parsed.schema_deflated.to_vec();
        let (kind, version) = (parsed.kind, parsed.version);

        let mut thumbnail_png = None;
        let mut meta_json = None;
        let mut images = Vec::new();
        let mut videos = Vec::new();
        for entry in &entries {
            if entry.name == b"thumbnail.png" {
                thumbnail_png = Some(entry_bytes(&archive, entry)?);
            } else if entry.name == b"meta.json" {
                let bytes = entry_bytes(&archive, entry)?;
                meta_json = Some(String::from_utf8_lossy(&bytes).into_owned());
            } else if entry.name.ends_with(b"/") {
                // Directory entries, such as `images/`, hold no data.
            } else if let Some(name) = entry.name.strip_prefix(b"images/") {
                images.push(asset_from_entry(&archive, entry, name)?);
            } else if let Some(name) = entry.name.strip_prefix(b"videos/") {
                videos.push(asset_from_entry(&archive, entry, name)?);
            }
        }

        Ok(Self {
            kind,
            version,
            schema_deflated,
            schema,
            message,
            thumbnail_png,
            meta_json,
            images,
            videos,
        })
    }

    /// Builds an archive from a binary Kiwi schema and message, deflating the schema.
    pub fn from_schema(kind: Kind, version: u32, schema: &[u8], message: &[u8]) -> Self {
        Self {
            kind,
            version,
            schema_deflated: container::deflate_raw(schema),
            schema: schema.to_vec(),
            message: message.to_vec(),
            thumbnail_png: None,
            meta_json: None,
            images: Vec::new(),
            videos: Vec::new(),
        }
    }

    /// Builds an archive from a canvas this crate already decompressed.
    pub fn from_canvas(canvas: Canvas) -> Self {
        Self {
            kind: canvas.kind,
            version: canvas.version,
            schema_deflated: container::deflate_raw(&canvas.schema),
            schema: canvas.schema,
            message: canvas.message,
            thumbnail_png: None,
            meta_json: None,
            images: Vec::new(),
            videos: Vec::new(),
        }
    }

    /// The decompressed canvas this archive holds.
    pub fn canvas(&self) -> Canvas {
        Canvas {
            kind: self.kind,
            version: self.version,
            schema: self.schema.clone(),
            message: self.message.clone(),
        }
    }

    /// The document reader view of this archive's canvas.
    pub fn document(&self) -> Result<Document> {
        Document::from_canvas(self.canvas())
    }

    /// Writes this archive as a ZIP with Figma's default compression (Zstandard level 3).
    pub fn write(&self) -> std::result::Result<Vec<u8>, WriteError> {
        self.write_with(Compression::default())
    }

    /// Writes this archive as a ZIP, compressing the message chunk with `compression`.
    pub fn write_with(&self, compression: Compression) -> std::result::Result<Vec<u8>, WriteError> {
        let schema_deflated: Cow<'_, [u8]> =
            if self.schema_deflated.is_empty() && !self.schema.is_empty() {
                Cow::Owned(container::deflate_raw(&self.schema))
            } else {
                Cow::Borrowed(&self.schema_deflated)
            };
        let canvas = container::write_canvas(
            self.kind,
            self.version,
            &schema_deflated,
            &self.message,
            compression,
        )?;

        let mut seen = FxHashSet::default();
        for fixed in ["canvas.fig", "thumbnail.png", "meta.json"] {
            seen.insert(fixed.to_owned());
        }
        let meta_bytes = self.meta_json.as_deref().map(str::as_bytes);
        let mut entries = Vec::new();
        entries.push(ZipOutEntry {
            name: String::from("canvas.fig"),
            data: &canvas,
            deflate: false,
        });
        if let Some(thumbnail) = &self.thumbnail_png {
            entries.push(ZipOutEntry {
                name: String::from("thumbnail.png"),
                data: thumbnail,
                deflate: false,
            });
        }
        if let Some(meta) = meta_bytes {
            entries.push(ZipOutEntry {
                name: String::from("meta.json"),
                data: meta,
                deflate: true,
            });
        }
        for (folder, assets) in [("images/", &self.images), ("videos/", &self.videos)] {
            for asset in assets {
                validate_asset_name(&asset.name)?;
                let name = format!("{folder}{}", asset.name);
                if !seen.insert(name.clone()) {
                    return Err(WriteError::Archive(format!(
                        "duplicate archive entry {name}"
                    )));
                }
                entries.push(ZipOutEntry {
                    name,
                    data: &asset.data,
                    deflate: false,
                });
            }
        }
        write_zip(&entries)
    }
}

/// Writes `archive` with `compression`, the free-function form of [`FigArchive::write_with`].
pub fn write_fig_archive(
    archive: &FigArchive,
    compression: Compression,
) -> std::result::Result<Vec<u8>, WriteError> {
    archive.write_with(compression)
}

fn asset_from_entry(
    archive: &rawzip::ZipSliceArchive<&[u8]>,
    entry: &ZipEntryMeta,
    name: &[u8],
) -> Result<ArchiveAsset> {
    let name = String::from_utf8(name.to_vec()).map_err(|_| Error::Archive)?;
    Ok(ArchiveAsset {
        name,
        data: entry_bytes(archive, entry)?,
    })
}

struct ZipEntryMeta {
    name: Vec<u8>,
    size: u64,
    method: rawzip::CompressionMethod,
    wayfinder: rawzip::ZipArchiveEntryWayfinder,
}

struct ParsedChunks<'a> {
    kind: Kind,
    version: u32,
    schema_deflated: &'a [u8],
    message_chunk: &'a [u8],
    extra: Vec<&'a [u8]>,
}

fn read_u32(bytes: &[u8], at: usize) -> Result<u32> {
    let end = at.checked_add(4).ok_or(Error::Truncated)?;
    let word = bytes.get(at..end).ok_or(Error::Truncated)?;
    Ok(u32::from_le_bytes([word[0], word[1], word[2], word[3]]))
}

/// Splits a bare canvas into its header, version, and length-prefixed chunks. A canvas needs at
/// least its schema and message chunks; later chunks may hold an older file's thumbnail.
fn parse_chunks(bytes: &[u8]) -> Result<ParsedChunks<'_>> {
    let kind = Kind::of(bytes).ok_or(Error::NotFig)?;
    let version = read_u32(bytes, 8)?;
    let mut chunks = Vec::new();
    let mut at = 12;
    while at < bytes.len() {
        let length = usize::try_from(read_u32(bytes, at)?).map_err(|_| Error::TooLarge)?;
        let start = at.checked_add(4).ok_or(Error::Truncated)?;
        let end = start
            .checked_add(length)
            .filter(|&end| end <= bytes.len())
            .ok_or(Error::Truncated)?;
        chunks.push(&bytes[start..end]);
        at = end;
    }
    if chunks.len() < 2 {
        return Err(Error::Truncated);
    }
    let extra = chunks.split_off(2);
    let message_chunk = chunks.pop().ok_or(Error::Truncated)?;
    let schema_deflated = chunks.pop().ok_or(Error::Truncated)?;
    Ok(ParsedChunks {
        kind,
        version,
        schema_deflated,
        message_chunk,
        extra,
    })
}

fn choose_canvas(entries: &[ZipEntryMeta]) -> Option<usize> {
    let named = |wanted: &[u8]| entries.iter().position(|entry| entry.name == wanted);
    named(b"canvas.fig")
        .or_else(|| named(b"canvas"))
        .or_else(|| {
            let mut largest: Option<usize> = None;
            for (index, entry) in entries.iter().enumerate() {
                if container::is_likely_asset(&entry.name) {
                    continue;
                }
                if largest.is_none_or(|largest| entries[largest].size < entry.size) {
                    largest = Some(index);
                }
            }
            largest
        })
}

fn entry_bytes(archive: &rawzip::ZipSliceArchive<&[u8]>, entry: &ZipEntryMeta) -> Result<Vec<u8>> {
    let data = archive
        .get_entry(entry.wayfinder)
        .map_err(|_| Error::Archive)?
        .data();
    match entry.method {
        rawzip::CompressionMethod::STORE => Ok(data.to_vec()),
        rawzip::CompressionMethod::DEFLATE => {
            let limit = usize::try_from(entry.size).map_err(|_| Error::TooLarge)?;
            container::inflate_within(data, limit)
        }
        _ => Err(Error::Archive),
    }
}

fn validate_asset_name(name: &str) -> std::result::Result<(), WriteError> {
    let invalid = name.is_empty()
        || name == "."
        || name == ".."
        || name.bytes().any(|byte| {
            byte == b'/'
                || byte == b'\\'
                || byte == b':'
                || byte == 0
                || byte < 0x20
                || byte == 0x7f
        });
    if invalid {
        return Err(WriteError::Archive(format!("unsafe asset name {name:?}")));
    }
    Ok(())
}

struct ZipOutEntry<'a> {
    name: String,
    data: &'a [u8],
    deflate: bool,
}

fn write_zip(entries: &[ZipOutEntry<'_>]) -> std::result::Result<Vec<u8>, WriteError> {
    let mut output = Vec::new();
    {
        let mut archive = rawzip::ZipArchiveWriter::new(&mut output);
        for entry in entries {
            if entry.deflate {
                let compressed = container::deflate_raw(entry.data);
                let mut crc = rawzip::Crc32::new();
                crc.update(entry.data);
                let size = u64::try_from(entry.data.len()).map_err(|_| WriteError::TooLarge)?;
                let descriptor = rawzip::DataDescriptorOutput::new(crc.checksum(), size);
                let (mut file, _config) = archive
                    .new_file(entry.name.as_str())
                    .compression_method(rawzip::CompressionMethod::DEFLATE)
                    .start()
                    .map_err(|error| WriteError::Archive(error.to_string()))?;
                file.write_all(&compressed)
                    .map_err(|error| WriteError::Archive(error.to_string()))?;
                file.finish(descriptor)
                    .map_err(|error| WriteError::Archive(error.to_string()))?;
            } else {
                let (mut file, config) = archive
                    .new_file(entry.name.as_str())
                    .compression_method(rawzip::CompressionMethod::STORE)
                    .start()
                    .map_err(|error| WriteError::Archive(error.to_string()))?;
                let mut writer = config.wrap(&mut file);
                writer
                    .write_all(entry.data)
                    .map_err(|error| WriteError::Archive(error.to_string()))?;
                let (_, descriptor) = writer
                    .finish()
                    .map_err(|error| WriteError::Archive(error.to_string()))?;
                file.finish(descriptor)
                    .map_err(|error| WriteError::Archive(error.to_string()))?;
            }
        }
        archive
            .finish()
            .map_err(|error| WriteError::Archive(error.to_string()))?;
    }
    Ok(output)
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::*;
    use crate::Schema;
    use crate::kiwi;
    use crate::kiwi::value;
    use crate::model;

    fn fixture(name: &str) -> Vec<u8> {
        let path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../../tests/fixtures")
            .join(name);
        std::fs::read(path).unwrap()
    }

    fn board_fixture() -> Vec<u8> {
        let path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../../packages/docs/public/__board-probe.jam");
        std::fs::read(path).unwrap()
    }

    fn round_trip(bytes: &[u8], compression: Compression) -> (FigArchive, Vec<u8>) {
        let original = FigArchive::read(bytes).unwrap();
        let schema = Schema::parse(&original.schema).unwrap();
        let message = schema.definition("Message").unwrap();
        let value = value::decode_message(&schema, message, &original.message).unwrap();
        let encoded = value::encode_message(&schema, message, &value).unwrap();
        assert_eq!(encoded, original.message);

        let mut rewritten = original.clone();
        rewritten.message = encoded;
        let written = rewritten.write_with(compression).unwrap();
        let read = FigArchive::read(&written).unwrap();
        let read_schema = Schema::parse(&read.schema).unwrap();
        let decoded = value::decode_message(
            &read_schema,
            read_schema.definition("Message").unwrap(),
            &read.message,
        )
        .unwrap();
        assert_eq!(decoded, value);
        assert_eq!(read.kind, original.kind);
        assert_eq!(read.version, original.version);
        assert_eq!(read.schema, original.schema);
        assert_eq!(read.message, rewritten.message);
        assert_eq!(read.thumbnail_png, original.thumbnail_png);
        assert_eq!(read.meta_json, original.meta_json);
        assert_eq!(read.images, original.images);
        assert_eq!(read.videos, original.videos);
        if let Some(meta) = &read.meta_json {
            // `meta.json` is deflated in the ZIP; read it back through the archive.
            assert!(!meta.is_empty());
        }
        let before = Document::open(bytes).unwrap();
        let after = Document::open(&written).unwrap();
        assert_eq!(
            after.page_manifest().unwrap(),
            before.page_manifest().unwrap()
        );
        assert_eq!(after.index.records.len(), before.index.records.len());
        assert_eq!(after.index.pages.len(), before.index.pages.len());
        for page in 0..before.index.pages.len() {
            let a = before.expand_page(page).unwrap();
            let b = after.expand_page(page).unwrap();
            assert_eq!(b.occurrences.len(), a.occurrences.len());
        }
        (original, written)
    }

    #[test]
    fn reads_fig_archives_into_parts() {
        let bytes = fixture("circle-text.fig");
        let archive = FigArchive::read(&bytes).unwrap();
        assert_eq!(archive.kind, Kind::Design);
        assert_eq!(archive.version, 101);
        let parsed = Schema::parse(&archive.schema).unwrap();
        assert_eq!(parsed.encode().unwrap(), archive.schema);
        assert_eq!(
            archive.schema,
            container::read_canvas(&bytes).unwrap().schema
        );
        assert_eq!(
            archive.message,
            container::read_canvas(&bytes).unwrap().message
        );
        assert!(
            archive
                .thumbnail_png
                .as_ref()
                .is_some_and(|png| png.starts_with(PNG_SIGNATURE))
        );
        let meta = archive.meta_json.as_deref().unwrap();
        assert!(meta.contains("\"file_name\""));
        assert!(archive.images.is_empty());
        assert!(archive.document().is_ok());

        let detail = fixture("gold-preview.fig");
        let archive = FigArchive::read(&detail).unwrap();
        assert_eq!(archive.images.len(), 3);
        assert!(archive.images.iter().all(|image| !image.data.is_empty()));
        assert_eq!(
            archive.document().unwrap().page_manifest().unwrap(),
            Document::open(&detail).unwrap().page_manifest().unwrap()
        );
    }

    #[test]
    fn round_trips_fig_archives_through_the_value_codec() {
        for name in ["circle-text.fig", "slots.fig"] {
            let bytes = fixture(name);
            for compression in [
                Compression::Zstd,
                Compression::Deflate,
                Compression::ZstdLevel(1),
            ] {
                let (_, written) = round_trip(&bytes, compression);
                // The same parts always write the same bytes.
                let archive = FigArchive::read(&bytes).unwrap();
                assert_eq!(archive.write_with(compression).unwrap(), written);
            }
        }
    }

    #[test]
    fn round_trips_archive_images_and_metadata() {
        let bytes = fixture("gold-preview.fig");
        let (archive, written) = round_trip(&bytes, Compression::Zstd);
        assert_eq!(archive.images.len(), 3);
        assert!(archive.meta_json.is_some());
        assert!(archive.thumbnail_png.is_some());
        let read = FigArchive::read(&written).unwrap();
        assert_eq!(read.images, archive.images);
        assert_eq!(read.meta_json, archive.meta_json);
        assert_eq!(read.thumbnail_png, archive.thumbnail_png);
    }

    #[test]
    fn round_trips_a_board_archive_and_writes_every_kind() {
        let bytes = board_fixture();
        let (archive, _) = round_trip(&bytes, Compression::Deflate);
        assert_eq!(archive.kind, Kind::Board);

        let schema = archive.schema.clone();
        let message = archive.message.clone();
        for kind in [Kind::Design, Kind::Board, Kind::Slides] {
            let mut built = FigArchive::from_schema(kind, 101, &schema, &message);
            built.meta_json = Some(String::from("{\"file_name\":\"Untitled\"}"));
            let written = built.write().unwrap();
            let read = FigArchive::read(&written).unwrap();
            assert_eq!(read.kind, kind);
            assert_eq!(read.version, 101);
            assert_eq!(read.schema, schema);
            assert_eq!(read.message, message);
            assert_eq!(read.meta_json, built.meta_json);
            assert_eq!(read.thumbnail_png, None);
        }
    }

    #[test]
    fn round_trips_typed_node_changes() {
        let bytes = fixture("circle-text.fig");
        let document = Document::open(&bytes).unwrap();
        let definition = document.schema.definition("NodeChange").unwrap();
        let mut encoded_any = 0usize;
        for (position, _) in document.index.records.iter().enumerate().take(24) {
            let id = crate::index::RecordId::from(position);
            let node = document.record(id).unwrap();
            let encoded = kiwi::to_message(&document.schema, definition, &node).unwrap();
            let decoded: model::NodeChange =
                kiwi::from_message(&document.schema, &encoded, 0, definition).unwrap();
            assert_eq!(decoded, node);
            assert_eq!(
                kiwi::to_message(&document.schema, definition, &decoded).unwrap(),
                encoded
            );
            encoded_any += 1;
        }
        assert!(encoded_any > 0);
    }

    #[test]
    fn reads_bare_legacy_canvases_and_their_thumbnail() {
        let schema = Schema::parse(&[0]).unwrap().encode().unwrap();
        let schema_deflated = container::deflate_raw(&schema);
        let message = [0u8];
        let mut canvas = container::write_canvas(
            Kind::Design,
            1,
            &schema_deflated,
            &message,
            Compression::Deflate,
        )
        .unwrap();
        canvas.extend_from_slice(&u32::try_from(PNG_SIGNATURE.len()).unwrap().to_le_bytes());
        canvas.extend_from_slice(PNG_SIGNATURE);
        let archive = FigArchive::read(&canvas).unwrap();
        assert_eq!(archive.kind, Kind::Design);
        assert_eq!(archive.version, 1);
        assert_eq!(archive.schema, schema);
        assert_eq!(archive.message, message);
        assert_eq!(archive.thumbnail_png.as_deref(), Some(PNG_SIGNATURE));
        assert_eq!(archive.meta_json, None);
        assert!(archive.images.is_empty());
    }

    #[test]
    fn refuses_damaged_inputs_without_panicking() {
        assert_eq!(FigArchive::read(b"not a fig").unwrap_err(), Error::NotFig);
        assert_eq!(FigArchive::read(b"fig-kiwi").unwrap_err(), Error::Truncated);
        let mut truncated = container::write_canvas(
            Kind::Design,
            101,
            &container::deflate_raw(&[0]),
            &[0],
            Compression::Deflate,
        )
        .unwrap();
        truncated.truncate(truncated.len() - 1);
        assert_eq!(FigArchive::read(&truncated).unwrap_err(), Error::Truncated);

        // A ZIP with only metadata entries holds no canvas.
        let mut zip = Vec::new();
        let mut writer = rawzip::ZipArchiveWriter::new(&mut zip);
        let (mut entry, config) = writer.new_file("meta.json").start().unwrap();
        let mut data = config.wrap(&mut entry);
        data.write_all(b"{}").unwrap();
        let (_, descriptor) = data.finish().unwrap();
        entry.finish(descriptor).unwrap();
        writer.finish().unwrap();
        assert_eq!(FigArchive::read(&zip).unwrap_err(), Error::NoCanvas);
    }

    #[test]
    fn refuses_zip_entries_that_inflate_past_their_declared_size() {
        let canvas = container::write_canvas(
            Kind::Design,
            101,
            &container::deflate_raw(&[0]),
            &[0u8; 128],
            Compression::Deflate,
        )
        .unwrap();
        let compressed = container::deflate_raw(&canvas);
        let mut crc = rawzip::Crc32::new();
        crc.update(&canvas);
        let mut zip = Vec::new();
        let mut writer = rawzip::ZipArchiveWriter::new(&mut zip);
        let (mut entry, _config) = writer
            .new_file("canvas.fig")
            .compression_method(rawzip::CompressionMethod::DEFLATE)
            .start()
            .unwrap();
        entry.write_all(&compressed).unwrap();
        entry
            .finish(rawzip::DataDescriptorOutput::new(crc.checksum(), 10))
            .unwrap();
        writer.finish().unwrap();
        assert_eq!(FigArchive::read(&zip).unwrap_err(), Error::TooLarge);
    }

    #[test]
    fn refuses_unsafe_or_duplicate_assets_and_bad_compression() {
        let bytes = fixture("slots.fig");
        let archive = FigArchive::read(&bytes).unwrap();
        for name in ["", ".", "..", "../evil", "a/b", "a\\b", "a:b", "a\0b"] {
            let mut bad = archive.clone();
            bad.images = vec![ArchiveAsset {
                name: String::from(name),
                data: vec![1],
            }];
            assert!(matches!(bad.write(), Err(WriteError::Archive(_))));
        }
        let mut duplicate = archive.clone();
        duplicate.images = vec![
            ArchiveAsset {
                name: String::from("same"),
                data: vec![1],
            },
            ArchiveAsset {
                name: String::from("same"),
                data: vec![2],
            },
        ];
        assert!(matches!(duplicate.write(), Err(WriteError::Archive(_))));

        let mut bad = archive;
        bad.images.clear();
        assert!(matches!(
            bad.write_with(Compression::ZstdLevel(99)),
            Err(WriteError::Compression(_))
        ));
    }
}
