# SolidScript native replay

This opt-in program reads a [SolidScript](../../docs/solidscript/language.md) part, builds it in a fresh SolidCraft engine session and writes a new revision directory. It uses the app's commands and native design container. No open desktop session or MCP server is required. The reader in [solidscript](../solidscript/README.md) remains independent of the engine.

## Try a plate

From the repository root, use the pinned Rust toolchain. A first build compiles the native engine and kernel. Even one compiler job can need more than 8 GiB of working memory for the engine.

```sh
manifest=tools/solidscript-native/Cargo.toml
cargo build --locked -j 1 --manifest-path "$manifest"
cargo test --locked -j 1 --manifest-path "$manifest"
sc=tools/solidscript-native/target/debug/solidscript-native
plate=docs/solidscript/examples/plate.solid

"$sc" check "$plate" 'area(stock) >= 10000mm2'
"$sc" build "$plate" original
"$sc" set "$plate" Plate.gauge 10 thicker
"$sc" track "$plate" 'raised = solid.offset_face(faces: [stock.top], distance: 2mm)' raised
"$sc" argument raised/design.solid raised distance 3 adjusted
"$sc" collapse raised/design.solid frozen
"$sc" direct frozen/design.solid 'pushed = solid.offset_face(faces: [stock.top], distance: 2mm)' pushed
"$sc" track frozen/design.solid 'pushed = solid.offset_face(faces: [stock.top], distance: 2mm)' resumed
```

The 120 by 36 mm plate starts at 8 mm thick. Open the resulting `.sc` files in SolidCraft. Changing the gauge and offsetting the top face yield the same volume. Inspect the box height and the timeline to see how each was built.

| Revision | Thickness | Volume in mm³ | Native history |
|---|---:|---:|---|
| original | 8 mm | 34,560 | Box driven by gauge |
| thicker | 10 mm | 43,200 | Box driven by a changed gauge |
| raised | 10 mm | 43,200 | Original box and a separate 2 mm offset |
| adjusted | 11 mm | 47,520 | Original box and a 3 mm offset |
| frozen | 10 mm | 43,200 | One native base |
| pushed | 12 mm | 51,840 | One replacement native base |
| resumed | 12 mm | 51,840 | Unchanged frozen base and a 2 mm offset |

### What survives each edit

- **Parametric.** `set` updates a literal input. `argument` changes a literal feature argument by label or zero-based source position. The number is in the current unit. These operations refuse to replace an expression. `track` adds a single named feature and keeps the earlier history.
- **Collapse.** The engine runs `body.remove_history` on a private copy. A successful freeze yields `base.sc` with one native B-rep and a short `design.solid` with the original stock binding and a content digest. The original revision retains the editable feature chain. Removing the chain also removes its driving parameters. A check that cannot survive this transition stops the operation.
- **Direct.** Begin with a frozen revision. The engine applies one edit in memory and immediately freezes the result. Each resulting document has one base regardless of edit count. The prior revision is the undo path. Use `track` on that same base to start a new history.
- **Replay.** Ordinary builds and tracked edits produce `design.solid` and a derived `model.sc`. A tracked revision that references an existing base also carries a byte-for-byte copy of `base.sc`. Its digest must match. Never overwrite a base to edit the source. Each operation takes a fresh output directory.

### Bring a parameter back from SolidCraft

Open `original/model.sc`, change the user parameter `gauge` to 9 mm and save a separate copy. The program can compare a native document against a fresh build of the original source.

```sh
"$sc" pull original/design.solid edited.sc pulled
```

Only single-number changes to existing public parameters can be pulled. Source units, comments and spacing stay in place. The reader compares the rest of the saved document, so changes to metadata, features or formulas can cause rejection. It never executes the incoming document to infer user intent. This is a narrow reverse path. Desktop selection, automatic watching, arbitrary native edits and a general inverse solver remain out of scope.

### Inspect and validate

Each supported operation has a fixed command and argument list. The engine must accept the operation, complete the rebuild and leave one body. Before publishing, the writer checks the native solid and compares topology counts, volume, surface area and centroid after a fresh container read. These are regression checks. They do not prove geometric equivalence.

```sh
"$sc" faces raised/design.solid
"$sc" check raised/design.solid
"$sc" check raised/design.solid 'volume(stock) <= 45000mm3'
```

The read-only `check` command evaluates saved checks and requirements and optionally one extra expression. It exits unsuccessfully if any comparison fails. For commands producing a revision, a failed `check` prints a warning. A failed `require` prevents publication. An unsupported query or mismatched dimension is an error in either case. Editing and saving text in a normal editor is always possible.

The adjusted plate measures about 47,520 mm³. Try the following lines one at a time in its source and build to a fresh directory each time. Replace the existing economy check when using its label.

| Statement | Result on the adjusted plate | Revision written |
|---|---|---|
| `check volume(stock)` | Reports the volume | Yes |
| `check economy: volume(stock) <= 45000mm3` | Warns that the plate exceeds the budget | Yes |
| `require economy: volume(stock) <= 45000mm3` | Fails the same comparison | No |

Statements run against the final body, including features inserted later. `check volume(stock)`, `check area(stock)` and `check face_count(stock)` return native readings. Comparison operands can be a measurement or a scalar expression involving parameters and arithmetic. A measured value uses the kernel's numeric result. Comparisons use the full numeric result, which can differ from the mathematical value by roundoff. There is no interval proof or automatic tolerance policy here.

## Supported native subset

One part with one solid, up to 256 statements, 1 MiB of source and 64 MiB per native input. Keep the stock binding as the target for later operations. A source file has no access to arbitrary command names or paths.

| Form | Contract |
|---|---|
| `param`, `let` | Prior bindings, finite quantities, grouping, unary signs and the four basic arithmetic operators. Both become native parameters. Only public literals support reverse edits. |
| `box(length, width, height)` | Centered on XY, base at Z = 0. Named arguments and `solid.box` are accepted. |
| `base("sha256:…")` | First statement only. The CLI checks the digest of the sibling `base.sc` and accepts the lab's single-record base profile. |
| `solid.cylinder(radius: r, height: h, base: [x,y,z], operation: "cut")` | Z-axis cut or join on the existing solid. |
| `solid.offset_face(faces: [stock.top], distance: d)` | Signed offset on selected planar faces. |
| `solid.transform_face(face: stock.right, translate: [x,y,z])` | Translation or rotation. For rotation give `angle`, `axis` as X, Y or Z, and `origin`. |
| `face.delete(faces: [...])` | Request healing with automatic selection growth disabled. |
| `check [label:] expr`, `require [label:] comparison` | Report a value, flag a failed comparison or enforce a condition on the revision. |

At stock creation, unique planar faces aligned with +Z, −Z, +X, −X, −Y and +Y receive the roles `top`, `bottom`, `right`, `left`, `front` and `back`. A role captures a native face name once. Missing or ambiguous names fail. A quoted current native name from `faces` is also accepted. Names are local to the current history. Review them after a topology change or collapse. Source `@id` annotations remain in tracked text. The native engine allocates its own IDs.

Sketch, assembly, pattern, drawing and other syntax beyond this subset still belongs to the parser. Unsupported inputs fail explicitly. The opt-in workspace uses the repository's engine, document, IO and kernel crates, serde_json for typed command payloads, sha2 for base identity and the repository's Naga revision.
