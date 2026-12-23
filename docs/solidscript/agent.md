# File-based agent workflow

For a runnable workflow today, use [SKILL.md](SKILL.md). The native tool supports `check SOURCE [EXPRESSION] --json` with scalar results and a measured witness for edge margin.

**Target interface.** The commands in this page describe the intended CLI. For the current implementation use the [parser](../../tools/solidscript/README.md) or the [native tool](../../tools/solidscript-native/README.md). Existing [SolidCraft CLI options](../book/src/guide/cli-reference.md) continue to work on their supported inputs.

## Working on a design

1. Identify the target definition by file and name. Read its dependencies, relevant interface contracts and project preferences. Identify inputs, editable owners, existing requirements and the actual manufacturing process. Record unresolved assumptions without inventing part tolerances.
2. Choose the smallest edit. Modify the source directly, keeping equations, references and comments. Use an explicit rename when changing names. Keep the generated identity map with its native revision and leave it to the tool to update. Never generate a replacement from a screenshot. Do not change a requirement to turn a failing result green without an explicit change of engineering intent.
3. Build in scratch, check the candidate, inspect relevant views or sections and compare affected geometry. Read the location and ownership of any rejection. Change the driver and verify again. If a user changed a file, reread it and rebase the intended edit.
4. Report material changes, the limiting measurement, evidence scope and remaining uncertainty. Keep unsatisfied results visible. Stage exports only on request. A design can be checked in a clean checkout without an open GUI, a network connection or MCP.

## Proposed CLI

```sh
solidcraft-cli solid describe hole --json
solidcraft-cli solid build rail.solid --json
solidcraft-cli solid check rail.solid --json
solidcraft-cli solid render rail.solid --view top --out rail.png
solidcraft-cli solid export rail.solid --out rail.step --verified
solidcraft-cli solid pack rail.solid --out rail.sc
solidcraft-cli solid unpack rail.sc --out working-copy
```

`describe` exposes supported profiles and signatures with unit metadata, constraints, examples and effects. `build` validates construction, produces a graph and reports affected nodes. `check` also evaluates requirements against this revision. `render` reports its input revision, view and any approximations. `export` lists every body and unsupported representation before writing. `--verified` requires passing evidence for all declared requirements. A work-in-progress export, if permitted, needs explicit opt-in with unresolved requirements recorded. An invalid build cannot be exported. `pack` and `unpack` operate only on losslessly supported profiles and refuse existing destinations by default.

Register these as typed engine commands and share handlers with the app. Proposed IDs are `solidscript.describe`, `solidscript.build`, `solidscript.check`, `solidscript.render`, `solidscript.export`, `solidscript.pack` and `solidscript.unpack`. Programmatic invocations never present dialogs. An optional local watch service can retain incremental state. A cold command must reach the same semantic result. Only explicit output options permit writes to project paths.

## Results and failures

For `--json` emit one UTF-8 JSON object on stdout, with optional progress on stderr. A receipt includes schema version, operation, immutable revision for each dependency, capability versions, affected declaration paths, diagnostics, typed measurements, evidence methods and outputs. A successful command must identify the exact source revision it evaluated. Sort diagnostics by file, byte range, code and declaration path. Bytes are zero-based, spans half-open. Line and column are one-based with Unicode scalar columns. Report diagnostic source and instance path, including the definition and call site for a custom feature. Send information about blocked operations without duplicating a root error for every descendant.

Example of a single failed requirement entry for the rail after setting `bias` to 4 mm.

```json
{
  "code": "REQUIREMENT_FAILED",
  "file": "rail.solid",
  "line": 19,
  "label": "edge_land",
  "status": "fail",
  "feature": "GuideRail.ports",
  "witness": { "slot": 4, "side": "right" },
  "actual": { "lo": 5, "hi": 5, "unit": "mm" },
  "operator": ">=",
  "limit": { "value": 7, "unit": "mm" },
  "method": "analytic",
  "message": "The outer port leaves 5 mm at the right edge. At least 7 mm is required."
}
```

For `actual >= limit`, pass when the lower bound meets the limit. Fail when the upper bound is below it. Otherwise return `indeterminate`. Reverse the inequalities for an upper limit. A strict comparison excludes equality. An equality check needs exact evidence or a separately specified tolerance interval. A failing witness wins over incomplete checks. Otherwise any missing, stale, unsupported, estimated or incomplete proof keeps the result indeterminate. Preview images and sampling may reveal a failure with a verified witness but cannot prove a continuous domain. Report zero requirements as zero evaluated, without claiming engineering verification.

| Proposed exit | Meaning |
|---|---|
| 0 | Requested action succeeded. For check, all declared requirements passed, with the count reported. |
| 1 | A current requirement failed on a valid build. |
| 2 | Build succeeded but evidence is indeterminate. |
| 3 | Syntax, name, dimension, reference, unsupported construction or native build error. |
| 4 | Revision conflict, permissions, invalid arguments, IO, cancellation or other operational failure. |

A timeout during a measurement yields incomplete evidence. A canceled transaction publishes nothing. A caller must treat a missing receipt, mismatched revision, unexpected status or interrupted command as unverified. Jobs have separate receipts. Never turn a successful geometry build into approval for a machine action.
