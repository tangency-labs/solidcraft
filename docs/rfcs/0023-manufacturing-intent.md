# RFC 0023: Manufacturing intent in the design, starting with print bridges for FDM

| | |
|---|---|
| Status | Draft, open for comment |
| Started | 2026-11-30 |
| Apps | SolidCraft |
| Discussion | [#21070](https://github.com/tangency-labs/solidcraft/issues/21070) |
| Related | [#23738](https://github.com/tangency-labs/solidcraft/pull/23738) (RFC 0020, a Manufacture workspace for CAM and powder-bed builds; the boundary is section 2.2), [RFC 0018](0018-send-to-app.md) (handing an export to another program), [RFC 0002](0002-plugins.md) (plugins) |

## 1. Summary

A design should be able to say how it is meant to be made, without changing what it is. We call that **manufacturing intent**: notes and small objects stored in the design, next to the model and never inside it. The model's bodies stay exactly as drawn. An intent object points at faces by their exact names, so it follows the design when the design is edited.

This RFC defines the intent model and ships one intent: **print bridges** for FDM printing. A print bridge is a one-layer sacrificial floor under a hole that would otherwise print in mid-air. SolidCraft finds these holes by itself, the person can turn any of them on or off, and the floors are added only to the exported print file.

## 2. Motivation

### 2.1 The problem

Some holes cannot be printed as drawn. A counterbore printed upside down has a wide opening below and a narrow hole above it, so the first layer of the narrow hole has nothing under it. A horizontal hole has a roof that starts in the air. Printers handle this with supports or by bridging, and the usual fix by hand is a sacrificial floor one layer thick that is drilled or peeled out afterward.

Today a person adds that floor to the CAD model. That changes the part: the model now has a skin that is not in the design, the drawing and the STEP file show it, and it has to be remembered and removed. The request in [#21070](https://github.com/tangency-labs/solidcraft/issues/21070) is to find these holes automatically and add the one-layer floor "separate from the actual CAD", toggleable, with detection that the person can override per circle.

The same issue asks the larger question: where do manufacturing details for every process (FDM, CNC, laser, sheet metal, molding) belong? Its answer, which we adopt here, is that core SolidCraft owns what is wanted and where it applies, and a specific destination (a slicer, a CAM program) owns how to say it.

### 2.2 What this RFC does not cover

[RFC 0020 (#23738)](https://github.com/tangency-labs/solidcraft/pull/23738) proposes a Manufacture workspace for CAM and powder-bed builds: toolpaths, setups, stock, plates, supports and slices that regenerate when the design changes. This RFC stays out of that.

- **Here:** small, per-feature statements stored in the design (this hole needs a bridge), their display, and what an export adds to a copy of the model.
- **There:** generating toolpaths, build plates and slices, regeneration jobs and staleness, and the workspace that hosts them.

The two meet at one point. Both need to refer to faces that survive edits, and both use the same exact face names. If RFC 0020 is accepted, its derived items may read intent objects as inputs; this RFC does not depend on that and does not add anything RFC 0020 would have to replace.

## 3. Goals and non-goals

**Goals**
- Intent is stored in the design and never changes a body. Deleting every intent object leaves the model byte for byte the same.
- Intent follows edits, because it is attached to exact face names.
- Print bridges: automatic detection, a per-hole override, a clear display, and an export that includes the floors only when asked.
- Everything is a command with an input and output schema. A programmatic call never opens a dialog.
- A general enough model that other intents can be added without a new storage design.

**Non-goals**
- Toolpaths, slicing, build plates or a Manufacture workspace (RFC 0020).
- Putting the floors in the model, in STEP, or in the saved design.
- Mesh-based detection. Decisions use exact geometry.
- Sending the file anywhere (RFC 0018 covers that).
- Designing the other intents (section 9).

## 4. Design

### 4.1 Intent objects

An **intent object** has a kind (`print_bridge` for now), a set of references to faces or edges by exact name, and a small set of values. Intent objects live in a new list in the design, outside the timeline's features. They are not features: they add no body, do not appear in the model tree's geometry and cannot fail a rebuild.

When a name stops resolving after an edit (the face is gone, or merged so that the meaning changed), the object is shown as **detached** with a one-line reason and is left out of exports. Nothing is retargeted by guess. A split face resolves to its pieces the same way other face-name users in SolidCraft do.

### 4.2 Per-design print settings

Each design stores two values for printing:

- **Print direction**, a vector, default +Z (up in the design's own axes).
- **Layer height**, default 0.2 mm.

These are tool and runtime options of the Print bridges tool, kept in the design file, not Preferences rows. A design that never uses the tool stores nothing.

### 4.3 Detection

Detection reads the exact B-rep, never a mesh. For the current print direction it looks for two shapes.

1. **A downward-facing planar annulus or step where a smaller hole continues upward from a larger opening.** This is a counterbore printed upside down, or a hole that opens onto a ledge above. The step face points against the print direction, and a cylindrical wall of smaller radius rises from its inner loop.
2. **A horizontal hole roof.** A cylindrical (or other analytic) hole whose axis is perpendicular to the print direction, whose upper half is not supported by material below it within the overhang limit.

Each finding is a **suggested bridge**: the step plane, the outline to cover (the hole's inner loop on the step, or the roof's span), and the face names involved. Detection is deterministic and runs on demand and when the tool is open; it does not run on every edit.

A bridge's floor is one layer thick, from the step plane up by one layer height, covering the outline of the narrow hole.

### 4.4 Per-hole state

Each hole has one of three states.

| State | Meaning |
|---|---|
| Auto | Follows detection. A bridge exists while detection finds one. This is the default and stores nothing. |
| On | A bridge exists even where detection does not suggest one. |
| Off | No bridge, even where detection suggests one. |

Only On and Off are stored, as intent objects keyed by the hole's face names. In the **Print bridges** tool the person picks a hole's edge or face to cycle or set its state. Picking uses the shared selection controls; the tool offers Esc and Delete as the other tools do.

### 4.5 Display

While the Print bridges tool is open, or while a **Show print intent** view toggle is on, each active bridge is drawn as a translucent disc at the step plane, and each suggested-but-off hole as an outlined ring. Colors come from theme tokens, and the state is also written as text in the tool's list, never by color alone. The discs are overlay drawing only: they are not in the model tree's geometry, are not picked as part of the model, and are not exported by the view.

### 4.6 Export

3MF and STL exports can add a one-layer disc per active bridge at its step plane. The discs are made on a **copy** of the export mesh at export time; the design and its bodies are not touched.

- An export option **Add print bridges** is on by default when the design has any active bridge, and absent when it has none.
- STEP, the SolidCraft design file and every other format stay free of the discs.
- In 3MF the discs are written as part of the same object as the body they sit under, so a slicer prints them as one part.

Meshes are used here for output only. Whether a bridge exists is decided from exact geometry (section 4.3).

## 5. File format

The design gains one optional list, `manufacturing_intent`, and two optional print values. A design with none of them saves exactly as it does today. Each entry is:

```
{ kind: "print_bridge", state: "on" | "off", faces: [<exact face names>], note?: string }
```

Print values: `print_direction` (three numbers) and `layer_height_mm` (a number); absent means the defaults.

The change goes in one new file in `crates/doc/src/format/pending/`, per the repository's rule, with an older-design test: a design saved before this change opens with no intent and no change in any body. No default changes for existing designs, so no legacy value is needed. New kinds are added by name; a reader that does not know a kind keeps it and writes it back untouched.

## 6. Commands

Each has an input and output schema; none opens a dialog when called by a script, the control channel or an agent.

| Command | Does |
|---|---|
| `print.bridges.detect` | Returns suggested bridges for the current direction and layer height (step plane, outline, face names, state). Changes nothing. |
| `print.bridges.set` | Sets a hole to `auto`, `on` or `off`, by face or edge name. |
| `print.bridges.list` | Lists stored intent objects with their state and whether each is detached. |
| `print.settings.set` | Sets the print direction and layer height for the design. |
| `print.bridges.show` | Turns the print-intent overlay on or off. |
| `tool.print_bridges` | Opens the Print bridges tool for a person. |

The export commands (`file.save_mesh` and the 3MF and STL exports) gain a boolean parameter `print_bridges`. Its default follows the rule in section 4.6.

## 7. UI

- A **Print bridges** tool with a list of holes (name, state, suggested or not), a pick in the viewport that sets a hole's state, print direction and layer height fields, and a **Show print intent** toggle.
- A line in the 3MF and STL export dialogs: **Add print bridges**, with the count.
- New strings go in `assets/locales/pending/`; no new Preferences rows; no new icon is required for the first version, and any added icon is original and recorded in ATTRIBUTION.
- Detached objects appear in the tool's list with their reason, and can be deleted there.

## 8. Alternatives considered

- **Model the floor in the CAD.** What people do today. It changes the part, leaks into STEP and drawings, and has to be removed by hand. Rejected: the point is that the model does not change.
- **Leave it to the slicer.** Slicers add supports or bridge infill, but they do not know that a floor is wanted, cannot be told per hole, and each does it differently. The intent should travel with the design.
- **A feature in the timeline.** It would be rebuilt and could fail, and it would add a body. Intent objects are references plus values and cannot fail a rebuild.
- **Detect on the mesh.** Faster to write, but a decision about which holes need a bridge is a model decision and must use exact geometry (the repository's mesh-decisions rule).
- **Put it all in a Manufacture workspace.** That is RFC 0020's scope. Per-feature intent is useful without a workspace and should not wait for one.
- **A per-process plugin from the start.** Core knows what is wanted; plugins can later translate it per slicer. Starting in core keeps one stored form.

## 9. Future work

Listed, not designed here:
- Other FDM intents: seam position, support enforce and block, modifier and infill regions, per-region settings written into 3MF.
- Other processes: CNC (setups, hole features, tolerances), sheet metal, laser, resin, with their own intent kinds and checks.
- Callouts for value-type intent on faces and drawings, as proposed in #21070.
- Slicer hand-off that passes intent through a slicer's own project format, possibly through RFC 0018 targets.

## 10. Open questions

1. Should the horizontal-roof check use a fixed overhang limit, or one set with the layer height? We lean to a fixed, documented limit as a tool option.
2. A bridge for a hole that is not circular: cover the full inner loop, or only the span? We lean to the full loop.
3. Should the 3MF discs be a separate object or merged into the body's mesh? A separate object lets a slicer drop them; merged is simpler for every program. We lean to merged.
4. If RFC 0020 is accepted, should its regeneration read intent objects directly, or through a small read command?
