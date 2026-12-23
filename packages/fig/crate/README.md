# open-pencil-fig

Reads and writes Figma `.fig`, `.jam`, and `.deck` files without a design editor: the canvas
inside the archive, an index over its Kiwi records that leaves their fields encoded, pages with
their component instances expanded into the layers they show, each layer's field values, and the
Kiwi encoder and archive writer.

Records decode through serde into Rust types generated from Figma's Kiwi schema
(`open_pencil_fig::model`), and a layer's fields are a typed `NodeChange`, read through its
accessors (`fields.name()`, `fields.fill_paints()`): it keeps the few fields every record sets
inline and the rest as a sorted list of the ones it sets. Fields a rule does not need are skipped
in the bytes, never decoded.

It is the Rust counterpart of the reader in [OpenPencil](https://github.com/open-pencil/open-pencil),
an open-source design editor, whose tests compare the two on every page of their fixtures.

```rust,no_run
let file = std::fs::read("design.fig")?;
let document = open_pencil_fig::Document::open(&file)?;
for page in 0..document.index.pages.len() {
    let expansion = document.expand_page(page).expect("the page exists");
    let values = document.properties(&expansion)?;
    for layer in expansion.occurrences.keys() {
        let fields = values.of(layer)?;
        println!("{:?}", fields.name());
    }
}
# Ok::<(), Box<dyn std::error::Error>>(())
```

## Limits

`FigArchive::read` and `Document::open` apply `Limits::default()`: at most 65,536 archive entries,
8 MiB schema, 256 MiB message, 512 MiB `canvas.fig`, 16 MiB thumbnail, 1 MiB `meta.json`, 128 MiB
per asset, and 512 MiB total decompressed bytes. Declared ZIP entry sizes are rejected before
inflation, overlapping entries are rejected, and Zstandard chunks decode through a bounded
streaming decoder in 64 KiB chunks. `FigArchive::read_with_limits`, `Document::open_with_limits`,
and `container::read_canvas_with_limits` take explicit `Limits`.

## Status

Expansion follows instances, swaps, component property assignments, and slot content, leaves out
an instance whose component would contain itself, and places each override on the layer it
addresses. A layer's fields are its component's under its own record, the values its component
properties bind, and the overrides its owners place, with instances' uniform scale, resize
constraints, saved sizes, and saved derived data applied in order. Each record is read as the
reader prepares it: references to library variables and styles name the records they resolve to,
and a record takes the fields of the styles it names, or shows detached from one Figma deleted.

Component loops are repaired across the document as Figma repairs them, deciding in saved order
which instance of a loop is left out.


## Writing

The crate can encode Kiwi values back to bytes and pack a complete `.fig`/`.jam`/`.deck` ZIP
archive. It has no `unsafe` code and no panics on invalid values: every failure is a `Result`.

```rust,no_run
use open_pencil_fig::{Compression, FigArchive, Schema, kiwi};

let bytes = std::fs::read("design.fig")?;
// Read the archive's parts: deflated schema, binary schema, message, thumbnail, meta.json,
// images, and videos. A bare legacy canvas is read too.
let archive = FigArchive::read(&bytes)?;
let schema = Schema::parse(&archive.schema)?;
let message_definition = schema.definition("Message").expect("a Figma schema has Message");

// Dynamic round-trip: decode the whole message into ordered fields, keeping every field the
// schema declares (including fields the typed model does not cover) and raw enum numbers.
let value = kiwi::value::decode_message(&schema, message_definition, &archive.message)?;
let reencoded = kiwi::value::encode_message(&schema, message_definition, &value)?;

// Or encode a typed `Serialize` value whose shape follows the schema (for example a
// `model::NodeChange`, or a custom message struct):
// let encoded = kiwi::to_message_named(&schema, "NodeChange", &node_change)?;

let mut rewritten = archive;
rewritten.message = reencoded;
let written = rewritten.write_with(Compression::Zstd)?; // level 3, Figma's default
# Ok::<(), Box<dyn std::error::Error>>(())
```

`Schema::encode` writes the binary schema (`archive.schema_deflated` is preserved on write when
non-empty). `container::write_canvas` builds a bare canvas for any `Kind` and compression
(`Compression::Zstd`, `Compression::ZstdLevel(-7..=4)`, or `Compression::Deflate`), and
`write_fig_archive` is the free-function form of `FigArchive::write_with`.

Boundaries of the writer:

- The typed serializer writes message fields in schema order; `kiwi::Value` preserves the wire
  order of a decoded message. A message field id the schema does not declare is rejected on read
  and write (`Error::Message` / `EncodeError::UnknownField`).
- Unknown enum numbers round-trip through `kiwi::Value::Enum(u32)`. The generated model's
  `Unlisted` variant carries only a name, so it encodes only a member the schema names.
- The writer builds the archive in memory; it does not stream large images or patch records in
  place. The archive writer writes `canvas.fig`, `thumbnail.png`, `meta.json`, `images/`, and
  `videos/`, rejects duplicate or unsafe asset names, and deflates `meta.json` like Figma does.
- `meta.json` is passed through as text and `thumbnail.png` as bytes; they are not generated or
  validated here. Converting to or from a scene graph stays outside this crate.
- Zstandard encoding uses `zrip-encode`, which supports levels `-7..=4`; Figma's default save
  level 3 is used when no level is given. Compression happens on the message chunk only, as in
  the TypeScript writer; the schema chunk is raw deflate.

The `exports` feature adds the raw functions a WebAssembly host calls; leave it off when
depending on the crate. The writer is always compiled, including in the WebAssembly build.


## License

MIT
