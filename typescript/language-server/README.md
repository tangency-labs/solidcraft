# SolidCraft TSX language server

Use an editor's stdio LSP client to launch `bun typescript/language-server/server.ts` from the checkout. Use the existing dependencies from `bun install --frozen-lockfile` in `typescript/`. This tool is for development and runs independently of the desktop app.

Select trusted tools in the server process environment, using absolute paths.

| Variable | Purpose |
| --- | --- |
| `SOLIDCRAFT_CLI` | A matching `solidcraft-cli` build. History documents require the `code.apply` command. |
| `SOLIDCRAFT_TSX_RUNTIME` | A matching `solidcraft-tsx` static reader for `model()` documents. History documents use only the CLI. |

For example, from `typescript/` in a shell with the tools on PATH

```sh
export SOLIDCRAFT_CLI="$(command -v solidcraft-cli)"
export SOLIDCRAFT_TSX_RUNTIME="$(command -v solidcraft-tsx)"
bun language-server/server.ts
```

Send standard LSP `initialize`, `initialized`, `textDocument/didOpen`, full-buffer `textDocument/didChange`, and `textDocument/didClose` messages. Use increasing integer versions while open. Positions are UTF-16. Call `shutdown` then send `exit` to finish.

## What the editor gets

- `textDocument/publishDiagnostics` carries syntax errors, duplicate IDs, missing references, unsupported native commands and missing or unknown top-level command fields. The native reader and engine validate the remaining schema and geometry.
- `textDocument/completion` suggests embedded commands, command fields, tags, parameter names, available joint frames and sketch IDs in supported contexts. `textDocument/documentSymbol` exposes the parameter and feature outline with stable IDs. `textDocument/definition` follows pattern seeds, sketch references, simple box face names, direct dimensional parameter references and joint endpoints to their declarations.
- `solidcraft/status` sends `{ uri, version, scope }`. A new revision clears previous diagnostics, cancels the in-flight job and publishes `pending`. The server waits 200 ms after the last edit before analysis. Late results cannot overwrite newer diagnostics.
- `full` means the current build completed the configured checks. `changed` means some results for untouched bodies came from a previous complete check. `reused` means the reader returned the exact previous command sequence and the diagnostic locations were mapped again. `untested` covers missing tools, timeouts, build failures or incomplete analysis. Empty diagnostics during `pending` do not imply success.

## Geometry and limitations

The server reads only LSP text. It treats URIs as opaque identifiers, never evaluates TSX, never loads user imports and never accepts client-supplied executable paths or asset grants. Each build starts from an empty design. For History, the engine receives only `code.apply { source }`. For the model subset, the static reader emits modeling commands on stdout. The server validates command IDs and replays them through `solidcraft-cli run - --results --param-check strict`. Linked designs needing filesystem access require a separate trusted host.

- `inspect.clearance` checks the current pose, with zero minimum overlap volume. A positive shared volume prompts a review. Zero distance is informational contact. A positive gap under `0.000001 mm` is shown separately. The engine's exclusions for declared intended pairs still apply. This does not check motion or infer design intent.
- `inspect.machinability` uses the engine's default three-axis milling checks and thresholds. Its thin-wall test covers opposite parallel planar faces. Check the real process, material and tooling independently.
- For independent named boxes with fixed literal dimensions and unchanged body sets, a rebuild can recheck changed bodies against every body and retain findings for untouched pairs. Other edits cause a full scan unless the reader returns an identical command sequence. Incomplete scans never populate the cache.
- Body findings point to creation sites where known. Related pair locations appear when both sites resolve. Unmapped findings stay on the root. A subprocess has a 60-second time budget and a 64 MiB output budget. Framed LSP messages are limited to 128 MiB. Exceeding either leaves the revision untested.

## Tests

From `typescript/`

```sh
bun node_modules/typescript/bin/tsc --project language-server/tsconfig.json
bun test ./language-server/
```

Set both tool variables for end-to-end tests, including a framed stdio session, contact, overlap, thin walls, geometry errors and selective rechecks. Set `SOLIDCRAFT_HISTORY_CLI="$SOLIDCRAFT_CLI"` as well to exercise the native `code.enable`, `code.source` and `code.apply` path on a compatible build.
