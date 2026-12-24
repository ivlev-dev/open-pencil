# OpenPencil desktop user guide

## Library (Home)

The Home tab lists local projects and files on the left and recent files on the right.

- **Search** filters files across projects by name as you type.
- **Kind filter** (`All files`, `Design`, `Board`, `Slides`) narrows the list.
- **Grid / list** switches the recent files view; the choice is kept per session.
- **Design / Board / Slides** create a new file in the selected project (or in a new default
  project when the library is empty).
- **Open…** imports a document by path in the current build.
- Each file card has an actions menu with **Rename**, **Move to project**, and **Delete**.
- Project rows in the sidebar have hover actions for **Rename project** and **Delete project**;
  the `+` button creates a project.
- The theme buttons in the sidebar footer switch between light, system, and dark themes.
- **Settings** opens the interface-language picker. The interface is translated into English,
  Русский, العربية, Deutsch, Español, Français, Italiano, 日本語, 한국어, Polski, Português (Brasil),
  and 中文（简体）; Arabic switches the layout to right-to-left.

## Editor

The editor is divided into three resizable areas:

1. **Left panel** — file/assets switch, pages, and the layer tree.
2. **Canvas** — the document viewport with rulers and a floating tool bar.
3. **Right panel** — collaboration/preview row, properties tabs, inspector, and AI chat.

Drag the panel dividers to resize them. The left panel starts at 18% of the window and the right
panel at 256px; both are clamped to keep the canvas usable. Drag the divider between pages and
layers to change their split.

### Tools

Use the floating toolbar or keyboard shortcuts: select/move, scale, frame/section,
rectangle/line/ellipse, pen, text, sticky note, hand, comment, and insert icon/image. Drawing
shapes creates a layer on the current page. The active tool is highlighted with the accent color.
Some tools are still placeholders and show a hint instead of performing an action (see
`TODO.md`).

### Canvas

- Pan with the Hand tool, middle-mouse drag, `Space` + left-mouse drag, or the wheel/trackpad
  (two-finger scroll). `Ctrl/Cmd` + wheel zooms around the cursor; use the zoom menu in the
  properties tab row to zoom in/out, fit the page, pick 50%/100%/200%, and toggle pixel grid,
  snapping, rulers, minimap, cursors, design issues, and comments.
- The top and left rulers follow the viewport pan, zoom, and selection; the selected range is
  highlighted.
- Selected layers show an overlay with resize and rotation handles; dragging them changes the
  geometry and rotation, and the change is undoable.
- Press `Enter` on a selected text layer to edit its text inline. The canvas editor supports
  IME composition, selection and caret overlays,
  word-boundary hit testing, Enter for a new line, and Escape to finish. Typography changes from
  the inspector apply while editing.
- `Escape` clears the active tool first, then the selection.

### Inspector

Select a layer to edit its properties:

- **Position**: X/Y, rotation in degrees, alignment actions, duplicate/delete/grouping through the
  actions menu.
- **Layout**: width and height; auto-layout controls are applied through the layout tools.
- **Appearance**: visibility, opacity, corner radius, and read-only blend/corner smoothing fields
  until the full inspector lands.
- **Typography** for text layers: content, font family, italic, font size, weight, line height,
  letter spacing, and horizontal/vertical alignment.
- **Fill**: solid, linear, or radial fill; per-stop color/position, angle, and radial center/radius.
- **Stroke**: add/remove, color, width.
- **Effects** and **Export** header sections are present for upcoming effect/export controls.

With nothing selected the Design tab shows document-level sections: page background, variables,
components, statuses, document compression/color profile, and export.

### Rendering

The CPU canvas renderer draws image fills (PNG, JPEG, WebP with fill/fit/crop/tile modes and
adjustments), drop/inner shadows, layer and background blur, glass/noise/dither effects, masks,
blend modes, isolated opacity groups, and vector paths. Documents containing these features render
even where the inspector does not yet expose their controls; the GPU path renders a subset and
falls back to the CPU renderer for the rest.

### Pages and layers

- Page rows switch pages; the `+` button adds a page, and hover actions rename or delete a page.
  Page move, duplicate, and copy-between-pages commands exist in the editor session; their UI
  controls are still being wired.
- Layer rows show visibility and lock toggles on hover, component/slot markers where relevant,
  and selection follows the layer tree focus state.
- Hidden layers dim; locked layers keep their lock control visible.

### AI panel

The AI tab connects to the local `opencode acp` agent. Send a prompt to start a session, stop an
in-progress turn, and answer permission, mode, file-consent, and elicitation questions in the
inline question card in the AI panel. The transcript distinguishes user, assistant, reasoning, tool, and error messages.

### Command palette

Press `Ctrl/Cmd+K` to search and run commands: create files, open, save, undo/redo, duplicate,
delete, group/ungroup, z-order, zoom, theme switching, and return to the library. Use
`Up`/`Down` and `Enter`; `Escape` closes the palette.

## Keyboard shortcuts

- Tools: `V` select, `K` scale, `H` hand, `F`/`A` frame, `R` rectangle, `O` ellipse, `L` line,
  `T` text, `S` sticky, `Shift+S` section, `P` pen, `I` insert image/icon, `C` comment, `Z` zoom.
- Edit: `Ctrl/Cmd+S` save, `Ctrl/Cmd+Z` undo, `Ctrl/Cmd+Shift+Z` redo, `Ctrl/Cmd+D` duplicate,
  `Ctrl/Cmd+A` select all, `Ctrl/Cmd+G` group, `Ctrl/Cmd+Shift+G` ungroup, `Ctrl/Cmd+]` bring to
  front, `Ctrl/Cmd+[` send to back, `Enter` inline text edit on a text layer,
  `Delete`/`Backspace` delete selection.
- View: `+`/`=` zoom in, `-` zoom out, `0` fit view.
- `Ctrl/Cmd+K` command palette; `Escape` cancel/clear.

## CLI, MCP, and remote control

The headless CLI `open-pencil` inspects, converts, renders, lints, and analyzes files without the
app:

```sh
open-pencil info design.fig --json
open-pencil tree design.fig --depth 2
open-pencil find design.fig "Button" --json
open-pencil query design.fig "//FRAME[@width>100]" --json
open-pencil analyze design.fig --what all --json
open-pencil lint design.fig --json
open-pencil tokens design.fig --json
open-pencil variables design.fig --json
open-pencil libraries design.fig --json
open-pencil render design.fig -o design.png --page 0
open-pencil convert design.fig -o design.svg
open-pencil tool set_fill --input design.fig --args '{"id":"...","color":"#4f6bff"}'
open-pencil documents --data-dir ./data --json
open-pencil settings --data-dir ./data get ui.theme
```

The CLI reads `.fig`, `.jam`, `.deck`, SVG, `.pen`, `.sketch`, `.drawio`/`.dio` (including
embedded PNG/SVG exports), and Mermaid diagrams. `open-pencil-io` also handles Markdown/`DESIGN.md`
and spec bundle archives and exports PDF, draw.io, and Markdown (the CLI `convert` infers those
output formats from the extension; Markdown input goes through the IO API). `open-pencil mcp`
serves the MCP tools over stdio; the `open-pencil-mcp` crate also provides a loopback-only HTTP MCP
server with bearer-token authentication, resources, prompts, progress, and cancellation.

`open-pencil remote` talks to a running app over the loopback IPC transport (`open-pencil-protocol`):
`ping`, `info`, `tree`, `selection`, `select`, `tool`, `undo`, `redo`, and `save`. Address and
token resolve from `--addr`/`--token`, `OPEN_PENCIL_IPC_ADDR`/`OPEN_PENCIL_IPC_TOKEN`, or the
discovery file (`OPEN_PENCIL_IPC_DISCOVERY`, default `open-pencil-ipc.json` in the system temp
directory). `remote ping` needs no token. The desktop app's IPC server is not started in this
build yet; see `migration.md`.

## Data

Documents live in the local OpenPencil library. Set `OPEN_PENCIL_DATA_DIR` to point the app and
CLI at an isolated data directory. Saves are atomic and protected by a per-document lock; the
catalog keeps a recovery journal for interrupted writes.
