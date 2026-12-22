# .fig Reader Architecture

The reader interprets Figma source records into independently editable scene occurrences.
One reader serves the application, CLI, MCP, and worker paths; the earlier importer and its
repair pipeline are gone.

::: warning Implementation status
The reader is the only import path: synchronous parsing, the document worker, page population,
recovery, export, and clipboard paste all use it, and the previous importer is removed.
Corpus-wide fidelity (export still reassigns node identities and drops some raw text metadata)
and performance acceptance remain unfinished. The diagram describes responsibilities, not a
claim of complete Figma parity.
:::

```mermaid
flowchart TD
  Archive[FIG archive and resources] --> Sources[Indexed source records]
  Sources --> Closure[Selected pages and component dependencies]
  Closure --> Evaluation[Occurrence evaluation and provenance]
  Evaluation --> Graph[Editable SceneGraph]
  Graph --> Sessions[Page sessions and recovery]
  Graph --> Editor[Editor actions and undo]
  Editor --> Export[FIG export]
  Export --> Oracle[Figma reopen and visual validation]
```

## Key distinctions

- A **source record** identifies an archive node; an **occurrence** identifies one use of it.
- An **owner** establishes the component scope for an override **claim**.
- An effective value is not enough to determine whether it is inherited or overridden.
- Saved appearance, editable layout, and exported-file fidelity are separate contracts.

```text
                         Inherited default       Explicit equal value
Initial text             "Badge"                 "Badge"
Component changes        "Updated"               "Updated"
Instance result          "Updated"               "Badge"
```

## Rust crate

`packages/fig/crate` (`open-pencil-fig`) ports archive reading, record indexing, page expansion,
and resolved layer fields to Rust, with a raw WebAssembly export set behind the `exports`
feature. The TypeScript reader stays the reference: `tests/crate/` compares their page trees and
every field, and `bun run test:shadow` compares every read the fig tests make.

`@open-pencil/fig/crate` loads `wasm/fig.wasm` lazily: the main thread sets its Vite `?url`
locator in Core's runtime assets, the document worker receives that locator, and Node/Bun resolve
the package export. The module is compiled once per thread. The document worker reads its page
manifest with the crate when the caller awaits `onPages`, reporting pages before the TypeScript
session finishes; a failed module load or read falls back to the TypeScript manifest. Synchronous
reads, page materialization, clipboard, and export stay on the TypeScript reader until the
expansion and resolved-field protocol is wired.

## Package documentation

The canonical implementation documentation lives alongside the package in
[`packages/fig/docs`](https://github.com/open-pencil/open-pencil/tree/master/packages/fig/docs).
This page is the development-site entry point, not a second copy of those contracts.

Read in order:

1. [Architecture and ownership](https://github.com/open-pencil/open-pencil/blob/master/packages/fig/docs/architecture.md)
2. [Source model and identities](https://github.com/open-pencil/open-pencil/blob/master/packages/fig/docs/source-model.md)
3. [Instance evaluation and precedence](https://github.com/open-pencil/open-pencil/blob/master/packages/fig/docs/instance-evaluation.md)
4. [SceneGraph materialization](https://github.com/open-pencil/open-pencil/blob/master/packages/fig/docs/materialization.md)
5. [Document sessions, rollback, and recovery](https://github.com/open-pencil/open-pencil/blob/master/packages/fig/docs/document-sessions.md)
6. [Export contracts](https://github.com/open-pencil/open-pencil/blob/master/packages/fig/docs/export.md)
7. [Validation and oracle methodology](https://github.com/open-pencil/open-pencil/blob/master/packages/fig/docs/validation.md)

See also [system architecture](./architecture), [testing](./testing), and the
[development roadmap](./roadmap). Fixture provenance belongs next to fixtures; individual
benchmark runs and temporary oracle results do not belong in architecture documentation.
