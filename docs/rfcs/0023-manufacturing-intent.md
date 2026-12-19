# RFC 0023: Manufacturing intent: add things to the model without changing it, starting with print bridges

| | |
|---|---|
| Status | Draft, open for comment |
| Started | 2026-11-30 |
| Apps | SolidCraft |
| Discussion | [#21070](https://github.com/tangency-labs/solidcraft/issues/21070) |
| Related | [#23738](https://github.com/tangency-labs/solidcraft/pull/23738) (RFC 0020, a Manufacture workspace for CAM and powder-bed builds; the boundary is section 2.2), [#24838](https://github.com/tangency-labs/solidcraft/pull/24838) (the first implementation: the intent layer, setups, show toggle and print bridges), [RFC 0018](0018-send-to-app.md) (handing an export to another program), [RFC 0002](0002-plugins.md) (plugins) |

## 1. Summary

**Manufacturing intent lets you add things to the model without changing the model.** A sacrificial floor under a hole, a tapped thread, a heat-set insert bore: each is visible in the model and each is part of how the part gets made, but none of them is in the timeline or the B-rep. A design should be able to say how it is meant to be made, without changing what it is. Intent is a separate layer in the design file, next to the model and never inside it. It follows these rules.

1. **Intent never adds a timeline row and never changes the B-rep.** It is not a feature. It is attached to faces by their exact names, so it follows the design when the design is edited.
2. **Setups pick the process.** A design has a list of **setups** and one active setup. Each setup names a process (none, FDM printing or CNC machining; more are listed under future work), what it covers (the whole design, a body or a part) and the process settings. A design with one setup behaves like a single design-wide mode. A **Show manufacturing intent** toggle in the viewer toolbar draws the active setup's intent in the model, whatever tool is open. The saved values live in a Manufacturing tab in Document Settings.
3. **One part, several processes.** An intent item can hold one value per process. A hole is tapped M3x0.5 under CNC and takes an M3 heat-set insert under FDM. Same part, two ways, as two setups; the model's hole stays as designed.
4. **Export matches the screen.** What you see on screen is what you export. File > Export includes the active setup's intent exactly when it is shown in the view, in any format, and says so. Exporting from a setup is the explicit "prepare for this process" route and always applies that setup. It writes that setup's prepared body, on a copy, in any format, STEP included: bridge discs and insert bores for FDM, cosmetic thread callouts for CNC. The design file and the model never contain generated geometry.
5. **Nothing changes until a person adds a setup.** Existing designs have no setups, so their exports are unchanged.

The core is generic: items attached to exact face names (later also to features) with an automatic, on or off state, a value per process, a list of setups with an active one, per-process settings with per-setup overrides, one view-only overlay toggle, a saved visibility (eye) per item, generic commands, and an export-from-a-setup hook. Each kind of intent (print bridge, hole process) plugs into it as one module and one registry line. Print bridges are the first kind.

This RFC defines that model. It is delivered in three pull requests (section 10): this RFC, then the layer with print bridges, then per-process hole intent. A contributor's review on #24838 shaped the setups and export rules below.

## 2. Motivation

### 2.1 The problem

Some holes cannot be printed as drawn. A counterbore printed upside down has a wide opening below and a narrow hole above it, so the first layer of the narrow hole has nothing under it. A horizontal hole has a roof that starts in the air. Printers handle this with supports or by bridging, and the usual fix by hand is a sacrificial floor one layer thick that is drilled or peeled out afterward.

Today a person adds that floor to the CAD model. That changes the part: the model now has a skin that is not in the design, the drawing and the STEP file show it, and it has to be remembered and removed. The request in [#21070](https://github.com/tangency-labs/solidcraft/issues/21070) is to find these holes automatically and add the one-layer floor "separate from the actual CAD", toggleable, with detection that the person can override per circle.

The discussion made the model sharper. In the RFC issue's author's words: "for intent, like sacrificial floor, we want it to be visible in the model, but it has like a global toggle/config.... it doesn't go into the timeline. it doesn't alter the brep. another example is to change a hole from threaded (CNC) and heat set inserts for 3d printing, same part 2 ways."

So two examples drive the design.

- **The sacrificial floor (print bridge).** Wanted for FDM, meaningless for CNC. It is visible in the model while the intent is shown, but it is not part of the model.
- **The threaded hole versus the heat-set insert.** The same hole is tapped under CNC and takes a pressed-in heat-set insert under FDM. The model's nominal hole is one thing; each process reads it differently.

The same issue asks the larger question: where do manufacturing details for every process (FDM, CNC, laser, sheet metal, molding) belong? Its answer, which we adopt here, is that core SolidCraft owns what is wanted and where it applies, and a specific destination (a slicer, a CAM program) owns how to say it.

### 2.1a Three tiers

Manufacturing intent has three tiers, and each has a clear home.

1. **Core: the intent layer and process-neutral kinds.** The layer (items by exact face name, a value per process, the setups, the overlay and the export hook) is core. So are kinds that mean the same thing for every process: a hole's fit and tolerance class, and a mating face with a fit (section 4.8).
2. **Process kinds register through the kinds registry.** Print bridges (floor and criss-cross), heat-set inserts, and hollowing with drain holes for resin are process kinds. They can ship built in or, later, come from plugins, using the same registry (section 4.3a).
3. **Setup workspaces read the intent; they don't author it.** A 3D-print setup workspace, or CAM (RFC 0020, #23738), reads the design's intent and uses it. Intent is authored on the model, so it stays with the design whatever workspace or tool later consumes it.

### 2.2 Scope: three separate topics

Three topics come up in this discussion. They are separate, and only the second is this RFC.

1. **Importing timelines from other CAD programs.** Out of scope. That is a conversion tool's job (turning another program's feature history into a SolidCraft timeline). It needs no intent layer and this RFC does not depend on it.
2. **Manufacturing intent.** This RFC: notes on faces, holes and edges (a bridge here, a fit there, a weld along this edge) that never touch the timeline or the B-rep.
3. **"Parallel timelines" (several histories of one part, one per process).** Not proposed. Setups make them unnecessary: one history stays the single source of the shape, and each setup applies its own intent on top of it (section 4.4a). Two histories would drift apart, and everything a second history would add is already a setup's intent.

[RFC 0020 (#23738)](https://github.com/tangency-labs/solidcraft/pull/23738) proposes a Manufacture workspace for CAM and powder-bed builds: toolpaths, setups, stock, plates, supports and slices that regenerate when the design changes. This RFC stays out of that.

- **Here:** small, per-feature statements stored in the design (this hole needs a bridge; this hole is tapped under CNC and takes an insert under FDM), their display, and what an export adds to a copy of the model or writes as a callout.
- **There:** generating toolpaths, build plates and slices, regeneration jobs and staleness, and the workspace that hosts them.

The two meet at one point. Both need to refer to faces that survive edits, and both use the same exact face names. If RFC 0020 is accepted, its derived items may read intent items and the setups as inputs; this RFC does not depend on that and does not add anything RFC 0020 would have to replace.

## 3. Goals and non-goals

**Goals**
- Intent is a layer of the design and never changes a body or the timeline. Deleting every intent item leaves the model and its history byte for byte the same.
- Intent follows edits, because it is attached to exact face names.
- One part, several processes: setups with an active one, and per-process values on an item.
- Intent is visible in the model through one view toggle, in every tool, not only inside the tool that made it.
- File > Export includes the active setup's intent exactly when it is shown in the view, and writes the plain design otherwise. Exporting from a setup always applies that setup. Either way the intent is applied on a copy, in any format, and the design file never holds generated geometry.
- Print bridges: automatic detection, a per-hole override, a clear display, and export discs.
- Everything is a command with an input and output schema. A programmatic call never opens a dialog.
- A model general enough that other intents and processes can be added without a new storage design.

**Non-goals**
- Toolpaths, slicing, build plates or a Manufacture workspace (RFC 0020).
- Putting generated geometry (floors, insert bores) in the model, in STEP, or in the saved design.
- Mesh-based detection. Decisions use exact geometry.
- Sending the file anywhere (RFC 0018 covers that).
- Designing the other intents and processes (section 9).

## 4. Design

### 4.1 Intent items

An **intent item** has an id, a kind (`print_bridge` and `hole_process` in this RFC), a target (exact face names), a state (**auto**, **on** or **off**), and a value for each process it applies to. Items live in a new list in the design, the **intent layer**, outside the timeline. They are not features: they add no row to the history, add no body, do not appear in the model tree's geometry and cannot fail a rebuild.

When a name stops resolving after an edit (the face is gone, or merged so that the meaning changed), the item is shown as **detached** with a one-line reason and blocks the export of any setup it belongs to (section 4.7). Nothing is retargeted by guess. A split face resolves to its pieces the same way other face-name users in SolidCraft do.

### 4.2 Setups

A **setup** is a saved way of making the part. It has an id, a name, a **process** (None, FDM printing or CNC machining; the list is extensible, see section 9), a **target** (the whole design, a body or a part) and a **profile**, which holds the process settings (for FDM: layer height, print direction, line width and minimum wall). The design stores a list of setups and an **active setup**. A design with one setup behaves exactly as a single design-wide mode did. Setups are saved in the design file, not in Preferences.

The active setup decides what the viewer shows and which intent applies.

- **No setups** (the default): the layer is stored and editable, nothing is drawn as active, and nothing is prepared. A design that never adds a setup behaves exactly as it does today.
- **FDM setup**: print bridges and heat-set insert bores apply. Print values (section 4.3) are in use.
- **CNC setup**: tapped threads and other machining callouts apply. Print bridges do not.

Setups are made and chosen in the **Manufacturing** tab of Document Settings (section 7) and through commands. The **Show manufacturing intent** toggle is separate and sits in the viewer toolbar. Changing the active setup changes the display. It never changes a body.

### 4.3 Per-process settings

Each process holds default settings, and a setup can override any of them. For FDM the values are saved in the design and edited in the Manufacturing tab of Document Settings:

- **Print direction**, a vector, default +Z (up in the design's own axes).
- **Layer height**, default 0.2 mm.
- **Line width**, the extrusion width, used for the criss-cross default (section 4.5).
- **Minimum wall**, the thinnest wall the profile allows (section 4.7).

The print bed is the body's lowest point along the print direction, and layer boundaries are multiples of the layer height from it (section 4.5). These sit with the setups, not in Preferences. A setup stores only the values it overrides, so a design that never uses FDM stores nothing.

### 4.3a Kinds: the extension point

Each kind of intent is a module in the engine. A kind names the processes it applies to, detects suggestions from the model, draws its overlay shapes, and applies itself to an export copy, returning warnings. Kinds are listed in one registry. Adding a kind is one new module plus one registry line, with no change to the core, the file format, the commands or the export hook.

The registry is keyed by a kind's string id, and a kind's values are typed but serializable data, so core code never matches on a closed list of kinds. That shape leaves room for a plugin to register a kind later, through a reviewed plugin API of its own. This RFC adds no plugin API: the intent layer is process-neutral core, and the first kinds ship in the engine.

### 4.4 One part, several processes

An item can hold a value for each process, and the active setup's process picks which one applies. Items that only make sense under one process (a print bridge) hold a single value and are inactive under the others. Two setups of the same part, one FDM and one CNC, give the two ways at once.

**Example: a threaded hole versus a heat-set insert.** A hole in the model is an ordinary round hole of its nominal diameter. Its `hole_process` item holds:

| Setup's process | Value | What the person sees and gets |
|---|---|---|
| CNC | Tapped M3x0.5 | A thread callout on the hole. STEP and drawings exported from the CNC setup carry a cosmetic thread. |
| FDM | M3 heat-set insert | An insert bore drawn at the hole, with its diameter and depth taken from an insert preset. The 3MF or STL exported from the FDM setup has the bore cut in on the prepared body. |
| No setup | Nothing applies | The hole is the model's hole. |

Switching the active setup switches what is shown, and exporting from a setup exports that setup's way. The model's nominal hole stays as designed in every setup, so there is one part and one history.

**Example: a print bridge.** A `print_bridge` item has a value only under FDM. Under CNC or with no setup it is stored but inactive.

### 4.4a Worked example: one design, several setups

Take a frame: a welded steel frame whose corner brackets are riveted in some builds and whose 3D-printed version is one merged part. The design has one timeline and one set of bodies. It has three setups:

| Setup | Process | Its intent items (examples) |
|---|---|---|
| Weld | Welding (future, section 9) | Fillet-weld beads on the joint edges; a "keep this face clear" note on the mating faces |
| Rivets | CNC or sheet metal (future) | A rivet on each bracket hole, with its size; a fit on the holes |
| Print, FDM | FDM printing | Print bridges under the counterbored holes; heat-set inserts in the bolt holes; the bodies merged on the export copy |

Switching the active setup shows and exports that version: under "Weld" the overlay draws the beads and an export writes the welded assembly with bead bodies on the copy; under "Rivets" it draws the rivets; under "Print, FDM" it draws the bridges and an export writes one merged body with a bridge floor in each hole. **Nothing is copied.** The bodies and the timeline are the same in all three. Editing the frame (moving a bracket, lengthening a tube) updates every setup at once, because each setup's items are held by face names that follow the edit. An item that no longer resolves is reported as detached in the setups it belongs to (section 4.1).

This is why parallel timelines are not needed (section 2.2): the three versions differ in what is added around the shape, and that is exactly what intent holds.

### 4.5 Detection and print bridges

Detection reads the exact B-rep, never a mesh. For the current print direction it looks for two shapes.

1. **A downward-facing planar annulus or step where a smaller hole continues upward from a larger opening.** This is a counterbore printed upside down, or a hole that opens onto a ledge above. The step face points against the print direction, and a cylindrical wall of smaller radius rises from its inner loop.
2. **A horizontal hole roof.** A cylindrical hole whose axis is perpendicular to the print direction. The bridge is a strip at the plane tangent to the roof's top (the apex). Its outline is the hole's chord one layer height below the apex, along the hole's length, clipped to the hole's length. Its thickness follows the layer rule below. When the layer does not fit (the hole is too small for a chord one layer below the apex), no bridge is made and a warning says so.

Each finding is a **suggested bridge**: the plane, the outline to cover, and the face names involved. Detection is deterministic and runs on demand and while intent is shown; it does not run on every edit.

A bridge's floor always fills one whole layer. It starts at the step plane, and its top snaps up to the next layer boundary at or above the step plus one layer height. Layer boundaries are multiples of the layer height from the print bed, which is the body's lowest point along the print direction. So an off-grid step can never yield a floor the slicer drops. The floor is therefore between one and two layer heights thick. It covers the bridge's outline.

A bridge has a **style**, under FDM:

| Style | What gets printed | When it is the default |
|---|---|---|
| Criss-cross (no drilling, 2 layers) | Sequential bridging. Layer 1 bridges across the larger opening in one direction and leaves a slot as wide as the hole. Layer 2 bridges at 90 degrees and leaves a square the size of the hole. The round hole carries on above it, so nothing needs drilling out. | The hole is at least two extrusion widths across. |
| Floor (drill out) | One whole layer that covers the hole, drilled or pushed out after printing. | Smaller holes, where a slot that narrow wouldn't bridge cleanly. |

Both styles use the same layer snapping. Both draw as the same translucent green solid (criss-cross as two stacked slabs), and both are applied only to the export copy. The style is a per-item value, so a person can change it for any hole.

Each bridge has one of three states.

| State | Meaning |
|---|---|
| Auto | Follows detection. A bridge exists while detection finds one. This is the default and stores nothing. |
| On | A bridge exists even where detection does not suggest one. For a hole detection did not find, the bridge uses the circle the person picked (the picked circular edge's plane and outline), and a warning line says detection did not find it. The person decides which circles get a floor. This replaces the earlier rule that refused On for such holes. |
| Off | No bridge, even where detection suggests one. When intent is shown, the item is drawn as a dashed ring outline, so it can be found and switched back. |

Only On and Off are stored, as intent items keyed by the hole's face names. Every intent item uses the same three states. A person picks a hole's edge or face to cycle or set its state. Picking uses the shared selection controls; the tool offers Esc and Delete as the other tools do.

### 4.6 Display

When **Show manufacturing intent** is on, the active setup's intent is drawn in the model as a host overlay, whatever tool is open: each active bridge as a translucent disc at the step plane, each item set to Off as a dashed ring outline, each heat-set insert as its bore outline, each tapped hole as a thread callout. The toggle is global to the view and view-only: it is not saved with the design. Each item also has an eye (visibility), which is saved with the design, like a body's visibility. An item whose eye is off is not drawn, whatever the toggle says. Intent is not shown only inside one tool.

A bridge floor is drawn as a translucent solid in the intent color: its top, bottom and side faces are all filled, with a darker outline on its edges. It is depth-tested, so it reads as an object sitting in the hole. In a section view its cut face is filled with the intent color too. Both colors are theme tokens with day and night values.

The overlay is drawing only: it is not in the model tree's geometry, is not picked as part of the model, and is not exported by the view. Colors come from theme tokens, and the state is also written as text in the intent list, never by color alone.

### 4.7 Export

**Export matches the screen.** What you see on screen is what you export. A plain export is one thing; "export this for 3D printing this way" is another, and each has its own route.

- **File > Export includes the active setup's intent exactly when it is shown in the view**, in every format: a setup is active and the view's "Show manufacturing intent" toggle is on. Otherwise it writes the plain design. Whenever intent is included, the export dialog says so in one line, for example "Includes manufacturing intent from setup Print, FDM: 1 print bridge", with a checkbox **Export the plain design instead**. The checkbox applies to this export only and is not remembered. Detached-item blocking and per-item refusal (below) apply when intent is included.
- **Exporting from a setup** (a UI entry on the setup, and the command `intent.setup.export`) writes that setup's **prepared body** on a copy, in any format, STEP included. The file is named as prepared, for example `<name> (<setup name>).stl`. The design and its bodies are not touched.

| Exported from a setup | FDM | CNC |
|---|---|---|
| 3MF, STL, STEP | Bridge discs (one to two layers thick, section 4.5) and insert bores, as generated geometry on the copy | Cosmetic thread callouts on tapped holes; the geometry is not modified |
| Drawings | Unchanged | Thread callouts |
| SolidCraft design file | Never holds generated geometry | Never holds generated geometry |

- In 3MF the discs are written as part of the same object as the body they sit under, so a slicer prints them as one part.
- **A detached item blocks the setup's export.** If an item of that setup no longer resolves, `intent.setup.export` stops and returns a report naming the item. The person can fix or delete it, or export anyway (`export_anyway`), which leaves the detached item out.
- **Per-item refusal.** If applying one item would make the body invalid, or would thin a wall below the profile's minimum wall, that item alone is refused, with a report that names it and the reason. The rest of the setup still applies.

Meshes are used here for output only. Whether a bridge exists is decided from exact geometry (section 4.5).

### 4.8 Faces as well as holes

Intent is not only about holes. A **mating face** (the face that touches another part) has to be selectable on its own, because what is wanted there is about the face, not a hole in it: a flatness, a surface finish, a clearance, a fit. A **mating face with a fit** is a kind in its own right. Like a hole's fit, it is process-neutral tier-1 (section 2.1a): the design says "this face mates with that one, close running fit" once, and each process turns it into its own offset, callout or tolerance. Its target is one or more exact face names, the same as every other item, so nothing about the layer changes. The first implementation does not include it; it is listed so that the layer is designed for it (the `target` is a list of faces, never a hole).

### 4.9 Optimization: marking is intent, running makes geometry

Topology and shape optimization splits cleanly along the line this RFC draws.

- **Marking the region is intent.** "Optimize in here" (a design region), "keep this face" (a preserved face), and "loads go here" (a load or fixed face) are notes on faces and regions. They are intent items, stored in the layer, held by face names, and they never change the model.
- **Running an optimizer makes geometry, so it is not intent.** It is a tool, or a job of a setup, that reads the marked intent and produces a result body. The result is a proposal. The person accepts it into the design, and only then does the timeline change, by one ordinary feature (for example, a body added from the result). Until the result is kept, the timeline and the B-rep are exactly as they were. Nothing generated is stored in the intent layer.

This follows the rule for every kind: the layer holds what is wanted and where. Making new shape is the job of a feature the person chooses to keep.

### 4.10 One mechanism with welds: records beside the timeline

The weld work (#24180, design discussion on #15130) already follows this pattern, and we want one mechanism, not two. Welds aren't timeline features. They sit beside the timeline in a Welds folder, like joints. Each weld is one saved record (type, sizes, process, symbol, picks as named faces and edges, offsets in each part's own frame). No geometry is saved, and no part is changed. After the last feature, each weld is rebuilt from its record on the final model, with a status. Only an explicit "Convert welds to bodies" is a timeline feature.

Manufacturing intent adopts the same model:

- **Records, rebuilt at the end of the timeline.** An intent item is a record keyed by persistent names, rebuilt after the last feature. A pick made at a rollback point still applies at the end of the timeline.
- **One status vocabulary for every kind.** **OK**; **Lost** (a named pick no longer resolves; shown with its reason, re-pick to fix); and **No longer fits**, which carries the size that does fit (for example a bridge whose layer no longer fits a hole, or an insert bore that would thin a wall below the profile's minimum). This replaces the separate "detached" and "refused" wording.
- **Beside the timeline in the Browser**, in a Manufacturing intent folder next to Joints and Welds.
- **An explicit path into geometry.** "Convert to bodies" for an intent kind (as for welds) is a timeline feature added on purpose. Nothing else turns intent into model geometry.

The difference between the two is when they apply. A weld belongs to the design and is always built. An intent item applies under the active setup's process. We propose that the shared layer is the generalized mechanism: records, end-of-timeline rebuild, status, Browser folder and convert-to-bodies. Welds become a kind on it that applies in every setup, unless a setup turns it off (a print setup that merges the parts, for example). Whether the layer should take over the weld code's record and rebuild, or the weld code should become the layer's first always-on kind, depends on that code. We've asked on #15130.

**Agreed split (with the weld work, #15130).** Welds become the layer's first always-on kind. The shared layer owns only what is common: the item envelope (id, kind, persistent-name target, visibility, status with the fitting size), the rebuild pass after the last feature, the Browser folder, and per-setup on and off (welds on by default in every setup). Weld settings, symbols, bead building and fit checks stay in the weld code, and the saved weld record is wrapped, not migrated. The kind interface gains a second path: besides changing an export copy, an always-on kind can contribute bodies to the scene after the rebuild pass (weld beads have mass, collide, and hold parts rigid in the solver), without ever changing a part.

## 5. File format

The design gains an optional **intent layer**, an optional list of `setups` with an `active_setup`, and optional per-process settings. A design with none of them saves exactly as it does today, and an existing design loads with no setups and no items. Each intent item is:

```
{ kind: "print_bridge", state: "auto" | "on" | "off", faces: [<exact face names>], note?: string }
{ kind: "hole_process", state: "auto" | "on" | "off", faces: [<exact face names>],
  per_process: { "cnc": { thread: "M3x0.5" }, "fdm": { insert: <preset name> } }, note?: string }
```

Other values:
- `setups`: a list of `{ id, name, process ("none", "fdm" or "cnc"), target (whole design, a body or a part), profile }`, where the profile holds the process settings, for FDM `layer_height_mm`, `print_direction` (three numbers), `line_width_mm` and `min_wall_mm`.
- `active_setup`: the id of the active setup. Absent means none.
- Per-process defaults for those settings, which a setup's profile overrides. Absent means the built-in defaults.

Each item also has an optional `visible` boolean (absent means visible), saved with the design. The Show toggle is view state and is never saved. The intent layer holds items and values only: no meshes, no solids, no generated geometry.

The change goes in one new file in `crates/doc/src/format/pending/`, per the repository's rule, with an older-design test: a design saved before this change opens with no intent, no mode and no change in any body or history row. Existing designs keep their meaning, so no legacy value is needed for the layer itself. New kinds and new processes are added by name; a reader that does not know a kind or a process keeps it and writes it back untouched.

**Old designs keep their shape: the counterbore bridge flag.** Today `HoleKind::Counterbore { bridge }` cuts two print layers into the model. Existing designs keep exactly that: the flag stays as a legacy value, and an old bridged counterbore evaluates with its layers cut, so no existing design changes shape. New holes can't set the flag; a printing bridge is manufacturing intent. A one-click, undoable **Move to manufacturing intent** converts one hole on purpose: it clears the flag and adds an On criss-cross print-bridge item in an FDM setup. Intent never alters the B-rep, and an old file is never rewritten into a different shape.

## 6. Commands

Each has an input and output schema; none opens a dialog when called by a script, the control channel or an agent.

| Command | Does |
|---|---|
| `intent.setup.set` | Creates or changes a setup (name, process, target, profile overrides), or deletes it. |
| `intent.setup.activate` | Chooses the active setup. |
| `intent.setup.export` | `{setup, path, format, export_anyway?}`. Writes the setup's prepared body in any format, STEP included, named as prepared. Stops with a report when a detached item belongs to the setup, unless `export_anyway` is true. Refuses single items per section 4.7 and reports them. |
| `intent.settings.set` | Sets per-process default settings (for FDM, print direction, layer height, line width, minimum wall). A setup's own overrides go through `intent.setup.set`. |
| `intent.list` | Lists intent items, optionally of one kind, with their state, per-process values and whether each is detached. |
| `intent.detect` | Returns suggestions, optionally for one kind (for print bridges: plane, outline, face names, state). Changes nothing. |
| `intent.set` | Sets an item, or creates one from a face pick: its state (`auto`, `on`, `off`), its visibility (eye) and its value for a process. For a bridge set On on a hole detection did not find, it uses the picked circle and returns a warning. Refused with a message where a kind cannot honor the request. |
| `intent.show` | Turns the **Show manufacturing intent** overlay on or off (view state, not saved). |
| `tool.manufacturing_intent` | Opens the intent panel for a person. |

The programmatic export commands (`file.save_mesh`, the 3MF, STL and STEP exports, and drawing export) take an explicit option, `manufacturing_intent: true|false`, which defaults to false: no screen, no surprise. The UI passes true when intent is shown and the plain-design checkbox is not ticked. Scripts and MCP get the plain design unless they ask. `intent.setup.export` always applies its setup.

## 7. UI

Intent can be authored in two places, and neither is required. You don't design a part for 3D printing, you just design the part. Sometimes, though, you do design it specifically for printing and want everything under one roof. A person can mark intent while modelling and never open the Manufacture workspace, or do all of it there.

A person who wants no FDM or CNC clutter while modelling simply leaves the **Show manufacturing intent** overlay off and does the manufacturing work in the Manufacture workspace (shared with RFC 0020, #23738). The model, the timeline and the tools in the Design workspace look the same either way.

- **While modelling (the Design workspace).** The intent tools (Print bridges, and later Hole process and Hole fit) sit in a ribbon group of the normal modelling workspace, together with the **Show manufacturing intent** toggle and the Browser's **Manufacturing intent** group. Marking intent there is part of designing the part.
- **In a Manufacture workspace.** Setup editing and job preparation get their own workspace: the setups list, each setup's process and profile, export for the slicer or CAM, and Send to App. It offers the same intent tools. Job preparation is a separate stage from modelling. RFC 0020 (#23738) proposes a Manufacture workspace for CAM and powder-bed builds; this is meant to be that same workspace, not a second one. RFC 0023 owns the intent and setup data it shows, and the process plans of RFC 0020 read them.

- The Manufacture workspace's setup panel (also reachable as a **Manufacturing** tab in Document Settings; one editor, not two) holds the saved values: the list of setups (add, rename, delete, choose the active one), each with its process, its target and its profile, and per-process defaults. Under FDM the profile holds the layer height, print direction, line width and minimum wall.
- A **Show manufacturing intent** toggle in the viewer toolbar. It is view-only and not saved. This is one place, not one per tool.
- An intent panel with a list of items (name, kind, state, an eye for visibility, the value for the active process, suggested or not) and a pick in the viewport that sets an item's state.
- An **Export** entry on each setup, which writes the prepared body and says what it adds (for example "3 bridges, 2 insert bores"). It shows the detached-item report with an **Export anyway** button. File > Export follows the screen as described in section 4.7, with its one-line statement and the **Export the plain design instead** checkbox.
- New strings go in `assets/locales/pending/`; no new Preferences rows; no new icon is required for the first version, and any added icon is original and recorded in ATTRIBUTION.
- Detached items appear in the list with their reason, and can be deleted there.

## 8. Alternatives considered

- **Model the floor in the CAD.** What people do today. It changes the part, leaks into STEP and drawings, and has to be removed by hand. Rejected: the point is that the model does not change.
- **Leave it to the slicer.** Slicers add supports or bridge infill, but they do not know that a floor is wanted, cannot be told per hole, and each does it differently. The intent should travel with the design.
- **A feature in the timeline.** It would be rebuilt and could fail, it would add a history row, and it would add a body. Intent items are references plus values and cannot fail a rebuild.
- **Two designs or two configurations for CNC and FDM.** Same part two ways would become two parts that drift apart. Setups on one design keep one model and one history.
- **One design-wide mode.** This was the first draft. It cannot hold an FDM and a CNC way at once, and a plain export silently changed with it. Setups, and export from a setup, replace it.
- **Intent shown only inside its own tool.** The person would have to open a tool to see what the export will do. One view toggle shows it in every tool.
- **Detect on the mesh.** Faster to write, but a decision about which holes need a bridge is a model decision and must use exact geometry (the repository's mesh-decisions rule).
- **Put it all in a Manufacture workspace.** That is RFC 0020's scope. Per-feature intent is useful without a workspace and should not wait for one.
- **A per-process plugin from the start.** Core knows what is wanted; plugins can later translate it per slicer. Starting in core keeps one stored form.

## 9. Future work

Listed, not designed here:
- More processes: laser cutting, sheet metal, resin printing, molding, each as a new process with its own intent kinds and checks.
- Other FDM intents: seam position, support enforce and block, modifier and infill regions, per-region settings written into 3MF.
- Other CNC intents: setups, tolerances, and fixture or tab hints.
- Process-neutral kinds in core: hole fit and tolerance class (a hole says "M3 clearance, normal fit" once, and each process turns that into its own size or callout), and the mating face with a fit (section 4.8).
- Optimization regions and their result as an accepted feature (section 4.9), and assembly-level setups across parts.
- Hollowing with drain holes for resin printing, as a process kind.
- **Threads as a kind.** A thread is cosmetic in the design (a callout on the hole or shaft) and is modeled only in the setup that needs it, such as a print setup that wants real threads. Laser and sheet-metal vendors, and sheet-metal flat-pattern work, want unmodeled threads, so the design never carries thread geometry.
- **Welding as a process, with weld beads as its intent.** A welded assembly and the same assembly merged into one body for 3D printing are two setups of one design. Under a welding setup, fillet-weld beads are intent items on the joint's edges, with their bodies generated on the setup's copy for display, mass properties and export. Under a print setup the bodies are merged instead, and the beads don't apply. The design's parts stay as modeled in both. This is the "branched" view a contributor described: one history, with each setup applying its own intent on top. The weld feature work in #15130 can move into this kind once the layer lands.
- **Generated supports as a kind.** A support net or tree computed from the overhangs, detected from exact faces, overridable per region, and applied only to the export copy, as section 4.3a describes. Overhang analysis (#25356) is where its detection starts.
- **Designed supports as bodies with a role.** Supports a person draws, dimensions and edits stay ordinary bodies in the timeline, so every modeling and measuring tool works on them. A command gives a body a role (for example `support` or `sacrificial`), and the active setup reads it: an FDM setup exports such a body as its own 3MF object, other setups leave it out of STEP, drawings and mass properties. A role is a property of the body, like its appearance, so it changes neither the B-rep nor the timeline.
- Targets that name a feature ("Hole 3") instead of faces, with faces as the fallback, so an item survives a face rename inside the feature.
- Store a hole's function once, with per-process recipe defaults, instead of per-item values.
- Slicer hand-off that passes intent through a slicer's own project format, possibly through RFC 0018 targets.

## 10. Delivery

1. **PR 1 (this RFC).** Text only, for comment.
2. **PR 2 ([#24838](https://github.com/tangency-labs/solidcraft/pull/24838)).** The generic layer (items, setups, per-process settings, kinds registry, commands, overlay toggle, export from a setup), its file format including the counterbore bridge migration, and the print bridge kind (detection, per-hole state, overlay, FDM export discs).
3. **PR 3.** The hole-process kind, which needs no core change: a tapped thread under CNC against a heat-set insert under FDM, with insert presets, the overlay for both, the FDM insert-bore export from a setup, and thread callouts in STEP and drawings from a CNC setup. Next PRs after that: feature targets and storing the hole function once (section 9).

## 11. Open questions

1. Where do insert presets live: built into the app, in the design file, or in a user library? We lean to a small built-in set plus a user library, with the design storing the preset's values so it opens the same elsewhere.
2. How does a design with no setup behave? We lean to: intent is stored and listed, the overlay shows nothing as active, and nothing is prepared. Should the overlay instead preview all processes dimmed?
3. How is intent shown in drawings? Thread callouts under CNC seem clear. Should a drawing under FDM show insert bores as notes, or nothing?
4. A bridge for a hole that is not circular: cover the full inner loop, or only the span? We lean to the full loop.
5. Should the 3MF discs be a separate object or merged into the body's mesh? A separate object lets a slicer drop them; merged is simpler for every program. We lean to merged.
6. If RFC 0020 is accepted, should its regeneration read intent items and the setups directly, or through a small read command?

### 11.1 Open question for history maintainers: does intent beside the history fit?

This RFC stores intent **beside** the history, not in it, keyed by persistent face names. We want the people who own the history and naming design to say whether that fits. The implementation (#24838) relies on exactly these interfaces.

**What is stored.** `Document.manufacturing_intent: ManufacturingIntent` (`crates/doc/src/manufacturing_intent.rs`) holds `setups: Vec<IntentSetup>`, `active_setup: Option<String>` and `items: Vec<IntentItem>`. An `IntentItem` has `id`, `kind` (a string), `target: IntentTarget { body: String, faces: Vec<String> }`, `state: IntentState` (auto, on, off), `values: BTreeMap<FabricationMode, IntentValue>` and `visible`. The `body` is the body's `definition_name()`; `faces` are persistent face names, the first being the one the item is held by. The field is skipped when it is the default, so an old design saves unchanged.

**How a target is resolved.** On each report (`intent::report` in `crates/engine/src/intent/mod.rs`), the kinds detect what is there from the current `ModelState`, then each saved item is matched to a detection by `(body, first face name)`. A kind's detection reads names through `solidcraft_doc::naming::face_names` and `edge_names`, and passes each through `naming::strip_piece` (which drops the suffix that marks one piece of a split face) before comparing. The overlay and the export copy resolve a target the same way, by looking the names up in the body's `face_names`. There is no stored geometry to go stale, only names.

**When a name no longer resolves.** The item stays in the list and is reported as not detected (`detected: false`, `active: false`). `intent::detached` picks out the ones that are saved, not switched off and not found. They are never retargeted by guess. They stop `intent.setup.export` (and `file.export` or `file.save_mesh` with `manufacturing_intent: true`) with an error that names each, unless `export_anyway` is set, and the Manufacturing window shows them with a reason. One narrow case: an item saved On that a kind can rebuild from the picked names (`IntentKind::restore`) stays active.

**Save and load.** The format change is one file, `crates/doc/src/format/pending/manufacturing-intent.rs`. Old counterbore bridge flags are not converted on load (see the legacy note in §4). Renaming a body is followed by `Document::rename_intent_body`.

**Undo.** The commands that write (`intent.set`, `intent.setup.add|set|remove|activate`) are marked undoable in the engine's command table, the same way feature commands are. `intent.setup.export`, `intent.list` and `intent.detect` are not.

Questions:

1. **Are the names stable enough?** Across which edits do the face names we key by survive: editing a sketch dimension, reordering or suppressing a feature, adding a fillet or chamfer on a neighboring edge, a split or a merge of faces, a rename of a feature, a regenerated pattern? We would like a list of what is guaranteed, what is best effort and what is known to rename.
2. **Should intent be keyed by feature id plus a local face tag instead?** For example "feature 12, the counterbore floor" in place of a whole persistent name. That would survive edits that change a name's prefix but keep the feature. We lean to adding it as an optional second key later (section 9), with the face name as fallback, but the maintainers know whether the face names will keep their current shape.
3. **Does undo and redo of intent belong in the same undo stack as features?** Today it does, so one undo reverses the last change whichever layer it was in. The alternative is a separate intent undo, which would let a person undo a feature without losing a note, but would make the two layers drift in time. Which do the history maintainers prefer, and does an undo of a feature that detaches an item need to say so?
4. **Is a body's `definition_name()` the right body key?** It follows body renames through `rename_intent_body`; is there a more stable identity, or a rename path we do not call?
5. **Does a design file written by a newer version round-trip through an older reader?** We keep unknown kinds and processes untouched; please confirm this matches how the format's other pending files are read.
