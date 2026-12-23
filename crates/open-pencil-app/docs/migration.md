# Migrating from the Vue/Tauri app to the Rust + Slint app

The Rust rewrite keeps the same library data directory and `.fig` family file format, so
existing projects and documents can be opened without conversion. The two apps can run side by
side during the migration; only one process should write the same data directory at a time.

## What is the same

- Library layout: projects group `.fig`, `.jam`, and `.deck` documents in the local redb catalog.
- File formats: `.fig`, `.jam`, `.deck` read/write and SVG import/export use the shared Rust
  crates. The Rust IO layer also reads `.pen`, `.sketch`, `.drawio`/`.dio` (including embedded
  PNG/SVG exports), Mermaid diagrams, Markdown/`DESIGN.md`, HTML/CSS/Tailwind, and JSX; it
  exports PDF, Markdown/`DESIGN.md`, HTML/CSS/Tailwind/JSX, and spec bundle archives.
- Tools and protocol: headless tools, MCP stdio/Loopback HTTP, CLI inspection/analysis/export,
  and ACP question flows are reimplemented in Rust with the same JSON-RPC/MCP wire version.
- Interface design: the Slint UI uses the master OpenPencil design tokens (colors, radii,
  controls, typography, spacing, shadows, motion). `ui/theme.slint` is the single token source.
- Localization: the interface has 12 locales with Arabic RTL layout and a language picker in
  Settings.

## What behaves differently

- The desktop shell is Slint instead of Tauri; system menu/tray/file dialog integration, single
  instance, deep links, and OS updates are being completed. Where the old app used a browser menu
  bar, the new app keeps the same actions in the left AppMenu row, command palette, and keyboard
  shortcuts.
- Inline canvas text editing with IME and selection/caret overlays, resize/rotation handles,
  pages management, flex/grid auto layout, and typography/fill/stroke inspector controls are
  implemented. Full UI editors for effects, image fills, variables, prototypes, motion, code,
  lint, and export remain in `TODO.md` and are not all carried over yet.
- The CPU canvas renderer covers images, shadows/blurs, masks, blend modes, isolated opacity
  groups, and vector paths; the GPU renderer covers a subset and falls back to CPU. P3/wide-gamut
  color management, SkSL shader translation, and full GPU parity remain open.
- AI runs through the Rust ACP client (`opencode acp`) with native permission/elicitation
  dialogs, managed OpenCode configuration, and an audit log; the old app's provider settings and
  remote AI tool configuration are not all carried over yet.
- The CLI `remote` commands and the loopback IPC transport exist in `open-pencil-protocol` and
  `open-pencil-cli`, but the desktop app does not start its IPC server yet. The MCP loopback HTTP
  server exists in `open-pencil-mcp`; the CLI `mcp` command currently serves stdio.
- `open-pencil-script` is a reserved entry point without a JavaScript runtime; the CLI `eval`
  command is not implemented.
- Draft packaging for Linux, macOS, and Windows lives in `packaging/rust/` and is not yet part of
  the release pipeline. How to build and test the rewrite crates is described in
  `crates/README.md` and `crates/open-pencil-app/README.md`.
- The Vue SDK packages and Tauri shell remain in the repository for reference and for the old
  app until the final cutover item in `TODO.md` is completed.

## Running both

Old app (from the repository root):

```sh
bun install
bun run dev
```

New app:

```sh
cargo run -p open-pencil-app --bin open-pencil-desktop
```

Point both at a copy of the data directory with `OPEN_PENCIL_DATA_DIR` while comparing behavior.
Headless checks are available through `open-pencil-cli`, for example:

```sh
cargo run -p open-pencil-cli -- documents --json
cargo run -p open-pencil-cli -- tools --json
cargo run -p open-pencil-cli -- find <file.fig> "Button" --json
cargo run -p open-pencil-cli -- analyze <file.fig> --json
cargo run -p open-pencil-cli -- lint <file.fig> --json
```

Run `git lfs pull` before the Rust test suite: several `.fig` and font fixtures are LFS objects.

## Reporting parity gaps

Add concrete missing behaviors to `TODO.md` under the matching section. Before the final
cutover, run the visual screenshot tests (`OPEN_PENCIL_SNAPSHOT_DIR=... cargo test -p
open-pencil-app`), the workspace tests, `cargo fmt --all -- --check`, clippy with warnings denied,
and `cargo deny --manifest-path desktop/Cargo.toml check`, then the parity checklist in `TODO.md`
section 8.
