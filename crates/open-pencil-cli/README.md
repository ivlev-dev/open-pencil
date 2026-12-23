# open-pencil-cli

Headless command-line interface for OpenPencil documents and the local library.

```sh
cargo run -p open-pencil-cli -- --help
```

## Commands

- `version`, `info [--json]` — build and protocol metadata.
- `tree <input> [--page ...] [--depth N] [--json]` — page/layer tree.
- `node <input> --id <id> [--json]` — full properties of one node.
- `find <query> [--input <file|->] [--kind ...] [--page ...] [--limit N] [--json]` — search nodes.
- `query <input> <expression> [--page ...] [--limit N] [--json]` — XPath-like queries:
  `//KIND`, `//KIND[@name='...']`, `//KIND[@width>100]`, nested `/` and `//`, supported attributes
  `name`, `kind`, `id`, `width`, `height`, `x`, `y`, `rotation`.
- `tool <name> [--args '<json>'] [--input <file|->] [--json]` — call any registered headless tool.
- `export <input> -o <output> [--format png|svg|html|css|tailwind|jsx|tailwind-jsx|fig|jam|deck|pdf|pptx|lottie|dotlottie|md|dtcg|spec-bundle|spec-bundle-json]`
  — export a document. The format is inferred from the output extension when omitted; `.json`
  output requires an explicit `--format` (`lottie`, `dtcg`, or `spec-bundle-json`), while
  `.spec.json` selects spec bundle JSON and `.spec-bundle` selects the ZIP archive.
  Optional flags: `--page`/`--pages` (PNG, SVG, PDF), `--scale`, `--node`, `--background`,
  `--padding`, and PDF-only `--compress` and `--title`. Binary and archive outputs are written
  verbatim to a file or `-` stdout.
- `render <input> -o <output.png> [--page ...] [--scale N] [--background ...]`.
- `convert <input> -o <output> [--format ...] [--page ...] [--pages ...] [--scale N] [--node ID]
  [--background ...] [--padding N] [--compress] [--title ...]` — convert between supported formats.
  Outputs: `fig`, `jam`, `deck`, `svg`, `png`, `pdf`, `pptx`, `lottie`, `dotlottie`, `md`, `dtcg`,
  `spec-bundle` (ZIP), and `spec-bundle-json`. PDF and PPTX are export-only and are rejected with
  exit code `2` as inputs.
- `documents [--data-dir DIR] [--project NAME_OR_ID] [--json]` — list local library projects/files.
- `recent [--data-dir DIR] [--limit N] [--json]` — list recently opened designs, newest first.
- `bundle [--data-dir DIR] [--json] export <project> -o <file|->` — export a project and its designs
  as a portable ZIP bundle; `bundle import <file|->` imports a bundle, remapping colliding ids.
- `thumbnails [--data-dir DIR] [--json] generate [--project ...] [--design ...] [--size N]` —
  generate or regenerate cached PNG thumbnails for saved designs;
  `thumbnails cleanup [--max-bytes N]` removes temporary, orphaned, and oversized thumbnails.
- `settings [--data-dir DIR] [--json] [get KEY | set KEY VALUE]` — read/update catalog settings
  (`ui.theme`, `ui.last_project`, `ui.last_opened_design`).
- `variables <input> [--json]` — variable collections, modes, values, and aliases.
- `tokens <input> [--page ...] [--json]` — colors, typography, radii, gaps, and paddings.
- `libraries <input> [--json]` — published components, component sets, and instances, plus
  external library references found in node `plugin_data`, `source.raw`, and unresolved instances.
  Full `.fig` `enabledLibraries` bindings are not represented in the Rust document graph yet.
- `analyze <input> [--page ...] [--what all|colors|typography|spacing|clusters|overlaps] [--limit N]
  [--threshold N] [--grid N] [--json]` — deterministic document analysis:
  color usage and similar-color clusters, typography styles and family/size/weight counts,
  auto-layout gaps/paddings with grid compliance, repeated structural clusters, and intersecting
  sibling bounding boxes with area and ratio.
- `lint <input> [--page ...] [--limit N] [--json]` — basic design checks.
- `tools [--json]` — list registered headless tools and schemas.
- `remote [--addr ADDR] [--token TOKEN] [--json] <ping|info|tree|selection|select|tool|undo|redo|save> ...` —
  control a running app over loopback IPC:
  - `remote ping` checks liveness without a token.
  - `remote info`, `remote tree [--page ...] [--depth N]`, `remote selection`, `remote undo`,
    `remote redo`, `remote save` read or mutate live app state.
  - `remote select <ids...>` replaces the selection.
  - `remote tool <name> [--args '<json>']` invokes a registered headless tool in the app.
  - `--addr`/`--token` override `OPEN_PENCIL_IPC_ADDR`/`OPEN_PENCIL_IPC_TOKEN`; when omitted,
    connection details are read from the app discovery file (override its path with
    `OPEN_PENCIL_IPC_DISCOVERY`). With `--json`, the response result is printed as JSON.
- `mcp [--root DIR] [--file FILE] [--max-message-bytes N] [--disabled-tool NAME]...` — stdio MCP server.
- `eval` — reserved; the headless CLI has no JS runtime.

Inputs are `.fig`, `.jam`, `.deck`, `.svg`, `.pen`, `.sketch`, `.drawio`/`.dio` and embedded
draw.io PNG/SVG exports, `.mmd`/`.mermaid` diagrams, Markdown/DESIGN.md, spec bundles (ZIP or
JSON), Lottie JSON, dotLottie `.lottie`, and DTCG `.design-tokens`. `-` reads stdin where
supported; input format detection uses the file extension first and then content detection.

Errors that concern arguments, unknown tools, invalid JSON, malformed queries, or an unavailable or
invalid remote IPC endpoint are reported in a JSON-RPC-like format on stderr with exit code `2`;
other execution errors exit with `1`.
