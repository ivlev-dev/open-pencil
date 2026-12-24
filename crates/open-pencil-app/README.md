# OpenPencil desktop (Rust + Slint)

Native desktop rewrite of OpenPencil: the document graph, editor, renderer, format IO, local
library, tools, CLI, MCP server, and ACP agent client are Rust crates; the application shell is
Slint with design tokens taken from the Vue/Tailwind master.

## Build and run

```sh
cargo run -p open-pencil-app --bin open-pencil-desktop
cargo test -p open-pencil-app
cargo test --workspace
```

`open-pencil-app` builds the Slint UI through `crates/open-pencil-app/build.rs` and uses
`packages/core/assets/InterVariable.ttf` for the interface font. The headless CLI lives in
`open-pencil-cli` (`open-pencil --help`); the MCP stdio server is implemented by `open-pencil-mcp`
and exposed through `open-pencil mcp`. On Linux, compiling the
Slint/winit/wgpu stack needs fontconfig, X11, Wayland, and GL development headers (the list is in
`.github/workflows/rust-rewrite.yml`). App tests run headless through Slint's
`i-slint-backend-testing` software backend and need no display.

```sh
cargo fmt --all -- --check
cargo clippy --workspace --exclude open-pencil --exclude open-pencil-html-engine \
  --exclude open-pencil-scene-graph --exclude open-pencil-fig-model-gen --all-targets -- -D warnings
cargo deny --manifest-path Cargo.toml --config deny.toml --workspace check
```

## Architecture

| Crate | Responsibility |
| --- | --- |
| `open-pencil-graph` | Document arena, nodes, paints (solid/gradients/images/mesh/shader), effects, transforms, variables, components/instances/slots/variants/behaviours, transactions, undo snapshots |
| `open-pencil-editor` | Selection, tools, commands, pages, properties, components, variables, history |
| `open-pencil-layout` | Flex/grid auto layout over the Taffy fork, constraints, sizing, baseline alignment |
| `open-pencil-text` | Parley/Fontique text shaping, layout, glyph runs, hit testing, font resources |
| `open-pencil-render` | Frame scenes, CPU (`tiny-skia`) and GPU (`wgpu`) rendering, images, effects, masks, blend modes, paths, PNG output |
| `open-pencil-io` | `.fig`/`.jam`/`.deck`, `.pen`, `.sketch`, `.drawio`/`.dio` and embedded exports, Mermaid, Markdown/`DESIGN.md`/spec bundles, HTML/CSS/Tailwind/JSX, SVG, PDF export, limits |
| `open-pencil-store` | Local library catalog (redb), atomic document files, recovery, settings, thumbnails |
| `open-pencil-tools` | Typed tool registry, schemas, limits, headless tool execution |
| `open-pencil-cli` | Headless CLI: tree/node/find/query, analyze/lint/tokens/variables/libraries, documents/settings, render/export/convert, tool, remote, MCP |
| `open-pencil-mcp` | MCP server over stdio and loopback HTTP with tools, resources, prompts, progress, cancellation, and file policy |
| `open-pencil-protocol` | Loopback IPC transport with discovery/token, JSON-RPC framing, MCP/ACP wire helpers |
| `open-pencil-acp` | ACP client for opencode: sessions, permissions, elicitation, managed config, audit log |
| `open-pencil-app` | Slint shell, `AppState`/`AppActions` bridge, controller, workers, editor session, i18n, inline text editing |
| `open-pencil-script` / `open-pencil-api` | Public API facade over editor/document; scripting runtime entry point (reserved) |

The app keeps business logic in Rust. Slint renders `AppState` snapshots and forwards user input
through `AppActions`; `controller.rs` owns the active editor, library core or worker, canvas
renderer, locale, and ACP question queue. UI components live in `crates/open-pencil-app/ui` and
use the canonical tokens in `ui/theme.slint`; the icons are Lucide SVGs in `ui/assets/icons`.
The translation catalog covers 12 locales (en, ru, ar, de, es, fr, it, ja, ko, pl, pt-BR, zh-CN)
with Arabic RTL layout.

## Interface

- `ui/home.slint`: library sidebar, recent files grid/list, search, kind filter, document actions,
  settings and interface-language picker.
- `ui/editor.slint`: resizable workspace (pages/layers, canvas with rulers and floating toolbar,
  properties tabs, zoom menu, design inspector, AI panel, dialogs).
- `ui/canvas_view.slint`: canvas viewport, selection resize/rotation handles, inline text editor,
  rulers and toolbar overlays.
- `ui/question_dialog.slint`: inline ACP permission/elicitation/mode/file-consent card shown in the AI panel.
- `ui/tab_bar.slint`: Home and document tabs.
- `ui/command_palette.slint`: `Ctrl/Cmd+K` command search and run.
- `ui/components/`: `app_button`, `icon_button`, `text_field`, `menu`, `dialog`, `snackbar`,
  `tooltip`, `tabs`, `segmented_control`, `list_item`, `splitter`, `design_card`.

Design tokens (`ui/theme.slint`) match the master application's dark/light palette, radii,
spacing, control heights, typography, shadows, and motion durations. Motion is disabled when
`Theme.reduced-motion` is set.

Current editor capabilities include drawing frames, shapes, lines, text, sticky notes, and sections;
selection move/resize/rotate with overlay handles; pages rename/move/duplicate/delete; flex/grid
auto layout with constraints; inline canvas text editing with IME, selection/caret overlays, and
word-boundary hit testing; typography controls (family, italic, size, weight, line height, letter
spacing, horizontal/vertical alignment); solid/linear/radial fills with stops and gradient
geometry; stroke color/width; undo/redo; and a command palette. The CPU renderer draws images
(PNG/JPEG/WebP), effects (shadows, blurs, glass/noise/dither), masks, blend modes, isolated
opacity groups, and vector paths; the GPU path covers a subset and falls back to CPU where needed.
The design system panel collects and edits document colors, fonts, variables and collections,
and components. Full UI editors for effects, prototypes, motion, and code/export panels remain in
progress (`TODO.md`).

## CLI, MCP, and remote IPC

```sh
cargo run -p open-pencil-cli -- analyze design.fig --what all --json
cargo run -p open-pencil-cli -- lint design.fig --json
cargo run -p open-pencil-cli -- tokens design.fig --json
cargo run -p open-pencil-cli -- libraries design.fig --json
cargo run -p open-pencil-cli -- documents --data-dir ./data
cargo run -p open-pencil-cli -- remote ping
cargo run -p open-pencil-cli -- mcp --root . --file design.fig
```

The CLI reads `.fig`, `.jam`, `.deck`, SVG, HTML, JSX, `.pen`, `.sketch`, `.drawio`/`.dio`
(including embedded PNG/SVG exports), and Mermaid diagrams; `open-pencil-io` also handles
Markdown/`DESIGN.md` and spec bundle archives and exports PDF, draw.io, Markdown, HTML, CSS,
Tailwind, and JSX (the CLI `convert` infers those output formats from the extension; Markdown
input goes through the IO API). `open-pencil-mcp` serves
stdio from the CLI and a loopback-only HTTP server with bearer-token authentication from the
library (`McpHttpServer`), including resources, prompts, progress, and cancellation.
`open-pencil-protocol` implements loopback IPC with a private discovery file and token; the CLI
`remote` commands (`ping`, `info`, `tree`, `selection`, `select`, `tool`, `undo`, `redo`, `save`)
use it. The desktop app does not start its IPC server yet; see `docs/migration.md`.

## Keyboard shortcuts

- `V` select, `K` scale, `H` hand, `F`/`A` frame, `R` rectangle, `O` ellipse, `L` line, `T` text,
  `S` sticky, `Shift+S` section, `P` pen, `I` insert image/icon, `C` comment, `Z` zoom.
- `Ctrl/Cmd+S` save, `Ctrl/Cmd+Z` undo, `Ctrl/Cmd+Shift+Z` redo, `Ctrl/Cmd+D` duplicate,
  `Ctrl/Cmd+A` select all, `Ctrl/Cmd+G` group, `Ctrl/Cmd+Shift+G` ungroup, `Ctrl/Cmd+]` bring to
  front, `Ctrl/Cmd+[` send to back, `+`/`-` zoom, `0` fit view.
- `Enter` on a selected text layer starts inline canvas editing; `Escape` commits or clears the
  active tool or selection; `Delete`/`Backspace` deletes the selection.
- `Ctrl/Cmd+K` opens the command palette.

## Data and configuration

By default the app stores its library under the platform data directory resolved by
`open-pencil-store`. Set `OPEN_PENCIL_DATA_DIR` to use an explicit directory (tests and isolated
runs). The store keeps a redb catalog and per-document files with atomic writes, locking, and
recovery journal. The interface language is stored with the app settings; Arabic switches the
layout direction to RTL.

## Packaging

Draft Linux/macOS/Windows packaging templates and scripts live in
[`packaging/rust`](../../packaging/rust/README.md). They are not yet wired into the release
workflow.

## Documentation

- [User guide](docs/user-guide.md)
- [Migration notes](docs/migration.md)

## Migration status

Current parity work is tracked in `TODO.md` at the repository root. The Slint interface has the
canonical OpenPencil components, Home, editor shell, inspector, tab bar, dialogs, toasts, and
inline question card, and an embedded loopback MCP server for live AI tools; the remaining functional gaps are the checklist items in `TODO.md`.
