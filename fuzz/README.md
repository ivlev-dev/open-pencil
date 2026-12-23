# Fuzz targets

`cargo-fuzz` targets for untrusted inputs in the rewrite crates:

- `fig` — `open-pencil-fig` archive, canvas, Kiwi index, manifest, page expansion, and properties.
- `svg` — `open-pencil-io` SVG import.
- `acp_json` — `open-pencil-acp` elicitation schema, content validation, hashing, redaction, and option parsing.
- `mcp` — `open-pencil-mcp` server message handling with tools disabled, plus MCP wire DTOs.
- `jsonrpc` — `open-pencil-protocol` bounded JSON, JSON-RPC, and NDJSON line parsing.
- `font` — `open-pencil-text` font registration through Fontique.

Run a target with nightly and `cargo-fuzz` installed:

```sh
cargo fuzz run fig fuzz/corpus/fig
cargo fuzz run svg fuzz/corpus/svg
cargo fuzz run acp_json fuzz/corpus/acp_json
cargo fuzz run mcp fuzz/corpus/mcp
cargo fuzz run jsonrpc fuzz/corpus/jsonrpc
cargo fuzz run font fuzz/corpus/font
```

The corpus seeds under `corpus/` hold valid and malformed inputs. When `cargo-fuzz` or
`libfuzzer-sys` is unavailable offline, the standalone smoke crate runs the same parsers over the
seed corpus and deterministic mutations without nightly:

```sh
cargo test --manifest-path fuzz/smoke/Cargo.toml --offline
```
