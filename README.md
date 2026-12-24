# OpenPencil

OpenPencil is an open-source design editor written in Rust with a native Slint interface. It opens,
edits, and saves `.fig`, `.jam`, `.deck`, `.pen`, and `.sketch` documents, stores a local design
library, renders documents on CPU and GPU, and connects AI agents through OpenCode ACP and an
embedded MCP server.

## Build and run

```sh
cargo run -p open-pencil-app --bin open-pencil-desktop --release
```

The headless CLI is built from `crates/open-pencil-cli`:

```sh
cargo run -p open-pencil-cli --release -- --help
```

On Linux the Slint, winit, and wgpu stack needs the development packages listed in
`.github/workflows/rust-rewrite.yml` (`fontconfig`, `xkbcommon`, Wayland/X11, and OpenGL/EGL
headers). The desktop app stores its library under the platform data directory; set
`OPEN_PENCIL_DATA_DIR` to use an explicit directory.

## Features

- **Documents and formats** — `.fig`/`.jam`/`.deck`, `.pen`, `.sketch`, `.drawio`/`.dio`, SVG
  import/export, PDF/PPTX/Markdown/HTML/CSS/Tailwind/JSX export, Mermaid and PSD/PSB import.
- **Editing** — frames, shapes, lines, text with inline editing and typography controls, pages,
  layers with collapse/expand, selection transforms, flex/grid auto layout, fills, strokes,
  gradients, undo/redo, command palette, and keyboard shortcuts.
- **Design system** — colors, fonts, variables and collections, components, and instances with
  creation, inspection, and editing from the design system panel.
- **Rendering** — CPU (`tiny-skia`) and GPU (`wgpu`) backends sharing one Slint device, persistent
  glyph atlas and image texture caches, runtime-selected SIMD kernels, and CPU fallback for
  advanced effects, paths, masks, and blends.
- **Material You interface** — Material 3 tonal palette with selectable accent seeds, light, dark,
  and system themes, rounded controls, twelve locales, and RTL support for Arabic.
- **AI** — OpenCode ACP sessions with streaming reasoning and tool cards, inline permission and
  elicitation cards, managed configuration, full tool access, audit logging, and a loopback MCP
  HTTP server that exposes live document tools to the agent.
- **Library and CLI** — redb-backed local library with projects and designs, headless CLI for
  inspection, analysis, linting, token extraction, rendering, conversion, and remote control.

## Workspace

| Path | Purpose |
| --- | --- |
| `crates/open-pencil-app` | Slint desktop application, controller, canvas, AI panel, i18n |
| `crates/open-pencil-editor` | Editor state, selection, tools, commands, history |
| `crates/open-pencil-graph` | Document arena, nodes, paints, effects, variables, components |
| `crates/open-pencil-layout` | Flex and grid layout on the Taffy fork |
| `crates/open-pencil-text` | Parley/Fontique shaping, layout, font catalog, layout cache |
| `crates/open-pencil-render` | Scene builder, CPU and GPU renderers, SIMD kernels, effects |
| `crates/open-pencil-io` | Document formats, importers, exporters, format registry |
| `crates/open-pencil-store` | Local library catalog, document files, settings, recovery |
| `crates/open-pencil-tools` | Headless tool registry and execution |
| `crates/open-pencil-cli` | Headless CLI |
| `crates/open-pencil-mcp` | MCP server over stdio and loopback HTTP |
| `crates/open-pencil-acp` | ACP client for `opencode` |
| `crates/open-pencil-protocol` | Loopback IPC and JSON-RPC/MCP framing |
| `crates/open-pencil-api` | Public Rust API facade |
| `crates/open-pencil-bench` | Performance and memory benchmarks |
| `packages/fig/crate` | `.fig` archive and Kiwi reader/writer |
| `packages/scene-graph/crate` | Shared color, variables, and binding primitives |
| `packages/html-engine/crate` | Blitz-based HTML/CSS engine |

## Checks

```sh
cargo fmt --all -- --check
cargo test --workspace
cargo clippy --workspace --exclude open-pencil --exclude open-pencil-html-engine \
  --exclude open-pencil-scene-graph --exclude open-pencil-fig-model-gen --all-targets -- -D warnings
cargo deny --manifest-path Cargo.toml --config deny.toml --workspace check
```

Several `.fig` and font fixtures are Git LFS objects; run `git lfs pull` before the full workspace
tests.

## License

The application and rewrite crates are GPL-3.0-only. The published format crates keep their own
licenses; see `LICENSE`, `LICENSES`, and `REUSE.toml`.
