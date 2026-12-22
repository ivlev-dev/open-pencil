# open-pencil-io

Document formats and IO for the OpenPencil rewrite. This stage converts the canonical
`.fig`/`.jam`/`.deck` archive family between bytes and `open-pencil-graph::Document`, and rejects
other formats explicitly until their readers/writers are added.

## Public API

```rust
use open_pencil_io::{DocumentFormat, IoError, IoLimits, IoRegistry};

let document = open_pencil_io::from_fig_bytes(&bytes)?; // detects .fig/.jam/.deck
let bytes = open_pencil_io::to_fig_bytes(&document)?;   // kind follows Document::kind()

let registry = IoRegistry::new();
let archive = registry.write_archive(&document)?;      // FigArchive
let deck = registry.write_document_as(&document, DocumentFormat::Deck)?;
# Ok::<(), IoError>(())
```

Free functions:

- `read_document(bytes)`, `read_document_with_limits(bytes, limits)`,
  `from_fig_bytes`, `from_fig_bytes_with_limits`
- `read_document_with_format(bytes, format)`,
  `read_document_with_format_and_limits(bytes, format, limits)`
- `write_document(&document)`, `write_document_with_limits(&document, limits)`,
  `to_fig_bytes`, `to_fig_bytes_as(&document, format)`
- `fig_archive_to_document(&archive)`, `fig_archive_to_document_with_limits`,
  `document_to_fig_archive(&document)`, `document_to_fig_archive_with_limits`
- `DocumentFormat` (`FigFormat` alias): `from_path`, `from_extension`, `detect`, `extension`,
  `fig_kind`, `document_kind`, `is_supported`
- `IORegistry`: `read_document`, `read_document_with_format`, `read_reader`,
  `read_path_bytes`, `write_document`, `write_document_as`, `write_archive`, `write_archive_as`
- `IoLimits`: configurable input/output/decompressed-size, asset, node, page, depth, string,
  style-entry, plugin-entry, and record budgets
- `IoError` (`IOError` alias): typed `thiserror` errors; no document contents are embedded

Unsupported formats (`.pen`, `.sketch`, `.drawio`, `.svg`, `.pdf`, `.pptx`, `.lottie`, `.html`,
`.md`, …) are detected by extension or magic and return `IoError::UnsupportedFormat(format)`.

## What is converted into `Document`

Each live `NodeChange` reachable from a `CANVAS` record (including Figma's internal-only canvas,
marked in the page's `SourceMetadata.raw` with `internal_only: true`) becomes one graph node in
`saved order` (`parentIndex.position` lexicographic order):

- kind mapping (frames stored as groups, component sets, specs, text paths, symbols, instances,
  shapes, connectors, sticky notes, shape-with-text, slides/slide rows/slide grids);
- name, visibility, locks, opacity, blend mode;
- size and transform matrix (translation, rotation, mirroring approximated by rotation because the
  graph transform has no skew/flip fields);
- corner radii (uniform and per-corner);
- fills and strokes: solid, linear and radial gradients (stops, opacity, gradient geometry derived
  from the affine paint transform), and image paints (content hash and scale mode); stroke weight,
  alignment, caps, joins and dash patterns;
- effects: drop shadow, inner shadow, layer/background blur;
- text payload: characters, font family, size, weight/slant (from saved font metadata or the face
  name), letter spacing, line height, horizontal/vertical alignment and auto-resize;
- auto-layout parameters (mode, spacing, padding, alignment, wrap, sizing);
- component references (`symbolData.symbolID` resolved to a graph `NodeId` when the component is in
  the document; components of a component set get `component_set_id`);
- plugin data entries (mapped as `"<pluginID>\u{001f}<key>" -> string`);
- `documentKind` from the canvas header, and the document name from `meta.json`'s `file_name`.

Every graph node also carries its original Kiwi record bytes and GUID string in `SourceMetadata`
(`format = "fig"`, `external_id = "session:local"`, `raw = { "record": base64 }`). The first page's
raw metadata additionally stores the Kiwi schema, non-record message fields, archive metadata,
thumbnail, images, videos and non-layer records (document root, variables, styles) as base64 so a
writer can pass them through unchanged.

## What is written

`document_to_fig_archive` / `write_document` rebuilds a valid Kiwi `Message`:

- all graph nodes are written from their preserved records; a field is re-encoded from the graph
  only when it differs from what was read, so untouched unknown fields and rich source structures
  pass through;
- node GUIDs, `parentIndex` GUIDs and sibling order keys are updated from the graph tree;
- newly created nodes/pages receive deterministic fresh GUIDs and generated order keys;
- preserved schema, message fields (`blobs`, …), `meta.json` (with `file_name` updated),
  `thumbnail.png`, `images/`, `videos/` and static records are carried over;
- export as `.jam`/`.deck` uses the matching canvas header kind (`Board`/`Slides`), either from
  `Document::kind()` or an explicit `DocumentFormat`;
- documents created in memory without source metadata use the embedded Kiwi schema in
  `assets/fig_schema.bin`.

## Limits and safety

Every read is bounded by `IoLimits` (defaults: 512 MiB input/output, 256 MiB Kiwi message, 8 MiB
schema, 1 MiB `meta.json`, 16 MiB thumbnail, 128 MiB per asset, 512 MiB total assets, 2,000,000
nodes, 10,000 pages, depth 256, 16 MiB strings, 4,096 style/plugin entries, 2,000,000 records).
Duplicate GUIDs, parent cycles, shared children, invalid hierarchy (children under a leaf kind)
and oversized payloads fail with typed errors; non-finite geometry and out-of-range scalar values
are sanitized to valid defaults so an untrusted file never produces an invalid document. No
production code panics, unwraps, or uses `unsafe`.

## Known limitations

- Not yet implemented formats (`.pen`, `.sketch`, `.drawio`, SVG/PDF/PPTX/Lottie/HTML/Markdown)
  return `UnsupportedFormat`.
- Graph model has no skew, horizontal/vertical flip, vector network, layout grids, variables,
  constraints, prototype/motion or slide transitions; those fields are not exposed as typed graph
  fields, but are preserved verbatim in `SourceMetadata.raw` and written back when the node is not
  edited.
- Paint kinds other than solid/linear/radial/image (angular/diamond gradients, video, pattern,
  noise, custom shader, emoji) are omitted from the typed `fills`/`strokes` list; they still survive
  in the preserved raw record as long as fills/strokes are not edited.
- Effects other than shadows and blurs (glass, noise, texture, repeat, custom) are omitted from
  typed `effects` and preserved raw the same way.
- Text ranges/style runs, list/paragraph spacing, text cases/decorations and derived glyph layout
  are preserved in the raw record when the text is unchanged; editing a text payload rewrites the
  basic payload and drops saved derived glyph data. Letter-spacing/line-height percentages are
  converted to pixels using the font size.
- Instances are stored as records, not expanded into materialized occurrences; component
  references resolve to component records present in the document (including the internal canvas).
- Gradients keep their exact source transform when untouched; editing gradient geometry rewrites a
  linear/radial approximation from the graph's `from`/`to` or `center`/`radius`.
- Document-level raw metadata is anchored on the first page; deleting that page before writing
  drops the preserved schema/archive extras and makes the writer fall back to the embedded schema.
- `REMOVED`-phase records are not indexed by `open-pencil-fig` and are not written back.
- `SourceMetadata.raw` stores base64 of original records, so serialized document snapshots include
  that passthrough payload.
