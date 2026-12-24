# OpenPencil

Rust workspace with a Slint desktop application, headless CLI, MCP server, and ACP client.

Rules for one folder live in that folder's `AGENTS.md`; read this file and the owning guide
before changing files under a mapped path. Paths are repository-relative.

## Map

| Path | Owns | Guide |
| --- | --- | --- |
| `crates/open-pencil-app` | Slint desktop shell, controller, canvas integration, AI panel, i18n, integration tests | `crates/open-pencil-app/README.md` |
| `crates/open-pencil-graph` | Document arena, nodes, paints, effects, variables, components, snapshots | — |
| `crates/open-pencil-editor` | Editor state, selection, tools, commands, history | — |
| `crates/open-pencil-layout` | Flex and grid layout on the Taffy fork | — |
| `crates/open-pencil-text` | Shaping, layout, font catalog, layout cache | — |
| `crates/open-pencil-render` | Scene builder, CPU/GPU renderers, SIMD, glyph atlas, effects | — |
| `crates/open-pencil-io` | Format readers, writers, registry, limits | — |
| `crates/open-pencil-store` | Local redb catalog, document files, settings, recovery | — |
| `crates/open-pencil-tools` | Headless tool registry and execution | — |
| `crates/open-pencil-cli` | Headless CLI | — |
| `crates/open-pencil-mcp` | Stdio and loopback HTTP MCP server | — |
| `crates/open-pencil-acp` | OpenCode ACP client, policy, managed config, audit | — |
| `crates/open-pencil-protocol` | Loopback IPC and JSON-RPC/MCP framing | — |
| `crates/open-pencil-api` | Public Rust API facade | — |
| `crates/open-pencil-bench` | Benchmarks and memory checks | — |
| `crates/open-pencil` | crates.io re-export facade | — |
| `packages/fig/crate` | `.fig` archive, index, page expansion, Kiwi records | — |
| `packages/fig/model-gen` | Generates `packages/fig/crate/src/model.rs` from `packages/kiwi/src/fig/schema/fig.kiwi` | — |
| `packages/scene-graph/crate` | Shared color, variable, and binding primitives | — |
| `packages/html-engine/crate` | Blitz-based HTML/CSS engine | — |
| `packages/kiwi` | Kiwi schema and runtime reference | — |
| `packages/core/assets` | Bundled fonts used by the app and renderer tests | — |
| `tests/fixtures` | Shared LFS fixtures and format test inputs | — |
| `packaging/rust` | Draft Linux, macOS, and Windows packaging | `packaging/rust/README.md` |
| `.github/workflows` | CI for format, clippy, tests, benchmarks, and dependency policy | — |
| `assets/brand` | Canonical brand SVG artwork | — |

## Commands

- `cargo run -p open-pencil-app --bin open-pencil-desktop` — run the desktop app.
- `cargo test -p open-pencil-app --lib` — headless Slint UI and controller tests.
- `cargo test --workspace --exclude open-pencil --exclude open-pencil-html-engine --exclude open-pencil-scene-graph --exclude open-pencil-fig-model-gen` — CI test set.
- `cargo clippy --workspace --exclude open-pencil --exclude open-pencil-html-engine --exclude open-pencil-scene-graph --exclude open-pencil-fig-model-gen --all-targets -- -D warnings`.
- `cargo fmt --all -- --check`.
- `cargo deny --manifest-path Cargo.toml --config deny.toml --workspace check`.
- `git lfs pull` before full tests; several fixtures are LFS objects.

## Conventions

- Keep modules focused and typed; avoid `any`-style escape hatches and undocumented `unsafe`.
  SIMD kernels live behind runtime feature detection with scalar fallback in
  `crates/open-pencil-render/src/simd.rs`.
- All access to Slint's unstable WGPU API stays in `crates/open-pencil-app/src/canvas.rs`,
  `gpu_surface.rs`, and `build.rs`; the renderer accepts an external `wgpu::Device`/`Queue`.
- Slint renders `AppState` snapshots and calls `AppActions`; business logic lives in
  `controller.rs`, `session.rs`, and the Rust crates. UI tokens live in `ui/theme.slint`.
- Keep the shared `target/` directory bounded: `Cargo.toml` sets `debug = 0` and
  `incremental = false` for dev and test profiles, and `.cargo/config.toml` disables
  `CARGO_INCREMENTAL`.
- Do not add comments to generated code; document public items where the crate requires it.
- Renderer changes need focused tests; GPU-only features must fall back to CPU when unsupported
  (`FrameScene::requires_cpu`). Pixel-affecting changes need committed snapshots or visual checks.
- Lint UI code with the Slint compiler via `cargo check -p open-pencil-app`; update all twelve
  locale translations in `src/i18n/messages_ui.rs` when adding a UI message.
- `target/` must stay under 20 GB; use `cargo clean` when switching large profiles.
