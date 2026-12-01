# RFC 0023: Manufacturing intent as a layer of the design, with a fabrication mode

| | |
|---|---|
| Status | Draft, open for comment |
| Started | 2026-11-30 |
| Apps | SolidCraft |
| Discussion | [#21070](https://github.com/tangency-labs/solidcraft/issues/21070) |
| Related | [#23738](https://github.com/tangency-labs/solidcraft/pull/23738) (RFC 0020, a Manufacture workspace for CAM and powder-bed builds; the boundary is section 2.2), [#24838](https://github.com/tangency-labs/solidcraft/pull/24838) (the first implementation: the intent layer, fabrication mode, show toggle and print bridges), [RFC 0018](0018-send-to-app.md) (handing an export to another program), [RFC 0002](0002-plugins.md) (plugins) |

## 1. Summary

A design should be able to say how it is meant to be made, without changing what it is. We call that **manufacturing intent**. Intent is a separate layer in the design file, next to the model and never inside it. It follows four rules.

1. **Intent never adds a timeline row and never changes the B-rep.** It is not a feature. It is attached to faces by their exact names, so it follows the design when the design is edited.
2. **A design-level fabrication mode picks the process.** The mode is none, FDM printing or CNC machining (more are listed under future work). A **Show manufacturing intent** toggle in the view draws the active intent in the model, whatever tool is open.
3. **One part, several processes.** An intent item can hold one value per mode. A hole is tapped M3x0.5 under CNC and takes an M3 heat-set insert under FDM. Same part, two ways; the model's hole stays as designed.
4. **Export applies the active mode on a copy.** FDM 3MF and STL get generated geometry (bridge discs, insert bores). CNC STEP and drawings get thread callouts, not changed geometry. The design file and the model never contain generated geometry.

This RFC defines that model. It is delivered in three pull requests (section 10): this RFC, then the layer with print bridges, then per-process hole intent.

## 2. Motivation

### 2.1 The problem

Some holes cannot be printed as drawn. A counterbore printed upside down has a wide opening below and a narrow hole above it, so the first layer of the narrow hole has nothing under it. A horizontal hole has a roof that starts in the air. Printers handle this with supports or by bridging, and the usual fix by hand is a sacrificial floor one layer thick that is drilled or peeled out afterward.

Today a person adds that floor to the CAD model. That changes the part: the model now has a skin that is not in the design, the drawing and the STEP file show it, and it has to be remembered and removed. The request in [#21070](https://github.com/tangency-labs/solidcraft/issues/21070) is to find these holes automatically and add the one-layer floor "separate from the actual CAD", toggleable, with detection that the person can override per circle.

The discussion made the model sharper. In the RFC issue's author's words: "for intent, like sacrificial floor, we want it to be visible in the model, but it has like a global toggle/config.... it doesn't go into the timeline. it doesn't alter the brep. another example is to change a hole from threaded (CNC) and heat set inserts for 3d printing, same part 2 ways."

So two examples drive the design.

- **The sacrificial floor (print bridge).** Wanted for FDM, meaningless for CNC. It is visible in the model while the intent is shown, but it is not part of the model.
- **The threaded hole versus the heat-set insert.** The same hole is tapped under CNC and takes a pressed-in heat-set insert under FDM. The model's nominal hole is one thing; each process reads it differently.

The same issue asks the larger question: where do manufacturing details for every process (FDM, CNC, laser, sheet metal, molding) belong? Its answer, which we adopt here, is that core SolidCraft owns what is wanted and where it applies, and a specific destination (a slicer, a CAM program) owns how to say it.

### 2.2 What this RFC does not cover

[RFC 0020 (#23738)](https://github.com/tangency-labs/solidcraft/pull/23738) proposes a Manufacture workspace for CAM and powder-bed builds: toolpaths, setups, stock, plates, supports and slices that regenerate when the design changes. This RFC stays out of that.

- **Here:** small, per-feature statements stored in the design (this hole needs a bridge; this hole is tapped under CNC and takes an insert under FDM), their display, and what an export adds to a copy of the model or writes as a callout.
- **There:** generating toolpaths, build plates and slices, regeneration jobs and staleness, and the workspace that hosts them.

The two meet at one point. Both need to refer to faces that survive edits, and both use the same exact face names. If RFC 0020 is accepted, its derived items may read intent items and the fabrication mode as inputs; this RFC does not depend on that and does not add anything RFC 0020 would have to replace.

## 3. Goals and non-goals

**Goals**
- Intent is a layer of the design and never changes a body or the timeline. Deleting every intent item leaves the model and its history byte for byte the same.
- Intent follows edits, because it is attached to exact face names.
- One part, several processes: a design-level fabrication mode, and per-mode values on an item.
- Intent is visible in the model through one view toggle, in every tool, not only inside the tool that made it.
- Export applies the active mode on a copy. The design file never holds generated geometry.
- Print bridges: automatic detection, a per-hole override, a clear display, and export discs.
- Everything is a command with an input and output schema. A programmatic call never opens a dialog.
- A model general enough that other intents and modes can be added without a new storage design.

**Non-goals**
- Toolpaths, slicing, build plates or a Manufacture workspace (RFC 0020).
- Putting generated geometry (floors, insert bores) in the model, in STEP, or in the saved design.
- Mesh-based detection. Decisions use exact geometry.
- Sending the file anywhere (RFC 0018 covers that).
- Designing the other intents and modes (section 9).

## 4. Design

### 4.1 Intent items

An **intent item** has a kind (`print_bridge` and `hole_process` in this RFC), a set of references to faces or edges by exact name, an on/off state of its own, and values. Items live in a new list in the design, the **intent layer**, outside the timeline. They are not features: they add no row to the history, add no body, do not appear in the model tree's geometry and cannot fail a rebuild.

When a name stops resolving after an edit (the face is gone, or merged so that the meaning changed), the item is shown as **detached** with a one-line reason and is left out of exports. Nothing is retargeted by guess. A split face resolves to its pieces the same way other face-name users in SolidCraft do.

### 4.2 Fabrication mode

The design stores one **fabrication mode**: none, FDM printing or CNC machining. It is a design-level setting, kept in the design file, not a Preferences row. The mode answers "how are we making this copy of the part right now", and it decides which intent applies.

- **None** (the default): the layer is stored and editable, nothing is drawn as active, and exports add nothing. A design that never sets a mode behaves exactly as it does today.
- **FDM**: print bridges and heat-set insert bores apply. Print values (section 4.3) are in use.
- **CNC**: tapped threads and other machining callouts apply. Print bridges do not.

The mode is chosen in the same place as the **Show manufacturing intent** toggle (section 7) and through a command. Changing the mode changes the display and the next export. It never changes a body.

### 4.3 Per-design print settings

For FDM the design also stores two values:

- **Print direction**, a vector, default +Z (up in the design's own axes).
- **Layer height**, default 0.2 mm.

These sit with the fabrication mode, not in Preferences. A design that never uses FDM stores nothing.

### 4.4 One part, several processes

An item can hold a value for each mode, and the active mode picks which one applies. Items that only make sense under one mode (a print bridge) hold a single value and are inactive under the others.

**Example: a threaded hole versus a heat-set insert.** A hole in the model is an ordinary round hole of its nominal diameter. Its `hole_process` item holds:

| Mode | Value | What the person sees and gets |
|---|---|---|
| CNC | Tapped M3x0.5 | A thread callout on the hole. STEP and drawings carry a cosmetic thread. |
| FDM | M3 heat-set insert | An insert bore drawn at the hole, with its diameter and depth taken from an insert preset. The 3MF or STL has the bore cut in on the export copy. |
| None | Nothing applies | The hole is the model's hole. |

Switching the mode switches what is shown and what is exported. The model's nominal hole stays as designed in every mode, so there is one part and one history.

**Example: a print bridge.** A `print_bridge` item has a value only under FDM. Under CNC or none it is stored but inactive.

### 4.5 Detection and print bridges

Detection reads the exact B-rep, never a mesh. For the current print direction it looks for two shapes.

1. **A downward-facing planar annulus or step where a smaller hole continues upward from a larger opening.** This is a counterbore printed upside down, or a hole that opens onto a ledge above. The step face points against the print direction, and a cylindrical wall of smaller radius rises from its inner loop.
2. **A horizontal hole roof.** A cylindrical (or other analytic) hole whose axis is perpendicular to the print direction, whose upper half is not supported by material below it within the overhang limit.

Each finding is a **suggested bridge**: the step plane, the outline to cover (the hole's inner loop on the step, or the roof's span), and the face names involved. Detection is deterministic and runs on demand and while intent is shown; it does not run on every edit.

A bridge's floor is one layer thick, from the step plane up by one layer height, covering the outline of the narrow hole.

Each bridge has one of three states.

| State | Meaning |
|---|---|
| Auto | Follows detection. A bridge exists while detection finds one. This is the default and stores nothing. |
| On | A bridge exists even where detection does not suggest one. |
| Off | No bridge, even where detection suggests one. |

Only On and Off are stored, as intent items keyed by the hole's face names. Every other intent item has a plain on/off. A person picks a hole's edge or face to cycle or set its state. Picking uses the shared selection controls; the tool offers Esc and Delete as the other tools do.

### 4.6 Display

When **Show manufacturing intent** is on, the active mode's intent is drawn in the model as a host overlay, whatever tool is open: each active bridge as a translucent disc at the step plane, each suggested-but-off hole as an outlined ring, each heat-set insert as its bore outline, each tapped hole as a thread callout. The toggle is global to the view. Intent is not shown only inside one tool.

The overlay is drawing only: it is not in the model tree's geometry, is not picked as part of the model, and is not exported by the view. Colors come from theme tokens, and the state is also written as text in the intent list, never by color alone.

### 4.7 Export

Export applies the active fabrication mode **on a copy** of the model, at export time. The design and its bodies are not touched.

| Export | Under FDM | Under CNC | Under none |
|---|---|---|---|
| 3MF, STL | One-layer bridge discs and insert bores, as generated geometry on the export copy | Unchanged | Unchanged |
| STEP | Unchanged | Cosmetic thread callouts on tapped holes; the geometry is not modified | Unchanged |
| Drawings | Unchanged | Thread callouts | Unchanged |
| SolidCraft design file | Never holds generated geometry | Never holds generated geometry | Never holds generated geometry |

- An export option **Apply fabrication mode** is on by default when the active mode has anything to add, and absent when it has nothing.
- In 3MF the discs are written as part of the same object as the body they sit under, so a slicer prints them as one part.

Meshes are used here for output only. Whether a bridge exists is decided from exact geometry (section 4.5).

## 5. File format

The design gains an optional **intent layer**, an optional `fabrication_mode`, and two optional print values. A design with none of them saves exactly as it does today. Each intent item is:

```
{ kind: "print_bridge", state: "on" | "off", faces: [<exact face names>], note?: string }
{ kind: "hole_process", enabled: bool, faces: [<exact face names>],
  per_mode: { "cnc": { thread: "M3x0.5" }, "fdm": { insert: <preset name> } }, note?: string }
```

Other values: `fabrication_mode` (`"none"`, `"fdm"` or `"cnc"`; absent means none), `print_direction` (three numbers) and `layer_height_mm` (a number); absent means the defaults. The intent layer holds items and values only: no meshes, no solids, no generated geometry.

The change goes in one new file in `crates/doc/src/format/pending/`, per the repository's rule, with an older-design test: a design saved before this change opens with no intent, no mode and no change in any body or history row. No default changes for existing designs, so no legacy value is needed. New kinds and new modes are added by name; a reader that does not know a kind or a mode keeps it and writes it back untouched.

## 6. Commands

Each has an input and output schema; none opens a dialog when called by a script, the control channel or an agent.

| Command | Does |
|---|---|
| `intent.mode.set` | Sets the design's fabrication mode (`none`, `fdm`, `cnc`). |
| `intent.show` | Turns the **Show manufacturing intent** overlay on or off. |
| `intent.list` | Lists intent items with their state, per-mode values and whether each is detached. |
| `intent.set_enabled` | Turns one intent item on or off. |
| `print.bridges.detect` | Returns suggested bridges for the current direction and layer height (step plane, outline, face names, state). Changes nothing. |
| `print.bridges.set` | Sets a hole to `auto`, `on` or `off`, by face or edge name. |
| `print.settings.set` | Sets the print direction and layer height for the design. |
| `hole.intent.set` | Sets a hole's value for one mode (a tapped thread, or an insert preset). Added in the third pull request. |
| `tool.manufacturing_intent` | Opens the intent panel for a person. |

The export commands (`file.save_mesh`, the 3MF, STL and STEP exports, and drawing export) gain a boolean parameter `apply_fabrication_mode`. Its default follows the rule in section 4.7.

## 7. UI

- A **Manufacturing intent** control in the view, with the fabrication mode choice (none, FDM, CNC) and the **Show manufacturing intent** toggle. This is one place, not one per tool.
- An intent panel with a list of items (name, kind, state, the value for the active mode, suggested or not), a pick in the viewport that sets an item's state, and the print direction and layer height fields under FDM.
- A line in the 3MF, STL, STEP and drawing export dialogs: **Apply fabrication mode**, with what it will add (for example "3 bridges, 2 insert bores").
- New strings go in `assets/locales/pending/`; no new Preferences rows; no new icon is required for the first version, and any added icon is original and recorded in ATTRIBUTION.
- Detached items appear in the list with their reason, and can be deleted there.

## 8. Alternatives considered

- **Model the floor in the CAD.** What people do today. It changes the part, leaks into STEP and drawings, and has to be removed by hand. Rejected: the point is that the model does not change.
- **Leave it to the slicer.** Slicers add supports or bridge infill, but they do not know that a floor is wanted, cannot be told per hole, and each does it differently. The intent should travel with the design.
- **A feature in the timeline.** It would be rebuilt and could fail, it would add a history row, and it would add a body. Intent items are references plus values and cannot fail a rebuild.
- **Two designs or two configurations for CNC and FDM.** Same part two ways would become two parts that drift apart. A mode on one design keeps one model and one history.
- **Intent shown only inside its own tool.** The person would have to open a tool to see what the export will do. One view toggle shows it in every tool.
- **Detect on the mesh.** Faster to write, but a decision about which holes need a bridge is a model decision and must use exact geometry (the repository's mesh-decisions rule).
- **Put it all in a Manufacture workspace.** That is RFC 0020's scope. Per-feature intent is useful without a workspace and should not wait for one.
- **A per-process plugin from the start.** Core knows what is wanted; plugins can later translate it per slicer. Starting in core keeps one stored form.

## 9. Future work

Listed, not designed here:
- More fabrication modes: laser cutting, sheet metal, resin printing, molding, each with its own intent kinds and checks.
- Other FDM intents: seam position, support enforce and block, modifier and infill regions, per-region settings written into 3MF.
- Other CNC intents: setups, tolerances, and fixture or tab hints.
- Slicer hand-off that passes intent through a slicer's own project format, possibly through RFC 0018 targets.

## 10. Delivery

1. **PR 1 (this RFC).** Text only, for comment.
2. **PR 2 ([#24838](https://github.com/tangency-labs/solidcraft/pull/24838)).** The intent layer and its file format, the fabrication mode, the **Show manufacturing intent** toggle, and print bridges (detection, per-hole state, overlay, FDM export discs).
3. **PR 3.** Per-process hole intent: a tapped thread under CNC against a heat-set insert under FDM, with insert presets, the overlay for both, the FDM insert-bore export, and thread callouts in STEP and drawings.

## 11. Open questions

1. Where do insert presets live: built into the app, in the design file, or in a user library? We lean to a small built-in set plus a user library, with the design storing the preset's values so it opens the same elsewhere.
2. How does a design with no mode behave? We lean to: intent is stored and listed, the overlay shows nothing as active, and exports add nothing. Should the overlay instead preview all modes dimmed?
3. How is intent shown in drawings? Thread callouts under CNC seem clear. Should a drawing under FDM show insert bores as notes, or nothing?
4. Should the horizontal-roof check use a fixed overhang limit, or one set with the layer height? We lean to a fixed, documented limit as a tool option.
5. A bridge for a hole that is not circular: cover the full inner loop, or only the span? We lean to the full loop.
6. Should the 3MF discs be a separate object or merged into the body's mesh? A separate object lets a slicer drop them; merged is simpler for every program. We lean to merged.
7. If RFC 0020 is accepted, should its regeneration read intent items and the fabrication mode directly, or through a small read command?
