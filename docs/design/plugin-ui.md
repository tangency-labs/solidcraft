# Plugin UI from the UI kit

Status: asked for by the owner on 2026-11-28. This note replaces the hand-written widget list of
[RFC 0015](../rfcs/0015-plugin-ui-workspaces.md) section 1 with a vocabulary generated from the UI
kit itself. Everything else in RFC 0015 stays: data binding with `set-data`, node keys,
`repeat` and `update-layout` (section 1a), docking, panel limits, the plugin badge, and "data in,
commands out".

## Why

A plugin panel should look and behave exactly like a built-in one. Today it nearly does, but the
widget kinds are a second, hand-written list (`craft_plugin::ui::Widget`) with its own mapping onto
kit calls in `crates/ui-egui/src/panel_runtime/plugin.rs`. Each new plugin need then grows that
list, or a JSON Schema annotation such as `x-solidcraft-choice` (#23421), one widget at a time.
Each of those is a contract we keep forever, and each drifts a little from the kit control it
imitates.

So the kit becomes the vocabulary. A plugin names the kit control it wants and gives its props.
The host draws that exact control, the same function the built-in dialogs call. Which controls a
plugin may use is a short list in the kit that grows only in review.

## The model

A plugin sends a declarative **tree of nodes**. Each node is:

| Field | Meaning |
|---|---|
| `control` | The name of a kit control (`button`, `toggle`, `slider`, `label`, `row`, ...). |
| `id` | A stable id, unique in the panel: `[a-z0-9_-]`, at most 64 bytes. It is RFC 0015's node `key`. |
| props | The control's own props, typed by the control's marker (below). |
| `children` | Child nodes, for controls that hold others (`row`, `column`, `section`, `tabs`). |

- **The host draws it every frame** with the kit, in egui immediate mode. No plugin code runs while
  the host draws.
- **The host owns layout, theme, spacing, focus, scroll and the text cursor.** That state is kept
  per plugin, panel and node `id`, so it survives when the plugin sends the tree again. A text field
  keeps its draft and cursor until Enter or leaving it; a slider shows the dragged value while it is
  held.
- **Values belong to the plugin.** A control shows the value in its props (or at its bound data
  path). When the user acts, the host sends an event and keeps showing its own draft only until the
  plugin answers. If the plugin keeps the old value, the control goes back to it. This is how the
  built-in dialogs already work: the command's state is the truth.
- **Events go back by node id.** A control's event props name a manifest entry
  (`on-press`, `on-change`). The event carries the panel, the node `id`, the event kind and the
  new value. Entries run as ordinary commands, journaled and undoable, with their `read` or `edit`
  effect, so an agent can do over MCP anything a person does in the panel.
- **The plugin re-sends the tree, or a diff, when its own state changes**: the whole tree, a
  `set-data` for bound values, or `update-layout` operations keyed by node id (RFC 0015 section 1a).
  Never per frame. The section 1a rate limit applies.
- **No styling hooks of any kind.** No colours, sizes, fonts, margins, padding, alignment,
  CSS-like classes or custom drawing. The only choices are the semantic ones the kit itself offers:
  a button is `normal` or `primary`, a label is a `note`, `hint` or `heading`, a colour is a role
  (`accent`, `warn`, `series-3`). A prop kind for styling doesn't exist, so it can't be added by
  accident.
- **Unknown controls and props get a typed refusal.** Installing, `plugin test` and every
  `update-layout` refuse a tree that names a control or prop this build doesn't know, with
  `ui.unknown-control {control, needs-ui-version}` or `ui.unknown-prop {control, prop}`. If a tree
  reaches the panel anyway (a plugin built for a newer app, in an older one), only that subtree is
  drawn as the "needs a newer SolidCraft" placeholder. The plugin still loads; RFC 0015's
  "never refuse to load the plugin" holds.
- **Caps.** 512 nodes per panel, counting every repeated row as drawn. Depth 16. 32 props per
  node. Text props at most 4 KiB and printable. 1 MiB per panel with its data. 64 operations per
  `update-layout`. Over a cap is a typed `limit-exceeded` refusal and the panel keeps what it had.

On the wire the tree is JSON (and a flat list with child indexes in WIT, which has no recursive
types). Authors never have to write that JSON.

## The readable form: KDL

Plugin authors, and the people reviewing a plugin, read and write panels by hand. The form they
see in the docs and in a package is a **KDL** layout file (`layouts/<panel>.kdl`). KDL is a small,
documented node language ([kdl.dev](https://kdl.dev), spec 2.0) whose shape is our tree:

| KDL | Tree |
|---|---|
| node name | `control` |
| `id="..."` | `id` |
| other `key=value` properties | props |
| `{ ... }` block | `children` |
| `(bind)"/path"` | a prop bound to panel data: `{"bind": "/path"}` |

```kdl
// layouts/drill.kdl: a small drilling panel.
column id="drill" {
    label id="title" text="Peck drilling" style="heading"
    row id="mode" {
        toggle id="peck" label="Peck" value=(bind)"/peck" on-change="set_peck"
        toggle id="coolant" label="Coolant" value=(bind)"/coolant" on-change="set_coolant"
    }
    slider id="depth" label="Peck depth" unit="length" min=0.5 max=10 step=0.5 value=(bind)"/depth" on-change="set_depth"
    label id="hint" text="Retracts fully after each peck." style="hint"
    row id="actions" {
        button id="preview" label="Preview" on-press="preview"
        button id="post" label="Post" tone="primary" on-press="post"
    }
}
```

The same panel in the JSON underneath, which the host reads after parsing the KDL (and which a
plugin may also send directly at run time):

```json
{"control": "column", "id": "drill", "children": [
  {"control": "label", "id": "title", "text": "Peck drilling", "style": "heading"},
  {"control": "row", "id": "mode", "children": [
    {"control": "toggle", "id": "peck", "label": "Peck", "value": {"bind": "/peck"}, "on-change": "set_peck"},
    {"control": "toggle", "id": "coolant", "label": "Coolant", "value": {"bind": "/coolant"}, "on-change": "set_coolant"}
  ]},
  {"control": "slider", "id": "depth", "label": "Peck depth", "unit": "length", "min": 0.5, "max": 10, "step": 0.5,
   "value": {"bind": "/depth"}, "on-change": "set_depth"},
  {"control": "label", "id": "hint", "text": "Retracts fully after each peck.", "style": "hint"},
  {"control": "row", "id": "actions", "children": [
    {"control": "button", "id": "preview", "label": "Preview", "on-press": "preview"},
    {"control": "button", "id": "post", "label": "Post", "tone": "primary", "on-press": "post"}
  ]}
]}
```

Why KDL and not the alternatives:

- **JSON** is what we have today. It is fine for machines, but a panel of 40 rows becomes a wall of
  brackets and quotes that nobody reviews line by line. It stays the wire format.
- **TOML** is good for flat settings and bad at trees: nested children become `[[a.b.c]]` headers
  where the shape of the panel is lost.
- **YAML** has the shape, but its implicit typing (`no` is false, `1.10` is a number) is a bug
  source we don't need, and indentation errors silently move a control.
- **A Rhai builder** (`column("drill", [toggle("peck").label("Peck"), ...])`) reads well, and it
  matches the lean towards Rhai for plugin scripting. But it is code. The install screen, the
  approval hash, `plugin test` and an agent all need to read a panel without running anything. So a
  layout is data. When scripting lands, a Rhai (or Monty) script may *build* the same tree and send
  it at run time; the generated types below give it a typed builder for free, and what it sends is
  checked exactly like a KDL file.

KDL is one well-specified grammar with a maintained Rust parser (`kdl`, Apache-2.0), so the
mapping is one small function in `craft-plugin`, and JSON-to-KDL printing for the docs is the same
function backwards. A `.kdl` file and its JSON are the same tree; `plugin test` checks both
through one validator.

## Where the vocabulary comes from

**Each kit control opts in with a marker next to the function it exposes.** The marker is a
registry entry in the kit, in the control's own module:

```rust
/// In crates/ui-kit/src/actions.rs, beside `pub fn button`.
pub(crate) const BUTTON: PluginControl = PluginControl {
    name: "button",
    since: 2,
    summary: "A push button. Runs its entry when pressed.",
    props: &[
        Prop::text("label").required(),
        Prop::choice("tone", &["normal", "primary"]).default("normal"),
        Prop::flag("enabled").default(true),
    ],
    events: &[Event::press()],
    draw: |ui, node, out| {
        let tone = if node.choice("tone") == "primary" { Button::Primary } else { Button::Normal };
        let options = if node.flag("enabled") { tone } else { Button::Enabled(false) };
        if button(ui, node.text("label"), options).clicked() {
            out.press(node);
        }
    },
};
```

and the whole vocabulary is one list, `ui_kit::plugin_ui::CONTROLS`. A control that isn't on the
list can't be named by a plugin. Adding one is a visible diff to that list, plus a marker that
names its props: it goes to the owner like any other plugin-API growth (RFC 0015's "the widget set
is what gets reviewed"). I chose a registry entry over an attribute macro on the function: kit
functions take very different arguments (`&mut T`, option enums, ranges), so the few lines that
turn props into that call have to be written by hand either way, and a const entry keeps that next
to the control with no proc-macro build cost.

The `draw` line is the only hand-written part. From the markers, the build generates:

1. **A versioned JSON Schema and author types.** `cargo xtask plugin-ui` writes
   `docs/plugin-ui/generated/`:
   - `solidcraft-ui.v<N>.schema.json`: one definition per control, its props with their kinds,
     ranges, choices and defaults, and the node shape (`control`, `id`, `children`).
   - `solidcraft-ui.d.ts`: TypeScript types for the tree, one interface per control.
   - `solidcraft_ui.rs`: Rust types and builders for plugin crates (no dependencies but `serde`),
     so a plugin writes `Button::new("post").label("Post").tone(Tone::Primary).on_press("post")`.
2. **The host's dispatch and checks**, from the same list at compile time: control name to marker,
   prop parsing and the typed refusals, the caps, and the event kinds a control may send. The
   renderer for a node is that control's `draw`, so a node is always drawn by the exact kit call the
   built-in UI uses. Nothing here is a checked-in file, so it can't drift.
3. **A reference page**, `docs/plugin-ui/controls.md`: each control with its summary, props,
   defaults, events and the version it arrived in, and its KDL and JSON forms.

**CI checks that the generated files are current.** A kit test regenerates them in memory and
fails with "run `cargo xtask plugin-ui`" when a committed file differs, the same way the
TypeScript and catalog checks work. The schema is also what the engine uses to check a tree at
install time and in `plugin test`, headless, without linking egui: it embeds the generated
`schema.json`, so the CLI and the app refuse exactly the same trees.

**The marker check.** `cargo xtask plugin-ui` refuses a marker whose prop is named like styling
(`color`, `size`, `font`, `margin`, `padding`, `width`, `height`, `style` other than the
label's semantic roles). It is a lint; the review is the real gate.

## Versions and compatibility

- **One number.** The vocabulary has a single version, the `ui_version` plugins already declare.
  Every control, prop, choice value and event in a marker carries `since`. The schema file for
  version N contains exactly what was there at N.
- **A plugin declares the version it targets** in its manifest (`"ui_version": 2`) and is checked
  against that version's schema. A tree that uses something newer than its declared version is
  refused at install, so a plugin can't depend on a prop by accident.
- **A host newer than the plugin** accepts every older version. Nothing is ever removed or changed
  in place within the `craft:plugin@0.x` line.
- **A host older than the plugin** refuses the install with "needs SolidCraft with plugin UI
  version N". A panel that still reaches it draws the placeholder (above).
- **A control gains a prop:** the prop must be optional with a default that keeps the old look and
  behaviour; `ui_version` goes up by one. Adding a required prop, changing a prop's kind, or
  narrowing its range is not allowed.
- **A choice gains a value:** same as a new prop; an older host refuses the newer value as
  `ui.unknown-prop`.
- **A control loses a prop, or a prop is renamed:** the old prop is marked `deprecated` with the
  version, is still accepted, and maps onto its replacement in the marker. The reference page lists
  it as deprecated. It is only dropped in a new major package version, and the host keeps reading
  the old version's trees through that mapping.
- **A kit control changes how it looks.** Plugins follow it, as built-in dialogs do. That is the
  point: "native" includes getting the kit's improvements for free.

## Migration

**#23337, layouts in their own file, is the first user.** Its file mechanism (path rules, the
256 KiB per file and 1 MiB per plugin budgets, reading at manifest load so install review and the
approval hash see the whole layout) is exactly how a `.kdl` layout reaches the host. The steps:

1. #23337 lands as it is, for JSON layout files.
2. The prototype (below) adds `controls` panels behind the plugin-panel path.
3. A layout file may then be `layouts/<panel>.kdl` or `.json`, holding a control tree; inline
   manifest layouts stay JSON. The job-list book example moves to a `.kdl` file.

**Existing `ui_version: 1` panels keep working, through one renderer.** At load, the host
translates each v1 widget into the tree, so there is a single drawing path:

| v1 widget | Control |
|---|---|
| `group` | `column` |
| `tabs` | `tabs` (the kit's `segmented` above its child) |
| `split` | `split` |
| `toolbar`, `button` | `row` of `button` |
| `form` | `form` of rows (`number_row`, `length_row`, `toggle`, `choice_row`, `text_row`, `selection_row`) |
| `item-list`, `item-tree` | `list`, `tree` |
| `table` | `table` |
| `text`, `empty-state`, `progress` | `label`, `empty_state`, `progress` |
| `chart` | `chart` |

**Plugin dialogs (the JSON Schema forms of entries)** stay as they are for authors: an entry's
`input_schema` still makes its dialog. Underneath, the host builds the dialog as a control tree from
the schema (a `number` property is a `number_row`, a string `oneOf` is a `choice_row`, and so on),
so dialogs and panels share one vocabulary and one renderer. `x-solidcraft-choice` (#23421) becomes
the mapping "this property is drawn by the `icon_choices` control" and is kept for the plugins that
use it. New presentation choices are made by naming a control, never by a new `x-solidcraft-*`
annotation. A later step can let an entry ship an optional `dialog` layout (a KDL tree whose
controls bind to the schema's properties) for a dialog that wants sections or a different order.

## Prior art

Blender add-ons draw panels by calling `layout.row()`, `layout.prop(obj, "name")` and
`layout.operator("mesh.foo")` in a `draw()` method that Blender re-runs on every redraw; the result
is drawn with Blender's own widgets and theme, so add-ons look native and get every theme and DPI
change for free. That is the model here, with one difference: Blender runs the add-on's Python in
process on every redraw, and we can't run sandboxed plugin code per frame, so the plugin sends the
tree as data and the host does the per-frame part. VS Code offers both paths: contributed views
(tree views, the welcome view, settings) use a fixed vocabulary and look native but can do little;
webviews are full HTML pages in an iframe that can do anything but look foreign, theme themselves
by hand, break keyboard and screen-reader conventions, and are a large security surface. A fixed
native vocabulary is right for us: the panels match the app, follow the theme and the colour-vision
setting, keep the shared keyboard and focus rules, publish the same handles to UI scenarios and the
control channel, draw in the web build, and stay drivable by agents. HTML would mean shipping and
sandboxing a browser engine, and every plugin panel would be a little different from ours.

## The prototype

Stacked on this note, kept behind the plugin-panel path:

- Four kit controls opt in: `label` (`ui_kit::text`), `button` (`ui_kit::button`), `toggle`
  (`ui_kit::checkbox`) and `slider` (`ui_kit::slider`), plus the `column` and `row` containers.
- `cargo xtask plugin-ui` generates the schema, the TypeScript and Rust types and the reference page
  for them, and a test fails when they are stale.
- A panel widget `controls` (manifest JSON only, `ui_version` 2) holds a tree. The host checks it
  against the vocabulary, draws it with the controls' `draw`, and sends press and change events by
  node id to the named entries.
- One example plugin panel draws from a tree and receives the events, in a test.

Not in the prototype: KDL parsing, the v1 translation, the WIT form, `update-layout` on trees, and
the dialog migration. Those follow once the note is merged.
