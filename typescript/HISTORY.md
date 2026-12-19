# Editable feature history

## In SolidCraft

Open a writable design and choose **File → Enable Code**. Toggle the Code panel with
**{}** beside Assistant. Normal designs remain unchanged until you opt in. For a new
compact example, use **Home → Experiments → New code-based design**. To switch that
example to the full feature history, export a copy of the compact source and choose
**Replace Source with Editable History** in the editor's context menu. This explicit
conversion replaces the compact syntax, including any comments, in one undo step.

### Navigate between the model and the code

Use the applied source with no pending edits or conflicts.

- Select one feature in History. The panel reveals its declaration by native ID.
  If you have keyboard focus in the editor, right-click and choose **Select source**.
- Pick a face or sketch entity in the viewport. Code follows History's selection
  when it resolves to an indexed feature. A single edge pick checks the current
  point, persistent edge name and incident faces. A round or chamfer also has to
  match the feature's recorded input edge. A stale point, copied or ambiguous
  edge, imported edge without local provenance, or multiple selection has no
  source jump. Select the intended feature in History instead.
- Place the caret inside a feature declaration, right-click and choose
  **Show in History**. This selects and reveals the feature in the Browser or
  the separate History panel, depending on your workspace.

### Complete code in the dock

Place the caret inside a token or at its start and press **Ctrl+Space**. Use the
arrow keys to highlight a suggestion, **Enter** or **Tab** to accept and **Esc**
to dismiss. Continue typing to narrow the list. The editor replaces the current
token in the draft, keeping the surrounding source. Applying is separate.

Try the following in an attached design or a TSX file.

- In a History feature's `type="fillet"`, put the caret before the first letter
  to list common feature kinds or after `fi` to narrow the choices.
- In a feature, type a field prefix such as `rad` after `type="fillet"`.
  Dimension expressions can reference parameters declared earlier in the file.
  Sketch IDs and the compact starter's pattern seed are suggested where known.
- In a compact `<native>` element, complete `command="solid.fil"`. Command IDs
  come from the same allowlist as the embedded reader. Once the command is
  known, its registered schema supplies top-level `params={{ ... }}` fields.

These are local, context-sensitive suggestions. The list of common History
kinds and fields is partial. A completion does not validate geometry or provide
general TypeScript inference.

### Edit and check a design

Change a dimension in the panel. After 350 ms without typing, SolidCraft checks
the draft in a scratch session. New edits cancel the previous check. The editor
shows errors above the code. Right-click and choose **Go to problem** when the
error identifies a source location or feature. Some engine errors have no range.

Press Ctrl+Enter (Cmd+Enter on macOS) to apply. A failed check leaves the applied
design intact. Double-click the same feature in History, change the dimension
in its native editor and confirm. Design undo and redo move both together.
Save to a native container. Save includes only the applied revision, so use
**Export TSX copy** to keep a draft separately.

For an additional check of the current pose, right-click applied code and choose
**Check Geometry**. Use **Cancel geometry check** to stop it. Step through the
findings and click a body name to reveal its linked feature. Review positive overlap,
contact, positive gaps below 0.1 mm and three-axis milling findings separately.
Contact may be deliberate. An untested check establishes nothing about clearance
or machinability. This manual scan does not run after every edit.

### Completions in an external editor

Configure the editor's TSX language client to start the
[stdio language server](language-server/README.md) from this checkout. Open a
TSX buffer and invoke the editor's completion command (often Ctrl+Space) or type
`<`, `.`, `"` or `{` in a supported context. Use Go to Definition for supported
references and the symbol outline for declarations. The server sends diagnostics
as the buffer changes. It has separate scan thresholds and cannot open linked
parts. The native Code panel uses its own completions, checks and navigation.
It does not need the external language server.

### Build a linked assembly in SolidCraft

An existing native assembly can use **File → Enable Code** and its held part
geometry directly. For a separate static History source, use these steps.

1. In a Code panel, right-click and choose **Open TSX**. Enter the absolute path
   to a writable copy of the source and choose **Open TSX**, then **Build and open**.
2. Select the requested direct native parts in the file picker. Multi-select
   files in one folder. If more parts are needed, the picker opens again.
   Cancel to abandon the build. A folder or a path in the code never authorizes
   reading its contents.
3. The builder checks names and content fingerprints, validates the source and
   writes a new native copy in a separate build directory. Wrong, duplicate,
   missing or changed parts prevent the build. The next fresh build requires
   a new selection. The current desktop path covers direct, unconfigured
   `.sc` or `.scprt` parts, subject to the same restrictions as headless builds.

## Source

A design declares native parameters and features in evaluation order. Each
feature keeps its native ID across renames and reordering. The following source
uses a dimension expression. The reader fills in generated parameter and body
names. Generated files also preserve native document properties.

```tsx
/** @jsxImportSource solidcraft */
export default (
  <history format="solidcraft/96" units="mm">
    <parameter name="stock" expr="10 mm" unit="mm" />
    <feature id={1} type="box" name="Base" length="40" width="30" height="stock"
      corner={[0, 0, 0]} operation="new_body" />
  </history>
);
```

Edit the literal fields. Expressions such as `height="stock"` are native dimension
expressions. Keep the original ID when changing a feature. Use an unused positive
ID for a new one. Keep the named edge and face references, fallback pick data,
sketch constraints, component IDs and `<property>` records. The engine checks
the design schema, builds the features and reports failures. An ambiguous edit
that would discard an annotated field can be refused. A title derived from the
file name and transient selection are outside the source.

The reader parses a single literal JSX export without running a module. There
are no imports, callbacks or computed properties. The source has a 64 MiB limit
before ZIP compression. The History parser allows up to 4,000,000 tokens and
a nesting depth of 32. There is no 64-command or 64-feature limit.

The compact reader separately budgets 4 MiB each for input and lowered script,
16 MiB for output and 30 seconds for script execution. Memory, recursion and
cancellation checks still apply. The compiler and compact plate and joint
editors share a pre-parser check for at most 4 MiB of source, about one million
tokens, 64 nested delimiters and a cumulative expression cost of 128. Comments
consume bytes without being counted as nested code. Long flat sequences do
not consume a quota of 64 declarations, assembly children or emitted commands.
The compact editors still require their supported plate or joint syntax.

## Headless

Use a CLI from the same checkout. The TypeScript and Python command bindings
are generated from that CLI. In an existing session, call `code.enable` once,
read the source and pass its current revision with an edited source. A stale
revision is rejected. Read back the returned source after applying to see
generated fields. To build from source alone, use a fresh empty session and
omit the revision.

```ts
await session.run("code.enable", {});
const { source, revision } = await session.run("code.source", {});
// For the example above, change exactly one native parameter.
const changed = source.replace('expr="10 mm"', 'expr="12 mm"');
await session.run("code.apply", { source: changed, revision });
```

```py
session.cmd.code.enable()
pair = session.cmd.code.source()
session.cmd.code.apply(
    source=pair["source"].replace('expr="10 mm"', 'expr="12 mm"', 1),
    revision=pair["revision"],
)
```

For a static source file, use `buildHistory(text, { out: "part.sc" })` or
run this in the TypeScript package after installing the dependencies.

```sh
bun src/bin.ts build --history part.tsx -o part.sc
```

Use the explicit `--history` flag on untrusted input. Without this flag the
CLI also accepts programmatic modules, which execute as trusted code.
For a parsed native JSON part use `documentToTsx(doc, { mode: "history" })`.
Prefer `code.enable` on the actual native design if it has links or imports.

A fresh linked assembly build requires an explicit grant per direct native
part. Use `--asset beam.scprt=/absolute/path/beam.scprt` or pass the same
name-to-path mapping as `assets` to `code.apply`. The part name, content
fingerprint, body names and named faces must match. An attached assembly
keeps its held imports. Use the native link commands to change them.
The desktop editor never grants access to a path supplied by source.

The current fresh-build path covers flat linked native parts. It refuses
nested, structured and configured links, missing bodies, foreign imports
without their original carriers and separate drawing, mesh or media assets.
Source-only reconstruction cannot recover an imported B-rep from a name.
Old native files may undergo the usual native migrations when opened.

## Check a corpus

From the repository root with Python 3.10+ and a matching CLI on PATH,
supply a trusted directory of native parts and assemblies and a new output
directory outside it.

```sh
python scripts/solidcraft-history-check.py /path/to/parts /new/private/results --jobs 2
```

The tool copies the inputs, exports source, starts a fresh CLI with that source
and the approved parts, saves, reopens, and compares the native records and
geometry measurements. See `report.json` for individual outcomes. The work
directory contains private copies of the designs. Rebuilt B-rep bytes and face
order can differ across kernel versions. Matching invariants are useful
regressions and do not prove pointwise geometric equality.
