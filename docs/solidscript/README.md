# Partdown in SolidCraft

**One editable `.sc` file per design.** The opt-in [version 2 container](../design-container.md#partdown-source-packages-version-2) keeps the original Partdown 3 text in `document.part`. The root declaration selects a part or assembly. Linked sources and pinned Interspace contracts travel inside the same file. Delete the model cache and the source can still rebuild a supported design.

Use [the local editing guide](SKILL.md#edit-partdown-inside-one-sc-file) for commands. Start with [base.part](examples/base.part) or [hinge.asm](examples/hinge.asm) and [strip.part](examples/strip.part). These filenames are sample inputs. An agent can read, edit, rebuild and reopen a package without MCP or loose project files.

| Operation | Coverage on this branch |
|---|---|
| Package and edit | The [Partdown reader](language.md#partdown-3-input) validates the supported syntax and package links independently of geometry. |
| Rebuild a part | Planes and flat faces, shape arithmetic, generated sketches, extrudes, holes, cuts, patterns, revolves, lofts, pipes, sweeps, trims and direct edits. Limits vary by operation and selection. |
| Rebuild an assembly | Linked parts and copies, frame sets, joint limits, motion links, named poses, and selected STEP products. |
| Check a design | Recompute from source, measure and test declared requirements. A missing capability or failed check stops the build. |
| Save from the editor | Literal part parameters can regenerate computed features. A complete history comparison protects unrelated edits. Use source for assembly and unsupported timeline edits. |
| Keep an interface | Pin a [contract](examples/mount.interspace) to a named occurrence or frame. The reader verifies the recorded digest. A separate evaluator must establish geometric fit. |

Use the [reference test procedure](partdown.md) and [operation inventory](../../tools/solidscript/compat/coverage.tsv) to distinguish native replay from source preservation. The [fixture with a collision check](examples/fixture.asm) exercises contact at the authored pose. The full motion range needs a different check. Version 1 and plain JSON designs retain their existing formats. There is no automatic conversion.

## Earlier SolidScript experiments

The `.solid` examples below explore extensions and future editing behavior. They use the separate SolidScript 1 dialect. The version 2 package requires `partdown 3`.

In [stations.solid](examples/stations.solid), the fourth hole sits 2 mm to the right of its generated position. Change the pitch and the extra 2 mm follows the fourth hole. A change that removes that hole is rejected. This per-member override is a SolidScript extension. The point preview reports local coordinates only.

## Run an editable part today

Give an agent [SKILL.md](SKILL.md) and a checkout of this branch to run the edit and check loop locally.

[plate.solid](examples/plate.solid) runs through the [native tool](../../tools/solidscript-native/README.md). It demonstrates three ways to increase thickness. Change the gauge, append a face offset, or freeze the part and push the face on the frozen body. Open the native output in SolidCraft and compare the histories. The tool can also bring back literal parameter changes and a timeline or parameter rename from a saved native document.

### Rename by name

```sh
cargo run --quiet --locked --manifest-path tools/solidscript/Cargo.toml -- rename docs/solidscript/examples/conveyor.solid Frame.base.width side
```

The output changes the sketch input and all of its uses, including `rollers[0].frame.base.side` in the assembly check. For [linked files and native history](../../tools/solidscript-native/README.md), use the native tool. Keep `design.solid` and its generated `.solidcraft-ids` together when preserving references across revisions. Numeric identifiers stay out of the language.

## The rail acceptance target

[Guide rail](examples/rail.solid) is the smallest end-to-end design in this proposal. The rail has five through holes, 24 mm apart. Its outside dimensions and hole diameter stay fixed when the pattern moves.

```solidscript
solidscript 1

part GuideRail {
    param span = 120mm
    param gauge = 8mm
    param pitch = 24mm
    param bias = 0mm
    param qty = 5
    let port_d = 6mm

    stock = box(span, 36mm, gauge)
    ports = hole(
        stock.top,
        at: linear(count: qty, pitch: pitch, center: [bias, 0mm]),
        d: port_d
    )

    require edge_land: edge_margin(ports, stock) >= 7mm
}
```

Changing `bias` to 4 mm leaves 5 mm of material next to the outermost hole. The solid still builds. A check must identify the failed 7 mm requirement and its supporting geometry. At 2 mm offset the remaining material is exactly 7 mm. The volume is identical in all three cases.

## From a part to an assembly

Open [conveyor.solid](examples/conveyor.solid) to see six definitions in one file. A reusable sketch feeds a part. Two parts form a roller, and one pattern places those subassemblies in the conveyor. Its drawing points to the same source. Change `Conveyor.span` to edit the spacing driver while leaving the long configuration alone.

[future.solid](examples/future.solid) shows how unsupported definitions survive inspection. The reader keeps each block intact and reports the reserved capability. A file containing a stub cannot be edited through the lab.

## What exists at this revision

| Surface | Status |
|---|---|
| [Native replay](../../tools/solidscript-native/README.md) | Single-body box stock, cylinder cuts and joins, linear hole rows, direct face operations, JSON checks, native save and reopen, parameter write-back, stable native IDs, rename and collapse. |
| [Standalone Rust lab](../../tools/solidscript/README.md) | File and expression trees, nested outlines, scoped rename across declared links and byte-preserving numeric parameter previews. It has no application dependency. |
| [Core language](language.md) | Syntax for parts, sketches, patterns, assemblies, configurations, poses and drawings. Native operation signatures and behavior remain proposals. |
| [Document and editor](document.md) | Native identity rules and proposed selection, edit, validation, packaging and collaboration behavior. |
| [Kernel operations](kernel.md) | Proposed typed calls, authored features, pure queries, topology lineage and explicit jobs. |
| [Coverage](coverage.md) | Target scope, current registry inventory and criteria for declaring support. |
| [Conformance](conformance.md) | Independent analytical references and implementation sequence. |
| [Agent workflow](agent.md) | File editing, proposed CLI contract and diagnostics. |

A successful parse proves only that a document has the recognized structure. The native tool executes a smaller subset and rejects unsupported statements. The rail uses a native seed hole and a rectangular pattern. The conveyor and the linked [station](examples/station.solid) exercise source editing and reference resolution only. No app file readers, defaults, runtime commands, TSX work or existing storage formats change in this experiment.

## Architecture decisions

1. **Own the text.** Use a small Rust front end with immutable source snapshots, preserved tokens and byte ranges. The source includes comments and number spellings. Model edits patch the narrowest supported source range. Formatting is explicit.
2. **Preserve author intent.** Retain each generator, selection rule and expression as a first-class construct. Give each construct a defined set of handles and inverse edits. Expose unsupported edits as such.
3. **Build native history.** Resolve the source into typed operations, stable identities and dependencies, then lower through SolidCraft's document and kernel boundaries. A parameter remains editable. A generated pattern remains a pattern.
4. **Separate construction and inspection.** Geometry may be valid while a requirement fails. Preserve the failing design for correction. A release requires current evidence.
5. **Use one catalog per responsibility.** Geometry operations describe deterministic model changes. Queries observe. Session actions, file writes and long-running work use explicit invocations. Full product coverage includes all three.
6. **Preserve compatibility.** Start with standalone source files and an opt-in reader. Change packaged document authority only after migration and recovery gates pass.

## Boundaries and implementation order

Keep the language close to SolidCraft while the feature model is moving. The standalone lab exercises the syntax boundary without pulling in a kernel. Promote the front end into a workspace crate with no UI, VM or filesystem dependencies once the integration tests and package rules are ready. A second consumer should be able to read the same grammar and conformance files. A separate repository becomes useful once that consumer needs separate releases.

Follow the [architecture](../architecture.md) and [layer rules](../layers.md). The syntax layer consumes text. The document layer resolves dimensions, identities and feature dependencies. IO owns packages and grants for assets. Engine commands own session transactions. The CLI, desktop, web and any MCP interface are clients. Geometry decisions go through the kernel. Existing [expressions](../../crates/doc/src/expr.rs), [face naming](../../crates/doc/src/naming.rs), [sketch pattern identities](../../crates/sketch/src/pattern.rs) and [container handling](../design-container.md) are integration points.

The immediate implementation target is the [conformance sequence](conformance.md). The language version, names and file extension remain proposals during the prototype period.
