# UI architecture: modules, one vocabulary, layouts as data, hosts per form factor

Status: accepted (2026-12-05). Decisions D1–D18 are what PRs cite; changing one means amending this file in the same PR (D8). The implementation runs in milestones M0–M7, tracked on the umbrella issue.

## 1. The goal, sharpened

The request was "modules define purpose and content; renderers place them". That is necessary but not sufficient, because the three upcoming scopes vary different things:

| Scope | Varies | Must not vary |
|---|---|---|
| Familiar layouts (SolidWorks-, Onshape-, Shapr3D-style) | **where** surfaces sit and **which presenter** shows a role (ribbon vs. command manager vs. contextual palette) | content, commands, behaviour |
| Tablet | **how** each element is presented (touch targets, no hover, sheets, segmented choices, number pad) | content, arrangement semantics |
| VR | both, plus input (ray, hands), spatial anchoring, its own frame clock, possibly its own process | content, intents, commands |

These are three independent axes: **content** (what), **arrangement** (where; per familiarity), **presentation** (how; per form factor). A two-layer "module + renderer" design merges arrangement into presentation and makes every renderer re-implement every layout (hosts × layouts). So:

```
           describe(cx)                         layout catalogue (data)
 Module ───────────────▶ Node tree (data) ───┐  role → band/zone + presenter variant
   ▲                                          ▼
   │ handle(intent)                 Host (form factor): desktop │ touch │ vr │ agent │ test
   │                                          │
   └────────── IntentQueue (shared, ordered) ◀┘
```

## 2. What already exists and is kept

- `panel-layout` placement (zones, `PanelSpec`, reducer, `LayoutEnvelope`, `CatalogueState`, `layout.*`/`panel.*` commands) is **the** arrangement store; it is extended, never duplicated (D4).
- `views` stays a separate, design-saved concern (tiles, pop-outs).
- `ui-kit` stays the egui widget library; it becomes the home of desktop/touch presenters.
- `ui-text` (egui-free i18n) is used by descriptions as message ids.
- Commands remain the only way to change the model.

## 3. Decisions

### D1. One content vocabulary: crate `ui-intent`
New shared crate `crates/ui-intent`: toolkit-free, wasm, `serde` + `schemars`, depends only on `ui-text` and std. Contents:

- **`NodeId`**: stable, locale-independent path (`browser/row/feature:42`, `catalog/solid/create/solid.extrude`). Also the automation and accessibility identity (D9).
- **`Text`**: `Msg(id, args)` | `User(String)`. Never pre-translated.
- **`IconRef(name)`**. Textures and painters belong to hosts.
- **`ActionRef`**: `Command { id, params }` | `Ui(UiAction)`; `UiAction` is a typed serde enum. No stringly `ui.*`, no `"-"`/`"#"` sentinels.
- **State**: `Availability { Enabled | Disabled(Text) | Hidden }`, `checked`, `pressed`, `busy`; `help: Option<Text>`, `shortcut` on actions.
- **Hints (a host may ignore them; there is never geometry)**: `Priority { Essential | Primary | Secondary | Overflow }`, `Emphasis { Normal | Accent | Danger }`, `Tint(AccentRamp)`, `Density`, `Anchor { Screen | Viewport(corner) | World | Entity(ref) | Hand }`, `Flow { Stack | Inline }`, `Continuous` (for values edited by dragging).
- **Node kinds (18 variants, closed; purposes are sub-enums):**
  - Structure: `Group { purpose: Section | Steps | Tabs | Disclosure | Toolbar | Inline }`, `FocusScope`, `Modal`
  - Text: `Text { role: Heading | Body | Note | Hint | Caption }`, `Readout` (read-only labelled value)
  - Actions: `Action`, `ActionSet { purpose: Plain | Split { default } | Gallery | Exit, reorder: Option<MoveRules> }`, `Menu` (may contain values and submenus), `Separator`
  - Values: `Value { ty, value, revision, constraints, commit: OnChange | OnRelease | OnSubmit }` with `ValueType` = `Bool | Number{unit,range,step} | Integer | Length | Angle | Expression | Text | Search | Color | Choice{options, cardinality} | Reference{filter, multiplicity}`
  - Collections: `Collection { shape: List | Tree | Table, columns, source: RowSource, selection_actions, reorder, drag: Option<DragPayloadKind> }`; each row carries its own `actions` (Action nodes whose ids are children of the row id), and `selection_actions` act on the current selection, so every action has its own `NodeId`
  - Streams: `Feed`, `Notice { severity, actions, lifetime }`, `StatusItem`, `Progress`, `Attention` (a pulse or reveal request toward another node)
  - Deferral: `Deferred { key }` (lazy submenu, option-preview figure, long pick list; the host asks the module to fill it on demand)
  - `Canvas { kind: CanvasKind, data, fallback }` (D7)
- `validate()` and a published JSON Schema.

Tool forms and completion actions live in `solidcraft_ui_intent::form` and `solidcraft_ui_intent::tool`. The adapter (D17) uses these form types. `ui-kit::Item` is replaced by menu nodes and `ui-kit::Menu` becomes the desktop menu presenter.

### D2. Snapshot + intent, with an explicit interaction contract
```rust
trait Module {
    fn id(&self) -> ModuleId;
    fn role(&self) -> Role;
    fn describe(&self, cx: &DescribeCx) -> Node;                    // pure read
    fn handle(&mut self, cx: &mut HandleCx, i: Intent) -> Outcome;  // the only write path
}
struct Intent { node: NodeId, instance: InstanceEpoch, act: Act, phase: Phase }
enum Phase { Live, Commit, Cancel }
enum Act { Activate, Set(Value), Select(..), Pick(..), Move{items,to}, Drop{payload,to},
           Rename(String), Expand(bool), Focus, Hover, Dismiss, Gesture(GesturePhase), Canvas(CanvasIntent) }
struct Outcome { effects: Vec<Effect> }   // FocusRequest{node,reason}, WakeAfter(dt), Close, OpenMenu{target snapshot}, …
```
Contract (every host and module obeys it):
1. **Order.** Intents are applied in arrival order, after presentation and before the next `describe`. If any were applied, the host runs **one settle pass** (describe + present again in the same frame, at most once) so dependent rows (hole extent → later rows) never flicker.
2. **Phases.** `Live` drives previews and is coalesced (slider drag, typing); `Commit` is the undoable step and fires plugin `on_change`; `Cancel` restores. `Value.commit` says which phase a host must send for that value.
3. **Text editing.** The host owns a local buffer, caret and IME composition, keyed by (host instance, `NodeId`). It sends `Set(Live)` per change and `Set(Commit)` on submit/blur; it keeps its buffer while focused and while the module's `revision` still equals what it last acknowledged; a newer revision from elsewhere (slider drag into a focused box) replaces it. Completion popups are presenter-owned; candidates come from the module.
4. **Focus.** Modules request focus via `Effect::FocusRequest { node, reason: Auto | User }`; hosts report focus with `Focus` intents; `FocusScope`/`Modal` define order and trapping. Touch hosts may decline `Auto` (as `touch_keyboard.rs` does).
5. **Staleness.** `InstanceEpoch` names the module instance (dialog session, document, menu-open snapshot). An intent whose epoch or referenced item no longer exists is dropped and logged, never applied to a replaced dialog or reordered reference.
6. **Context capture.** A menu or popover captures the target context it needs (pick point, sketch coordinates, screen-derived distances) at open, in `OpenMenu { target snapshot }`; its later intents use that snapshot.
7. **Time.** Animations and playback use `Effect::WakeAfter(dt)` and a `Tick` delivered as `Gesture`/`Canvas` intent with elapsed time; modules never read a clock themselves.
8. **Presentation-instance state** (scroll, open popups, folds per presentation, drag capture, measured widths) is host-owned, keyed by (host instance, `NodeId`), never visible to modules. Folds that are *document* state (Browser fold persisted with the design) stay module state.
9. **Undo.** The module declares, in its `Outcome`, what kind of change handling an intent made: `UndoClass::Document` (through commands), `Ui` (layout) or `None`. It is not a static property of the `Act`: `Set` on a tool draft changes nothing undoable, while `Move` in the Browser reorders features.

### D3. Roles: what a surface is for
Every module has one `Role`: `AppMenu`, `DocumentTabs`, `CommandCatalog`, `CommandSearch`, `SelectionFilter`, `ObjectTree`, `History`, `ToolPanel`, `Inspector`, `ViewNavigation`, `ViewportOverlay`, `Notices`, `StatusLine`, `Assistant`, `Library`, `Window`. Roles extend `ui_kit::Surface` (container purpose) to whole modules. Layouts place roles, so a plugin module with role `Inspector` lands where inspectors go in every layout.

### D4. Arrangement extends the panel-layout catalogue (no second preset system)
`LayoutEnvelope` v3 gains a `shell` section, stored and selected through the existing `CatalogueState`, `PresetKind`, workspaces and `layout.*` commands:
```
shell: {
  bands:      role → Band { Top | Bottom | Leading | Trailing | ViewportCorner(n) | Hidden }
  presenters: role → PresenterVariant   // "ribbon", "command-manager", "vertical-bar", "context-palette", "radial", "wrist" …
  hosts:      set of hosts this layout supports
}
```
- Panel roles keep using zones/sections; shell bands cover chrome roles that are not panels. `Zone` sides are renamed `Leading`/`Trailing` with serde aliases for `Left`/`Right`.
- `views` is not part of a layout (at most a default for new documents).
- **Classic** reproduces today pixel-for-pixel and keeps `CompatibilityPreset::Classic`'s permanence contract.
- **Familiar layouts** are built-in presets that copy **arrangement only**. Never another product's icons, labels, text or feature names (ground rules). Display names are "<Product> style" (owner decision 1).
- Settings profiles (#6237) reference a layout preset by id.

### D5. Hosts are form factors; presenters are per node kind and per role variant
```rust
trait Host {
    fn caps(&self) -> HostCaps;  // input sources (mouse, pen, finger, ray, hands), hover, pointer precision,
                                 // text-entry cost, producible intents (e.g. no Rename/Move in VR), 2D/3D, screen class
    fn present(&mut self, layout: &Layout, frame: &Frame, out: &IntentSink);
}
```
- **Shared intent queue**, multi-instance: the main window, native pop-outs and a VR compositor on its own clock all post to one ordered `IntentQueue`, drained once per main frame. A host never calls modules directly.
- Each host provides a **generic presenter for every node kind** (a new module works everywhere on day one), **role presenters** for the variants it supports, and **canvas presenters** for the canvas kinds it supports (fallback otherwise).
- Hosts: `desktop` (egui + ui-kit, today's look), `touch` (egui, coarse metrics, sheets, segmented, number pad, no hover-only affordances; #25639 builds on it), `vr` (#18712: wrist palette for `CommandCatalog`, world-anchored panels, `Hover` → model highlight, haptics as host feedback on `Activate`), `agent` (control channel: `ui.describe`, `ui.intent`), `test` (headless, unit tests).
- Host (form factor) × layout (familiarity) are independent; a layout lists the hosts it supports.
- Right-to-left mirroring happens only in hosts.

### D6. Commands remain the currency of change; command state moves down
Modules change the model only through `cx.run(id, params)`. Command *state* (`checked`, `pressed`) becomes a side table in a new engine file keyed by command id, computed from `Session` **plus a toolkit-free UI overlay** (running tool, open window), replacing `PERSISTENT_COMMANDS`/`shows_pressed`/`command_open`. `CommandInfo` carries it. Not new fields on `CommandSpec` (that file is touched by ~67 open PRs).

### D7. Canvas is the only escape hatch, and it is fenced
Inherently drawn things (horizontal timeline strip, motion plot, material spheres, navigator/compass, preference figures, hole/weld figures, sketch dimension boxes in model space) become `Canvas { kind, data, fallback }`: a closed `CanvasKind` with typed serde data, a mandatory semantic `fallback` node (the timeline strip falls back to a `Collection`), and `canvas-kinds.txt` that grows only by amendment. The ~40 single-tool `Accessory` variants are collapsed into `Value` types, `Group`s and a few canvas kinds.

#### Viewport controls and dimensions

The [viewport inventory](viewport-controls.json) records the existing paths for
[85 interactions](https://github.com/tangency-labs/solidcraft/issues/33761).
Run `cargo xtask viewport-controls` to check the case numbers and command IDs
against the current registry. The report groups cases by route, calls out known
gaps and lists commands outside the sample. Those commands include operations
without a viewport interaction. A reference to a command does not establish
coverage of every input, mode or device.

Each row names the mode, input, current owner and handler, candidate operation
or exclusion, preview and fallback. Source paths start in `crates/ui-egui/src`
unless they begin with `crates/`. An empty command list denotes shared behavior.
`test` points to existing evidence or the area to extend. `acceptance` records
what a migration must demonstrate. Treat the case and handler pairs as the frozen
legacy baseline. The existing `ui-modules` gate rejects additions to that list.
When converting a mode, remove its old handler in the same change.
Do not grant new tools a legacy exception. Keep ordinary selection, inspection,
navigation, freehand input and passive feedback with their existing owners.

**Ownership.** The active ToolPanel describes each writable field once. The D17
adapter keeps the same draft and field identities through folds and reflow.
The viewport indexes descriptions even for hidden cards. A selection measurement
belongs to ViewportOverlay only when the tool has no matching binding. Deduplicate
by semantic owner and binding key. Presenters share one accessible target and
one edit lock for overlapping write sets.

**Schema.** The 18 node kinds include Canvas. Its eleventh kind is
`CanvasKind::ManipulationSet` with closed operations referencing canonical
fields. See [the canvas inventory](../../crates/ui-intent/canvas-kinds.txt). Version 1
supports Span (one length), Turn (one angle), and Translate (two independent
lengths). Each operation names its evaluated datum and frame. The module
resolves the reference and checks feasibility. Fallback fields carry the value,
revision, availability and commit policy. Bindings declare millimetres or
radians, limits and write authority. Linked and result fields remain disabled.
A linked chain ends at an independent driver. A field has at most one spatial
writer in this version. Keep formulas outside that write set.

**Compatibility.** Validate the snapshot before projecting it. The wire host
calls `Node::for_manipulation_version` before serialization with the negotiated
version, or `None` if absent. An unsupported canvas becomes an unlabelled
section around its fallback. The section keeps the canvas ID and hints so the
module root, reveal and pulse targets and split defaults remain addressable.
The fallback and its fields retain their own IDs. Version 1 requires directly contained,
labelled Value nodes. Use `manipulation_schema()` for the canvas data schema
and `ManipulationSet::decode` for field and operation integrity checks.
Report fallback-only support separately from direct interaction.

**Surface recipe.** The toolkit-free Surface recipe has its own version and
starts with a named occurrence and face. The tool resolves these references
for the current model revision and supplies exact geometry to the shared
resolver. Spatial rays and exact points produce the same absolute placement
on the trimmed face, with its point, parameters and normal. An explicit
support change advances the draft revision and retains any named attachment.
If the attachment cannot be evaluated on the new face, the resolver refuses
the candidate. Indexed turns carry a legal index from the tool's angle list.
Modes without heading or editable span omit those values.

Manipulation canvas version 2 adds the closed Surface motion. Its binding
names the accessible support choice and three length fields. One candidate
names a capture-relative support, absolute point and optional attachment ID. Zero selects the
starting support. The following entries index the declared transition list.
The owner rechecks model revision and exact geometry before applying the
coupled write. A ray first selects a declared face. Each sample can take the
current sketch-point snap and must test it against that face's trim. A
snap on a shared edge can carry its identity across the crossing. An invalid
snap cannot become a free placement. Moving off the snap or using free input
produces an unattached sample. The owner resolves the candidate's attachment
ID in the current model before accepting it. Cancel restores the captured
draft and attachment. Carry an existing tangent with
the shared shortest-rotation transport across support normals. An ambiguous
half-turn requires an explicit new heading. Turn and Span use their own
bindings where the tool exposes those operations.

A version 2 host also accepts version 1 canvases. Project version 2 canvases
to their semantic fallback for version 1 and exact-only hosts before
serialization. The projected support choice and each coordinate retain
their Value node IDs and revisions. A writable Surface fallback requires
revision-bearing SetAt and Activate. Read the revision from the projected
Value node and use the projected Submit and Cancel action IDs. A host
without SetAt can display the fields and must report editing as unsupported.
Submit sends the staged support and point to the same owner for validation.
A field cancellation must come from a field that contributed to that
attempt. The Cancel action can discard the whole attempt. The egui presenter
renders a single enclosed cross with the shared capture and picking paths.

**Editing.** Queue exact input on the original node. A manipulation field uses
the revision-bearing form of Set (`Act::SetAt`). Send the observed field
revision on the first write and keep it through Live, Commit and Cancel,
including both fields of a pair. An unversioned Set can still serve ordinary
fields. A host that cannot send the attempt revision must refresh or hand
off editing to a current presenter. Direct input uses D2 phases
with a typed Begin inside Live, absolute updates, a final value on Commit and
a capture ID on Cancel. Preserve Begin and terminal events in queue order.
Coalesce only intermediate updates to the same capture. Resolve targets from
the operation on the receiver.
Reject stale epochs, revisions and captures. The same validator handles both
routes. Discard superseded previews. For tool drafts, Cancel restores the starting
draft and only Apply records document history. Direct document edits retain
their existing command and undo boundary. Verify live contact behavior
separately from scratch previews (case 45).

The [panel adapter](https://github.com/tangency-labs/solidcraft/pull/31874)
must preserve the same field IDs. Connect capability negotiation and projection
to each wire host before exposing a production tool. Keep new operation and
intent variants subject to D8.

**Registering a command.** Add a definition to `tools::REGISTRATIONS`. A
command that never opens a tool gives its reason in `NonInteractive`. For an
interactive command, call `form::registration::Mode::bind` on each mode's
borrowed fields, including collapsed cards. Use the same stable parent and
child IDs as the panel. Give each command input one route, and use
`parameter: None` for draft-only fields. A system input needs a reason.
Spatial fields left in the panel need a reason and a reviewer per field.
When a panel borrows its fields in several batches, collect them with
`Visit::batch` and finish once. For an expression driver, use `Visit::evaluate`
with the controller's evaluator and retain the authored string. A grouped
pick can supply several explicit schema paths through one role. See
`registered_depth` in the ui-intent vocabulary tests.

The registry test compares each mode with the input schema, including
`profile.id`, `rows[].height` and tuple components such as `point[0]`.
Supply an explicit inventory only if the schema is absent. A finite top-level
`mode` enumerates required modes. Check other mode lists during review.
When migrating a legacy tool, remove its ID from `xtask/viewport-legacy.txt`
and register the whole command. The exemption list can only shrink.

**Editing a version 1 set.** The payload of `Act::Canvas` follows
`manipulation_edit_schema()`. Begin (Live) names the operation and capture
at the current driver revision. Update (Live) and Commit supply an increasing
sequence and an absolute span, turn or pair. Cancel names the capture. The
queue supplies the host identity. It preserves all canvas events and only
coalesces adjacent live field sets from the same host, instance and node.

The owning module routes these events through `handle_from` to one
`EditSession` per coupled draft. All independent fields share a revision.
Route scalar Set through the same reducer. For coupled exact input, route
both fields and their accept and cancel actions through `handle_pair`.
The reducer checks current references and constraints on a draft copy.
Rejecting a candidate blocks Apply and invalidates outstanding work. Keep
the last valid drawing visible with the error. A preview worker must return
its tag and the module must check it before publishing geometry or errors.

Cancel or disconnect restores the captured draft including expression text.
Request a replacement drawing using the new preview tag for that revision.
An acquisition without movement keeps the current drawing request valid.
Replace the session with a new instance epoch on a mode or target change.

Release commits to the draft only. In the owning module's Apply handler,
check `EditSession::can_apply()` before reading `draft()`. Run the existing
command once through `Session::execute` and report document undo only for a
successful document mutation.

### D8. Vocabulary governance
Node kinds, value types, hints, roles, presenter variants and canvas kinds change only by amending this document in the same PR (label `vocabulary`, owner review). The counts are stated here (18 node kinds; their purpose sub-enums count as vocabulary too) so drift is visible.

### D9. One tree for automation and accessibility
`NodeId` is the handle. `ui.describe` / `ui.intent` replace label-keyed handles (`dialog:<label>`) and drawing-side `publish_target` over time. The desktop host **generates the accesskit tree** (role, name, order) from the description and maps `NodeId → egui::Id`, so agents, screen readers and tests share one source. `ui-registry` remains only for `NodeId → rect`.

### D10. Module code is toolkit-free, enforced
- `xtask/src/layers.rs` gets a **`TOOLKIT_FREE`** list (`ui-intent`, `panel-layout`, `views`, `control`, `ui-text`, `viewport`, `color`): these may not depend, directly or transitively, on `UI_CRATES`. (`NEUTRAL_CRATES` already means kernel-neutral; do not reuse it.)
- Modules start in `crates/ui-egui/src/modules/`; `cargo xtask ui-modules` forbids `egui`, `eframe`, `ui_kit` imports and `ctx.data` there.
- **`DescribeCx`/`HandleCx` are eight typed read interfaces**: document/model, selection/visibility, commands, workspace/views, tools/windows, browser state, preferences/customisation, contextual capabilities. Each module gets only the subset it needs. They start as thin facades over `&SolveApp`.

### D11. In-situ UI is ratcheted out
`xtask/ui-in-situ.txt` lists every surface still drawn without a description (seeded from the audit; `tool-panel-layouts.txt` folds into it). It only shrinks.

### D12. Preferences become a schema; the window becomes a module
Preference metadata (type, default, page, range, control, help key) moves to a toolkit-free schema so all ~214 fields declare a control. The Preferences window is a `Window`-role module generated from it; search reads metadata instead of drawing pages invisibly. Figures are canvas kinds.

### D13. Quality gates for every migration PR
- Classic on desktop is **visually unchanged** unless the PR says otherwise; the author captures before/after screenshots (AGENTS rule).
- Each module has a `test`-host unit test driving it only by intents, and shows up in `ui.describe`.
- Bench (`cargo bench -p solidcraft-ui-egui --bench ui_modules --features bench-support`, `docs/design/ui-architecture-bench.md`): warm idle, warm scroll, selection change, cold rebuild and ribbon-only frames on a ~5k-row fixture. Timings vary up to ~20% between runs, so the **hard gate is allocations and bytes per frame** (deterministic): no warm scenario may rise by more than 5%. Timing is compared by interleaved A/B (base and head alternately, at least 5 rounds each, same session); the median of per-round medians may not regress by more than 10%.
- Browser caching splits revision-keyed structure (session UID, `doc_revision`, `model_revision`, locale, theme, link mode) from per-frame overlays (selection, hover, search, folds). No selection generation is promised until `selection` is wrapped.
- `cargo xtask ui-modules`, `layers`, `ui-in-situ`, `wasm` pass.

### D14. Plugin UI is translated, never broken
Plugin UI v2 (`column`, `line`, `label`, `button`, `checkbox`, `slider`) and v1 (`Split`, `Chart`) are translated into nodes **each time the plugin sends its tree**: `line` → `Group{Inline}`, `label.role` → `Text{role}`, `tone` → `Emphasis`, `slider` → `Value{Number, Continuous, commit: OnRelease}`, `Split` → `Group` + `Flow` hint, `Chart` → canvas kind. Bindings and event routes are compiled at load; plugin-scoped ids, fallback values and the one-second optimistic draft are kept. The public schema does not change.

### D15. Drag and drop is typed and cross-module
`DragPayloadKind` (feature, body, occurrence, material, library item, file, …) on a collection or action; drops arrive as `Drop { payload, to }` to the target module, which validates against the current order (stale references are rejected per D2.5).

### D16. Hosts own chrome that is not content
Window caption buttons, title-bar drag regions, OS menus and resize grips are host chrome, not nodes. The macOS native menu is generated by the desktop host from the `AppMenu` module, which removes today's drift.

### D17. Migration bridge for tool panels: adapter first, rewrites later
A `Field → Node` adapter in `tool_form` builds the borrowed `Field`s each frame, snapshots them into nodes, and applies queued intents into the same `&mut` drafts on the next build (fields already have stable ids). All ~1,300 form call sites in ~80 files become description-producing without being edited. Native `describe`/`handle` rewrites then happen one tool family at a time, when that family's open-PR load is low. The adapter's double-build cost is measured in the bench.

### D18. End state
`ui-intent` (vocabulary + runtime), `panel-layout` (placement + layout catalogue with `shell`), `views`, `crates/app-ui` (all modules, toolkit-free, over the eight read interfaces), hosts: `ui-kit` presenters for desktop and touch, `vr`, agent host in `control`. `cad_ui` becomes `host.present(layout, frame, sink)`; `ui-in-situ.txt` and `canvas-kinds.txt` are the only lists of exceptions.

## 4. Rejected alternatives
- **Generic widget tree (DOM of rows, columns, buttons).** It puts layout into content; a VR or touch host would only redraw the desktop. Rejected for semantic nodes (D1).
- **Keep borrowed drafts and add a VR `ToolBody`.** In-process and same-frame only, no agents, keeps the presentation leaks in the trait (`fillet_setback_limit`, `font_families`, drag hooks). Rejected (D2), but kept as the migration bridge (D17).
- **One renderer per familiar layout.** Hosts × layouts. Rejected: layouts are data (D4).
- **A separate `ShellProfile` store.** Would duplicate `CatalogueState`, presets, size bounds and `layout.*` commands. Rejected for a `shell` section (D4).
- **Retained-mode toolkit swap.** Unnecessary: the description is retained data; presentation stays immediate-mode egui on desktop.

## 5. Owner decisions (2026-12-05)
1. **Familiar-layout names** use the real product name followed by "style" (e.g. "SolidWorks style", "Onshape style", "Shapr3D style"). Arrangement only; no icons, labels or text are copied (D4).
2. **#26033 is retargeted** onto `ui-intent`: it brings the tool form types into that crate alongside its semantic layouts (absorbs PR-12). The adapter (D17) then wraps the `ui-intent` form types.
3. **VR (#18712) and iPad (#25639) are not paused.** After the M1 gate their authors are asked to build on the intent queue and `HostCaps`.
