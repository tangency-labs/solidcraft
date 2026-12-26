---
name: solidscript
description: Create and edit SolidCraft .solid files, rebuild supported parts, check measurements, and rename linked declarations using local Rust tools without MCP.
---

# Edit a SolidScript design

Work directly on UTF-8 source. Read the target, linked callers and requirements first. Preserve names, comments, units and equations. Change the driver that owns the requested dimension. If the source changes underneath you, reread it before applying the edit.

## Start from the SolidCraft repository root

Use the pinned Rust toolchain. The source reader is small. Build the native engine only for geometry, native revisions or project commands. Keep these shell variables for the examples.

```sh
root=$PWD
examples="$root/docs/solidscript/examples"
work=$(mktemp -d)
work=$(cd "$work" && pwd -P)
cargo build --locked --manifest-path tools/solidscript/Cargo.toml
lab="$root/tools/solidscript/target/debug/solidscript-lab"
"$lab" parse "$examples/rail.solid"

cargo build --locked -j 1 --manifest-path tools/solidscript-native/Cargo.toml
sc="$root/tools/solidscript-native/target/debug/solidscript-native"
```

These paths assume Cargo's default target directories. Parsing checks structure, parameter ranges and explicit station overrides. The reader's `set`, `rename` and `upgrade` commands print source to stdout. Always redirect to a different file.

## Edit a generated pattern

Keep `partdown 3` files in their original dialect. Read `.part` and `.asm` with the lab. Use `set` on the driving parameter or `rename` on a binding. Keep `formula` and `plot` intact. For linked names, supply all files to `rename::project`. Use `points` for a local coordinate preview. Only claim a geometry check after running a supported geometry tool.

```sh
"$lab" points "$examples/strip.part" 'Index strip.holes'
"$lab" set "$examples/stations.solid" Strip.pitch 20 > "$work/pitch.solid"
"$lab" points "$work/pitch.solid" Strip.holes
"$lab" offset "$work/pitch.solid" 'Strip.holes[3]' '[3mm,0mm]' > "$work/moved.solid"
"$lab" reset "$work/moved.solid" 'Strip.holes[3]' > "$work/plain.solid"
```

The fourth hole moves from x = 22 to 23 mm. Reset returns it to 20 mm. The explicit offset is available only in SolidScript source previews. If a count change would remove an edited index, resolve the conflict with the designer. Never drop the override silently.

## Write, build and measure

```sh
cat > "$work/rail.solid" <<'SOLID'
solidscript 1
part Rail {
    param gauge = 8mm
    param bias = 0mm
    param qty = 5
    let pitch = 24mm
    stock = box(120mm, 36mm, gauge)
    ports = hole(stock.top, at: linear(count: qty, pitch: pitch, center: [bias, 0mm]), d: 6mm)
    check volume(stock)
    require land: edge_margin(ports, stock) >= 7mm
}
SOLID
"$lab" parse "$work/rail.solid"
"$sc" build "$work/rail.solid" "$work/start"
"$sc" check "$work/start/design.solid" 'edge_margin(ports, stock)'
"$sc" set "$work/start/design.solid" Rail.bias 2 "$work/moved"
"$sc" check "$work/moved/design.solid" 'edge_margin(ports, stock)' --json
```

With `--json`, inspect the source digest, requirement count and every reading. A comparison includes the two operands and their units. For edge margin, the measured operand includes the limiting zero-based hole slot, center and stock side. Exit 1 flags a failed comparison and exit 3 reports an input or build error.

The land falls from 9 to 7 mm with unchanged volume. Setting `bias` to 4 would leave 5 mm and block publication. Fix the driver and rerun the checks. Never weaken a requirement to pass.

- Use one named statement per line and prior bindings in arithmetic with `+ - * /`. A literal edit takes a number in the existing unit. Edit formulas directly in a working copy and rebuild.
- A box is centered on XY with its bottom at Z = 0. A linear row drills through its top along −Z, with 1–128 separated holes arranged along +X. This profile accepts only the box and row.
- The CLI's `check` evaluates the final solid and fails on any failed comparison. During a build, a failed `check` warns and a failed `require` blocks output. Report actual values and limits. A successful build alone proves no manufacturing requirement.

## Preserve editable history

Give every write a fresh destination. Keep `design.solid`, its hidden `.solidcraft-ids` and any `base.sc` together. Ordinary builds also produce `model.sc`. Use scoped names for renames. Leave the generated map untouched.

```sh
"$sc" rename "$work/moved/design.solid" Rail.ports vents "$work/named"
"$sc" check "$work/named/design.solid" 'edge_margin(vents, stock)'
"$sc" track "$examples/plate.solid" 'raised = solid.offset_face(faces: [stock.top], distance: 2mm)' "$work/raised"
"$sc" check "$work/raised/design.solid" 'volume(stock)'
```

The plate should measure 43,200 mm³. Use `faces` to inspect current native names. `track` appends history. Only freeze when requested. `collapse` starts a new history from a solid base and `direct` edits a frozen base, freezing the result again. Keep the previous revision for undo.

For native edits, save a separate copy of `model.sc` and run `"$sc" pull "$work/raised/design.solid" edited.sc "$work/pulled"` against the unchanged source. Pull supports public literal parameter changes and at most one timeline feature or public parameter rename. Recheck the resulting revision. Other document changes can cause rejection.

## Rename across files

Run from the project's root and list every caller and dependency explicitly, including indirect links.

```sh
(
    cd "$examples" || exit 1
    "$sc" project-check plate.solid station.solid &&
    "$sc" project-rename plate.solid Plate.stock blank "$work/linked" station.solid
)
(
    cd "$work/linked" || exit 1
    "$sc" project-check plate.solid station.solid
)
```

Inspect the changed drawing reference `Station.bed.blank.top`. For a saved native target use `"$sc" project-pull part/design.solid edited.sc "$work/from-editor" station.solid` when the station links that part. Project checks validate links and overrides. Sketches, assemblies, general patterns and drawings have no native replay here. Report which files were parsed, which solids were built and what remains unverified.
