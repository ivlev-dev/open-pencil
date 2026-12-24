# Rust + Slint workspace

The Rust rewrite of OpenPencil lives in these crates. The desktop shell is
[`open-pencil-app`](open-pencil-app/README.md); its user guide and migration notes are in
[`crates/open-pencil-app/docs`](open-pencil-app/docs/user-guide.md).

| Crate | Purpose |
| --- | --- |
| `open-pencil-graph` | Document arena, nodes, paints (solid/gradients/images/mesh/shader), effects, transforms, variables, components/instances/slots/variants/behaviours, transactions, change sets, undo snapshots |
| `open-pencil-editor` | Editor state, commands, selection, pages, properties, variables, components, viewport/history |
| `open-pencil-layout` | Flex/grid auto layout over the Taffy fork, constraints, absolute positioning, baseline alignment, incremental invalidation |
| `open-pencil-text` | Parley/Fontique shaping and layout, glyph runs, metrics, hit testing, selection, ellipsis/max lines |
| `open-pencil-render` | Backend-neutral scene, CPU (`tiny-skia`) and GPU (`wgpu`) rendering, PNG/JPEG/WebP decoding, image paints and adjustments, effects, masks, blend modes, vector paths, PNG output |
| `open-pencil-io` | `.fig`/`.jam`/`.deck`, `.pen`, `.sketch`, `.drawio`/`.dio`/`.drawio.png`/`.drawio.svg`, Mermaid, Markdown/`DESIGN.md`, HTML/CSS/Tailwind/JSX, SVG/PDF/PPTX/Lottie export, format registry and limits |
| `open-pencil-store` | Local redb catalog, atomic document files, locking, recovery, settings, thumbnails |
| `open-pencil-tools` | Typed headless tool registry, JSON schemas, validation, execution, limits |
| `open-pencil-cli` | Headless CLI: inspect, tree/node, find, query, analyze, lint, tokens, variables, libraries, documents, settings, tool, render/export/convert, remote, MCP |
| `open-pencil-mcp` | MCP server over stdio and loopback HTTP: tools, resources, prompts, progress, cancellation, file-access policy |
| `open-pencil-protocol` | Loopback IPC transport with discovery file/token, JSON-RPC, MCP wire DTOs and bounded framing |
| `open-pencil-acp` | ACP client for `opencode`: sessions, questions, policy, managed config, audit log |
| `open-pencil-api` | Public Rust API facade over editor/document snapshots and bytes |
| `open-pencil-script` | Optional scripting runtime entry point (reserved; no JS runtime yet) |
| `open-pencil-app` | Slint desktop shell, controller, inline text editing, i18n, canvas renderer |
| `open-pencil-bench` | Performance and memory benchmarks: synthetic `.fig` create/write/open, layout, PNG/SVG export, vector effects, CLI startup, ACP streaming, leak checks |
| `open-pencil` | crates.io re-export facade for the published crates |

## Build, test, and lint

```sh
cargo test --workspace
cargo fmt --all -- --check
cargo clippy --workspace --exclude open-pencil --exclude open-pencil-html-engine \
  --exclude open-pencil-scene-graph --exclude open-pencil-fig-model-gen --all-targets -- -D warnings
cargo deny --manifest-path Cargo.toml --config deny.toml --workspace check
```

Several `tests/fixtures/*.fig` and font fixtures are Git LFS pointers unless `git lfs pull` has
been run. The desktop headless tests use Slint's software testing backend, so they need no display;
`open-pencil-render` GPU tests fall back to skipping when no headless adapter is available.
`open-pencil-app` compiles the Slint UI from `ui/app.slint`; on Linux it needs fontconfig, X11,
Wayland, and GL development headers (see `.github/workflows/rust-rewrite.yml`).

The rewrite crates are checked by `.github/workflows/rust-rewrite.yml` on Linux, Windows, and
macOS when their sources or shared inputs change. Packaging drafts live in
[`packaging/rust`](../packaging/rust/README.md).
