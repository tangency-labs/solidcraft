# SolidScript native replay

This opt-in program reads a [SolidScript](../../docs/solidscript/language.md) part, builds it in a fresh SolidCraft engine session and writes a new revision directory. It uses the app's commands and native design container. No open desktop session or MCP server is required. The reader in [solidscript](../solidscript/README.md) remains independent of the engine.

## Try a plate

From the repository root, use the pinned Rust toolchain. A first build compiles the native engine and kernel. Even one compiler job can need more than 8 GiB of working memory for the engine.

```sh
manifest=tools/solidscript-native/Cargo.toml
cargo build --locked -j 1 --manifest-path "$manifest"
cargo test --locked -j 1 --manifest-path "$manifest"
sc="$PWD/tools/solidscript-native/target/debug/solidscript-native"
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

### Rename without writing IDs

```sh
"$sc" rename original/design.solid Plate.stock blank renamed
"$sc" rename renamed/design.solid Plate.gauge thickness revised
"$sc" check revised/design.solid 'volume(blank) >= 30000mm3'
```

Each declaration has a scoped name. The first command changes the box and the three uses in the checks. The second updates the parameter and its use in the box. Comments, roles like `top`, quoted strings and unrelated declarations keep their spelling.

Keep `.solidcraft-ids` next to `design.solid` in a generated revision. The tool uses this versioned map to preserve native feature numbers and generated parameter slots across loads, renames and compatible reorderings. Deletions retire their names and IDs. Reversing an explicit rename can restore the original name to its owner. A freeze starts a new history. Keep the earlier revision for undo. A checksum detects damage to the map. It cannot authenticate a project.

Ordinary edits to source values and expressions need only a rebuild. Replacing an operation under an existing name, reusing a retired name or removing and adding features in the same edit is rejected. If you already changed a feature and its references in text, use `"$sc" rebind original/design.solid stock blank fixed` on the edited copy to confirm the correspondence. A same-name, same-operation edit counts as a continuation. To replace such a feature, remove it first and add a fresh name in a second revision.

A standalone source starts a new history. Save the generated map with your project if native references matter. Restore a lost map from the original revision. If you only have an older annotated file, preview the [source migration](../solidscript/README.md) and build the migrated text as a new history. Migration cannot recover a missing native identity map.

### Bring an edit back from SolidCraft

Open `original/model.sc`, change the user parameter `gauge` to 9 mm and save a separate copy. The program can compare a native document against a fresh build of the original source.

```sh
"$sc" pull original/design.solid edited.sc pulled
```

A pull accepts changes to existing public numeric literals plus at most one timeline feature or public parameter rename. Use a valid source name. Source units, comments and spacing stay in place. Pull against the exact source that produced the model. An intervening text edit invalidates the saved source digest. The reader compares the rest of the saved document, so changes to metadata, features or formulas can cause rejection. It never executes the incoming document to infer user intent. A native timeline rename can retain the previous body label. When a renamed source also changes the body label or private seed, a second path accepts it only if the complete document matches a fresh build of the proposed source. This is a narrow reverse path. Desktop selection, automatic watching, arbitrary native edits and a general inverse solver remain out of scope.

### Rename across an assembly and a drawing

Run in the directory that owns the project. Use the absolute `sc` path from above.

```sh
(
    cd docs/solidscript/examples
    "$sc" project-check plate.solid station.solid
    "$sc" project-rename plate.solid Plate.stock blank as-built station.solid
    "$sc" project-rename plate.solid Plate.gauge thickness changed station.solid
)
```

[station.solid](../../docs/solidscript/examples/station.solid) links a plate and references its top face in a drawing. The first rename changes the section to `Station.bed.blank.top`. The note still says “stock”. The second changes the named override and the dimension. These two revisions are independent.

For a native round trip, put a built revision in `part/` and point the occurrence at `part/design.solid`. After editing a copy of `part/model.sc`, run the following from the project root.

```sh
"$sc" project-pull part/design.solid edited.sc from-editor station.solid
```

Supply all dependent sources explicitly, including indirect ones. Project commands operate on at most 256 local project-relative files, 1 MiB each and 4 MiB together. They do not discover files or fetch links. A missing import, a cycle, an invalid override or a rename that captures a reference stops the transaction. An unlisted caller cannot be updated. The output directory receives the whole source set with relative paths intact. The target can be a source alone or one native revision, in which case the output also includes its updated map, model and any necessary base. Other inputs must be source-only. `project-check` validates links and overrides. It does not build assembly geometry or render drawings.

### Test an editable pattern

```sh
rail=docs/solidscript/examples/rail.solid
"$sc" build "$rail" rail-start
"$sc" rename rail-start/design.solid GuideRail.ports vents rail-renamed
"$sc" set rail-renamed/design.solid bias 2 rail-limit
"$sc" check rail-limit/design.solid 'edge_margin(vents, stock)' --json
"$sc" set rail-limit/design.solid bias 4 rail-invalid
```

The last command should fail at `edge_land` on line 19 and leave no `rail-invalid` directory. The minimum land moves from 9 to 7 to 5 mm while volume stays the same. The evaluator measures the rebuilt solid using the outer walls and circular bores. The source row owns a native seed hole and a rectangular feature pattern. Inspect the native timeline and change a driver to check that the spacing and centering expressions remain live.

### Inspect and validate

Each supported operation has a fixed command and argument list. The engine must accept the operation, complete the rebuild and leave one body. Before publishing, the writer checks the native solid and compares topology counts, volume, surface area and centroid after a fresh container read. These are regression checks. They do not prove geometric equivalence.

```sh
"$sc" faces raised/design.solid
"$sc" check raised/design.solid
"$sc" check raised/design.solid 'volume(stock) <= 45000mm3'
```

The read-only `check` command evaluates saved checks and requirements and optionally one extra expression. It exits unsuccessfully if any comparison fails. For commands producing a revision, a failed `check` prints a warning. A failed `require` prevents publication. An unsupported query or mismatched dimension is an error in either case. Editing and saving text in a normal editor is always possible.

Append `--json` to a `check` command to receive one object on stdout. The `solidscript-lab/check-1` schema contains source, identity and base digests, the number of saved requirements, a count of failed comparisons and the readings. Each comparison has a left operand, operator and right operand. For `edge_margin`, the measured operand includes the limiting slot, side, top center and diameter. Equal minima prefer the first slot along +X, then left, right, front and back. A one-off query has no source line. Exit 0 means no comparison failed, including when there are no comparisons. Exit 1 reports a failed comparison. Input and build errors produce an error object and exit 3. This prototype uses scalar readings without a certification interval or an indeterminate state.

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
| `hole(stock.top, at: linear(count: n, pitch: p, center: [x, y]), d: diameter)` | One through-hole row along +X on box stock. Count includes the seed, from 1 through 128. Holes must stay inside the stock and separated. No other features in this profile. |
| `edge_margin(ports, stock)` | Minimum planar distance from a bore rim to one of the four outer sides. |
| `base("sha256:…")` | First statement only. The CLI checks the digest of the sibling `base.sc` and accepts the lab's single-record base profile. |
| `solid.cylinder(radius: r, height: h, base: [x,y,z], operation: "cut")` | Z-axis cut or join on the existing solid. |
| `solid.offset_face(faces: [stock.top], distance: d)` | Signed offset on selected planar faces. |
| `solid.transform_face(face: stock.right, translate: [x,y,z])` | Translation or rotation. For rotation give `angle`, `axis` as X, Y or Z, and `origin`. |
| `face.delete(faces: [...])` | Request healing with automatic selection growth disabled. |
| `check [label:] expr`, `require [label:] comparison` | Report a value, flag a failed comparison or enforce a condition on the revision. |

At stock creation, unique planar faces aligned with +Z, −Z, +X, −X, −Y and +Y receive the roles `top`, `bottom`, `right`, `left`, `front` and `back`. A role captures a native face name once. Missing or ambiguous names fail. A quoted current native name from `faces` is also accepted. Names are local to the current history. Review them after a topology change or collapse. Source names and the generated map preserve feature identity. Face lineage still depends on the engine.

Sketch, assembly, general pattern, drawing and other syntax beyond this subset still belongs to the parser. Unsupported inputs fail explicitly. The opt-in workspace uses the repository's engine, document, IO and kernel crates, serde_json for typed command payloads, sha2 for base identity and the repository's Naga revision.
