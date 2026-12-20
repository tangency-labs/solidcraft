# solidcraft (TypeScript)

## Edit an existing design

Open a part or assembly in SolidCraft and choose **File → Enable Code**.
The [editable History guide](HISTORY.md) covers the desktop editor, trusted
asset bindings, static builds, the headless API and a geometry comparison.
The [language server](language-server/README.md) provides feedback for
external editors.

## TSX profile example

[parity-grip.tsx](examples/parity-grip.tsx) builds a grip through two periodic
fit-point splines. Run `bun src/bin.ts build examples/parity-grip.tsx -o grip.sc`.
The same source works in the embedded TSX reader. The functional
equivalent of an `<op>` is `op({ id: "foot", command: "sketch.create", z: 0 })`.

Inside a named part, use a flat sequence of operations with unique IDs. Create
a horizontal sketch with `sketch.create` and an optional symbolic Z height.
Draw one closed `sketch.line`, `sketch.spline.fit_point` or
`sketch.spline.control_point` with literal XY points, then `sketch.finish`.
End with `solid.loft` referencing 2–16 sketch IDs in section order, or
`solid.extrude` referencing one sketch ID and a distance. Use symbolic inputs
for height and distance. Arbitrary command names and unrecognized fields fail.
For trusted standalone scripts the typed `Session.run` API remains available.

For direct native modeling parameters see [parity-flange.tsx](examples/parity-flange.tsx).
Use a part with only an ID, then a list of `<native id command params />` elements
or `native({ id, command, params })` calls. `nativeFields` lists the admitted
commands and their fields for CLI 0.67.1. A leading ! denotes a required field.
These commands use engine names for references and body naming. The client checks
command IDs, required and unknown fields, and data shape. The engine validates
the command parameters and geometry. A valid sequence must still form one or
more closed bodies for the embedded executable to save it.

For example, use `sheet.manage_rules` before a `sheet.flange` that names a
custom rule. A 3D frame path can use `sketch.create3d`, `sketch.line3d`,
`sketch.constraint.fix`, `sketch.finish` and `frame.member`. Assemblies can
include `joint.create`, `joint.motion_link` and `motion.study`. Source cannot
open files, dispatch arbitrary commands or run plugins through `native`.
Linked designs require an explicit host asset binding.

The command count is unrestricted. The embedded compiler checks syntax depth,
source and lowered script size (4 MiB each), recipe size (16 MiB), memory,
operations and elapsed time. Hosts can cancel compilation through `Run`.
Individual modeling commands still enforce their own input and geometry limits.

Parametric parts written as TSX that build real [SolidCraft](https://solidcraft.io) designs: a `.sc`
file with the whole history (sketches, extrudes, fillets, holes, patterns) and the parameters, so
the part stays editable in the app. It drives `solidcraft-cli mcp` the way the Python client does
(`python/`), and every engine command is also there, typed, through `Session`.

```tsx
import { defineParams, edges, type ParamValues } from "solidcraft";

export const params = defineParams({
  thickness: { type: "number", default: 6, min: 3, max: 12, unit: "mm" },
  size: { type: "number", default: 60, unit: "mm" },
});

export default function MotorMount({ thickness: t, size }: ParamValues<typeof params>) {
  return (
    <part name="mount" material="PETG">
      <difference>
        <fillet radius={6} edges={edges.vertical()}>
          <box size={[size, size, t]} center={[true, true, false]} />
        </fillet>
        <cylinder d={22.5} h={t} />
        <linearPattern count={2} dx={31}>
          <linearPattern count={2} dy={31}>
            <hole at={[-15.5, -15.5, t]} d={3.4} counterbore={{ d: 6.5, depth: 3 }} />
          </linearPattern>
        </linearPattern>
      </difference>
    </part>
  );
}
```

```sh
bunx solidcraft-ts build mount.tsx -o mount.sc     # build, save, reopen and check it rebuilds
bunx solidcraft-ts build mount.tsx -o mount.sc --param size=80 --script replay.json
```

`mount.sc` opens in SolidCraft with parameters `thickness` and `size`, a box whose size is
`size` × `size` × `thickness`, a fillet on its four upright edges, a cut, a counterbored hole and
one 2 × 2 pattern. Change `size` in the app and the plate, the fillet and the holes follow.

Set `"jsx": "react-jsx"` and `"jsxImportSource": "solidcraft"` in `tsconfig.json`. Bun runs the
files as they are.

## Try the desktop code editor

Open **Home → Experiments → New code-based design**. The starter needs no launch
flags or external reader. Use **{}** next to Assistant on the app bar to toggle **Code** for this
document. Ordinary designs keep their usual New Design workflow.

Press Ctrl+Space inside a tag, field or parameter reference for suggestions.
The [History guide](HISTORY.md) explains the keyboard controls, edge selection
and how to build a linked assembly with explicitly selected parts.

1. In Parameters, change `pitch` from 24 mm to 18 mm. Check both row spacings and
   the new default in the TSX. Select the hole in History to highlight its tag in
   the editor. Right-click the code for **Select source** to jump there again.
2. Change `d={5.5}` to `d={9}`. Press Ctrl+Enter (Cmd+Enter on macOS), or
   right-click and choose **Apply to design**. **Undo design** and **Redo design**
   in that menu restore the source and geometry together. Ctrl+F opens Find,
   Ctrl+H opens Replace and Escape dismisses either. Drag the panel by its header to float it or dock it on either side. The shared
   workspace host remembers placement and size with the other panel preferences.
3. Save the design as `.sc` and reopen it. The editor and native features belong
   to that design. Saving writes only the last applied revision. For unapplied
   edits, right-click and choose **Export TSX copy** before discarding the draft.
   Closing the pane with **{}** keeps the working copy in memory.

For a headless test from the repository root, supply a directory that does not
exist yet. The test creates the directory and saves the starter there.

```sh
cargo run --locked -p solidcraft --example solid-code-check -- --starter <new-directory>
```

### Optional external file reader

A static History source builds inside the desktop. Building a separate compact
model file from disk requires two trusted native tools. From the repository
root, build both from the same revision as the desktop.

```sh
cargo build --locked -p solidcraft-cli --bin solidcraft-cli
cargo build --locked -p craft-script --features tsx --example solidcraft-tsx
```

Set `SOLIDCRAFT_CLI` and `SOLIDCRAFT_TSX_RUNTIME` to the absolute paths of
`target/debug/solidcraft-cli` and `target/debug/examples/solidcraft-tsx`,
including the `.exe` suffix on Windows. Start the desktop with
`cargo run --locked -p solidcraft --bin solidcraft -- --new-instance`.
Right-click the code in the starter and choose **Open TSX**.
Use a scratch copy of [the two-component example](examples/refs-contract.tsx)
in a writable folder. Open the TSX in the panel and build it. Right-click the
code, choose the parent joint frame `rightMount`, apply the edit, undo it and redo it.
The moving component should shift 28 mm along X. Save as a native `.sc`
and reopen it to check that the source and placement stay together.
For the headless joint check, set `SOLIDCRAFT_TSX_PANEL=1` and `SOLIDCRAFT_TSX_SHOW=1`. Pass the absolute path to a fresh copy of that example
to `cargo run --locked -p solidcraft --example solid-code-check -- <path>`.

Compact-mode write-back covers selected numeric defaults, a plate hole diameter
and one revolute joint on a pair of box components with declared frames. Other
compact models may only support preview. For general feature editing on an
attached compact design, export a copy first and use **Replace Source with
Editable History**. The desktop reader has no grant for external linked files.

## Optional typed joint references

See the same assembly with [typed ports](examples/refs-contract.tsx) and
[direct strings](examples/refs-strings.tsx). The component id is the occurrence
key in source. A ref is an optional local handle. Rename a handle and its uses
together without changing the occurrence id. Only declared frame ports are
valid for joint endpoints. Invalid direct strings fail during compilation.

[A hinged lid](examples/refs-lid.tsx) declares unrelated components from literal
box dimensions and named local port frames. The frame axes x and z are orthogonal
unit vectors. Angles are in degrees. Use one grounded parent per moving child.
Keep component and revolute elements in their own assembly. The host-approved
grammar allows no model file reads or imperative callbacks. The npm client runs
trusted application code. For untrusted documents use the restricted reader.

## Native assemblies and trusted links

[parity-assembly.tsx](examples/parity-assembly.tsx) creates one sketched Leg inside
a Mount, patterns its occurrence and places the Mount twice. The names in native
parameters refer to definitions in the design. Keep them unique. The element IDs
belong to the source and do not replace the engine's component names or IDs.

[parity-linked.tsx](examples/parity-linked.tsx) uses the first design as a structured
subassembly twice. Supply the local file explicitly with
`--asset mounts=mount.sc` or `build(module, { out, assets: { mounts: file } })`.
The host chooses the path. Only bind trusted native `.sc`, `.scprt` or `.scasm` files. A linkedDesign always
requests structure and reuse. Only literal numeric translations are accepted.
The functional equivalents are `assembly`, `native` and `linkedDesign`.

The standalone `solidcraft-tsx` reader recognizes the canonical `<history>` header.
For a manually formatted History document, use `solidcraft-tsx part.tsx --history --out part.sc`.
This validates literal TSX and sends one `code.apply` command to a fresh CLI session.
Edit parameters in that source directly. History links need an explicit `--asset`
for each local part with a matching file name, for example `--asset beam.scprt=parts/beam.scprt`.
History accepts `.sc` and `.scprt` parts without nested imports. The engine checks
that the part data still matches the link.

## Export a plate as editable TSX (experimental)

`documentToTsx` takes a parsed SolidCraft JSON design and returns source. Save a copy
of the design as plain `.json` first. To create a new file without overwriting edits,
run this in a Bun project that uses `solidcraft`.

```ts
import { writeFile } from "node:fs/promises";
import { documentToTsx } from "solidcraft";

const design = await Bun.file("plate.json").json();
await writeFile("plate.tsx", documentToTsx(design), { flag: "wx" });
```

Edit the defaults in `plate.tsx` and run `bunx solidcraft-ts build plate.tsx -o edited.sc`.
Keep the source alongside the design. Rebuilding creates a new document. The original
feature IDs stay in `sourceIds` for reference. The pattern uses the rebuilt hole as
its seed. SolidCraft assigns fresh IDs, file names and bookkeeping such as reserved
body names. A box with `keepCorner` keeps its lower corner fixed during timeline edits.

This first exporter accepts millimetre designs (formats 95 through 97) with three root
features in order. It needs a single new box, a simple hole drilled along −Z from
the top, and a rectangular pattern of that hole along X, Y or both.
Dimensions may be decimal literals or direct references to numeric user parameters
in mm or unitless counts. Unsupported fields, formulas, renamed model dimensions,
suppression and ambiguous seeds raise `CompileError`. The exporter does not read
`.sc` containers, merge edits into existing source or change native saving.

### Edit by ID in this checkout

Import `defineParams` and `model` as named values from `"solidcraft"`. Local aliases
such as `import { defineParams as dimensions, model as design } from "solidcraft"`
work too. Export one `const params` object through the imported parameter helper.
Each key is independently editable. Lowercase JSX tags use the package's JSX runtime.

The development tool uses the TypeScript parser without running the model. It accepts
flat TSX with one box followed by holes and patterns. A grid uses `count2` and `step2`
on the same pattern. Inspect `indexSource(source)` for the actual IDs. In this example
the pitch is a parameter and the seed has a literal diameter.

```ts
import { editSource, indexSource } from "./src/edit-source.ts";

const source = await Bun.file("plate.tsx").text();
console.log(indexSource(source));
const spaced = editSource(source, { op: "setNumber", id: "pitch", field: "default", value: 24 });
const drilled = editSource(spaced, { op: "setNumber", id: "drill", field: "d", value: 5.5 });
```

Each edit returns new source and preserves text outside the changed ranges. To edit a
linked diameter, change the parameter default. The editor rejects replacing a reference
with a literal or deleting an input still in use. Review the source before building.
Building executes the module, including any code outside the model.

## Functional calls and TSX with explicit parameters

[plate.tsx](examples/plate.tsx) uses `model` to render once with symbolic inputs.
Here is the same plate written with calls and a nested seed.

```ts
import { box, defineParams, hole, linearPattern, model, part } from "solidcraft";

export const params = defineParams({
  pitch: { type: "number", default: 20, unit: "mm", label: "Hole spacing" },
  diameter: { type: "number", default: 4, unit: "mm" },
  count: { type: "int", default: 3 },
});

export default model(params, ({ pitch, diameter, count }) =>
  part({ id: "plate", name: "Plate" },
    box({ id: "blank", name: "Blank", size: [pitch.mul(2).add(20), 20, 5] }),
    linearPattern({ id: "row", name: "Row", count, dx: pitch },
      hole({ id: "drill", name: "Drill", at: [10, 10, 5], d: diameter }),
    ),
  ),
);
```

Calls and TSX can be mixed. Both use the same `Operation` tree from `link(module).nodes`.
Use `.mul(number)`, `.add(...)` and `.sub(...)` for arithmetic. The native box length above
is `(pitch * 2) + 20 mm`. The native pattern keeps `pitch` and `count` editable.
Run `bun src/bin.ts build examples/plate.tsx -o plate.sc --param pitch=28` from this folder.

An editor can enumerate declarations with `parameterEntries(params)` in source order.
The key is the default ID. Changing a label or moving a declaration preserves it. To rename
`pitch` to `spacing`, keep `id: "pitch"` on the new declaration and update the uses in code.
Each operation requires a unique ID in the same namespace. These IDs belong to the source.
Native files keep their usual feature IDs.

Use `seed="drill"` to reference an earlier hole on the same body, or nest the hole as above.
Both create one hole and one pattern. Removing the referenced hole or moving it after the
pattern raises an error. The first `model` subset supports numeric and integer inputs,
`part`, `box`, `hole` and `linearPattern` with axis-aligned symbolic steps. Plain component
exports keep the existing numeric parameter inference.

## How it maps to SolidCraft

| TSX | SolidCraft |
|---|---|
| `defineParams` (number, int) | user parameters (`parameters.add`); every number in the tree that moves in proportion with one is written as an expression naming it (`size / 2 - 3`) |
| `<part name material>` | the body's name, its material (`material.assign`; PETG, ASA and TPU are made with `material.create`) |
| `<box>`, `<cylinder>`, `<cone>`, `<sphere>`, `<torus>` | `solid.box`, `solid.cylinder`, `solid.cone`, `solid.sphere`, `solid.torus` |
| `<extrude>`, `<revolve>`, `<loft>` with `<rect>`, `<roundedRect>`, `<circle>`, `<polygon>`, `<slot>` | a sketch (`sketch.create`, its curves with expression coordinates) and `solid.extrude` / `solid.revolve` / `solid.loft` |
| `<union>`, `<difference>`, `<intersection>` | the tool feature's own `operation` and `targets` (a box cut into the plate is one Box feature that cuts); `solid.combine` when the tool is itself a built body |
| `<fillet edges>`, `<chamfer edges>` | `solid.fillet` / `solid.chamfer` on the edges the selector picks |
| `<hole>` (diameter or `size="M3"`, `counterbore`, `countersink`, `head`) | `solid.hole` |
| `<linearPattern>`, `<polarPattern>` | `solid.pattern.rectangular` (a pattern of a pattern is one feature with two directions) and `solid.pattern.circular` of the features inside |
| `<translate>`, `x`/`y`/`z`/`at` | positions and sketch planes (expressions, so they follow parameters) |
| `<rotate>` | `solid.move` features on the body it turns |

Each feature is named after its element and source line (`Fillet mount.tsx:18`), so the timeline
points back at the TSX. An element this package cannot map yet is an error naming its line; nothing
is dropped. What could not follow a parameter is reported, never silently baked in: a number that
is not linear in a parameter (`60 / n`), and a parameter that changes the tree's shape (a count
used in `.map()`, a boolean).

## Selectors

`edges.vertical()`, `edges.top()`, `edges.bottom()`, `edges.parallel("x")`,
`edges.perpendicular("z")`, `edges.circles()`, `edges.radius(r)`, `edges.max("x")`,
`edges.min("y")`, `edges.within(min, max)`, `edges.index(...)`, and `.and()`, `.or()`, `.not()`.
Each is resolved against the body SolidCraft built at that step (`model.edges`), and the chosen
edges are passed as their midpoints, the pick SolidCraft's own tools record. SolidCraft then keeps
the fillet on those edges when the design rebuilds or a parameter changes. `edges.index` follows
SolidCraft's edge order, which changes when the body is built differently.

## Commands directly

```ts
import { Session } from "solidcraft";

const s = await Session.open();
await s.run("solid.box", { length: 60, width: 40, height: 8, body_name: "Plate" });
await s.run("file.save", { path: "plate.sc" });
await s.close();
```

`CommandParams` types every command's parameters. It is generated by `cargo xtask typescript` from
`solidcraft-cli commands --schemas` into `src/generated/` and is not committed, so it cannot drift
from the program.

## Finding solidcraft-cli

As the Python client: `$SOLIDCRAFT_CLI`, the CLI downloaded earlier for this package's version (in
the same user cache folder the Python client uses), a `solidcraft-cli` on `PATH` of the same minor
version or newer, then a download of this version's own from the GitHub release, checked against
its `SHA256SUMS.txt`. `SOLIDCRAFT_NO_DOWNLOAD=1` turns the download off.

## Tests

```sh
cargo xtask typescript --cli path/to/solidcraft-cli
cd typescript && bun install && bun run typecheck
SOLIDCRAFT_CLI=path/to/solidcraft-cli bun test
```

The tests build every example in `examples/`, check its volume against the value worked out by
hand, reopen the saved file with `solidcraft-cli eval` (which rebuilds the timeline), and change
each example's parameters in the saved design to check the history follows them.
