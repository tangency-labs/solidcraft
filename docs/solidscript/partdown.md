# Testing Partdown 3 in SolidCraft

The main file inside a version 2 `.sc` is `document.part`. It can contain either a part or an assembly. Its source, linked modules, input assets and pinned contracts travel together. An agent can use the [editing commands](SKILL.md#edit-partdown-inside-one-sc-file) without a server. The same native document evaluator builds the feature tree and the cached solids.

## What the tests establish

| Question | How to tell |
|---|---|
| Does the syntax parse? | Run `solidscript-lab parse`. This checks grammar, expression structure and the reader's semantic rules. Feature calls can have unknown names. |
| Is the project complete? | `sc-source pack` checks references against explicitly provided sources and binary assets. A package can preserve a design whose geometry cannot yet run. |
| Does the design work? | `sc-source check` evaluates the model, solves the supported joints and reports root checks. A pose name selects an alternate configuration for inspection. |
| Can I share the model? | `sc-source build` evaluates the authored configuration and checks before writing a new cache. Use `read` to compare source after reopening. |
| Can I change it? | Test the edit, regenerate the dependent shapes, then compare the saved source and measured result. A successful initial build does not prove reverse editing. |

The [coverage inventory](../../tools/solidscript/compat/coverage.tsv) separates tested cases, partial implementations and forms carried as source. Look up the scope too. For example, a sketch mirror and a feature mirror have different operands. A positive test covers its fixture and exercised options. A row count does not measure a fraction of the language.

## Run a reference supplied locally

Run these commands from the repository root with `manual` pointing to the Markdown reference. The harness reads the document locally and builds cases in a temporary directory. The reference itself is not distributed with SolidCraft.

```sh
cargo build --locked --manifest-path tools/solidscript/Cargo.toml
cargo build --locked -j 1 -p solidcraft-io --no-default-features --features solidcore --bin sc-source
suite=tools/solidscript/compat/reference.py
exe=target/debug/sc-source
python3 "$suite" "$manual" --inventory
python3 "$suite" "$manual"
python3 "$suite" "$manual" --sc-source "$exe" --reopen --asset pump.step="$pump"
python3 "$suite" "$manual" --sc-source "$exe" --fragments --reopen \
    --asset pump.step="$pump" --asset plate.step="$plate"
```

Set `pump` and `plate` to the local fixtures for the native runs. A replacement STEP fixture tests the import workflow only. Its geometry, product labels and placements affect measured results. Use `--case N` for a single one-based fence. Without `--fragments` the native run handles complete sources only. For fragments, the harness supplies a wrapper and reports any preceding stock example it used. The harness exits with 1 for failures, 2 for missing resources alone, and 0 when the requested cases succeed. `--inventory` also inspects inline calls. It lists unclassified names and options separately.

## Reference cases to retest

In the 43-block Partdown 3 reference, all 43 examples parsed and packed. All six complete examples and 28 of 37 fragments passed native checks. The run used substitute STEP inputs for one complete assembly and two direct-edit fragments. It verifies those import paths only with those fixtures. The other 31 passing cases used no substitute assets. These are SolidCraft results. The harness has no second runtime for comparing shapes or topology.

| Case number | First unsupported operation |
|---|---|
| 10 | Lip or groove along a split shell |
| 17 | Face offset limited by a sketch |
| 20 | Tangent face fill with a bulge |
| 24 | Loft with an explicit direction vector |
| 27 | Skin through open sections, followed by sewing |
| 28 | Cut against a sampled surface |
| 30, 31 | Field cuts for lattice and knurl geometry |
| 32 | Sculpted body |

These cases exercise only part of the inventory. For example, simulation declarations and wall thickness checks can appear outside the code blocks. Keep their coverage separate. A failed build must leave the source intact and must not publish a cache of the last successful operation.

## Editing and measurement limits

- Keep comments, authored units, equations and name bindings in the source. Changing a number through the part parameter command can regenerate derived geometry. Native saves compare the whole projected document and refuse changes that would discard details. Edit a module or an assembly in source when that comparison fails.
- Suppressed lines remain comments. Review references on those lines before restoring them after a rename. Replacing an asset or module invalidates the cached result, including when only the bytes of a referenced resource changed.
- `no_collisions(sweep: [])` examines the selected pose. A full sweep can fail because there is an interference or because the requested motion cannot be certified. The diagnostic distinguishes these cases. The supported collision test uses a 0.03 mm contact tolerance. A check of one pose establishes nothing about the rest of the motion.
- Density uses the native material library, a source density, or a nominal value for a recognized grade. Use measured inputs for a specific manufactured part. Whole-body color, manufacturing instructions, drawing annotations and estimated center of mass do not all have corresponding editable native records. The original declarations remain in source.
- A pinned Interspace interface identifies a contract revision and its target. Solving the joint and checking clearance do not evaluate arbitrary contract regions or certify an alternate representation.
- Advanced surfaces, field cuts, sculpting, actuator physics and some selectors, constraints and check types remain incomplete. The inventory records these gaps. A successful reference example alone cannot establish parity with another runtime.
