# Kept measurements

A distance, a diameter or another figure that the design remembers and measures again after every change: "is the gap between pin and plate still 0.1 mm?". The design keeps what is measured, never the number, so a saved number can't be out of date.

## In the Measure window

Every result in **Measure** that a design can keep has a **Keep** button: a pair's distance, centre distance, closest and farthest distance and angle, and each picked item's own diameter, radius, length, area or arc angle. A click keeps that value under a default name, such as `Distance 1`, and shows it in the view from then on ([below](#in-the-view)).

The button is off where the design has no lasting way back to what was picked, and says why: a point, sketch geometry, a plane, an axis, a construction point, a face or edge of a mesh body, or the cut face of a section, which goes with the section. Offsets in X, Y and Z, perimeters, the area inside several edges, slot sizes and positions are no kept values and have no button.

Under the results, **Kept** lists every kept measurement of the design with its value in the design's units (a centre and other values of several numbers have them under the name):

- **Updating** while it is measured. The list updates after a rebuild while the list or the Measurements folder is open. It runs in the background on desktop and on the window thread on the web. An old number never shows in the meantime.
- **About** before a number that was read off the display mesh (`exact` is `false`).
- **Not now**, **Lost** or **Not measured** in place of a number, with the reason under the row.

Click a row to highlight its references and see the name and **Pick again** controls. Selecting a row or starting **Pick again** adds no undo step. If a reference is missing, the picks that still work stay selected. Otherwise the picks clear. Choose the new references and press **Use these picks** to save them. The cross at the end of a row deletes the measurement. Each saved rename, change of references or deletion takes one undo step.

A measurement of bodies or of a component comes from **Keep** in Properties or from the command: Measure picks no bodies, so it can't be picked again there.

## As a parameter

A kept measurement can be used by name in the expressions of later steps, like a parameter: keep the distance between two end faces as `End span`, and give a pattern the spacing `(End_span - 20 mm) / 4`. When the part gets longer, the distance is measured again and the holes move, with nothing picked again.

- **Its name** in expressions is the measurement's name with `_` for what a name can't have: `End span` is `End_span`. A name that something else has already gets a number. Renaming the measurement in Measure, or the parameter in **Parameters**, renames both and every expression that uses it.
- **Where it is measured**: just after one step of the History, the earliest one that gives the value it has when it is kept. Only steps after that one can use it. A step that would have to wait for itself is refused, and the message names the steps: "`End_span` is measured after `Bar`, so `Bar` cannot use it". What a later step does to the face or edge changes the number in Measure, not the parameter; Measure shows both then. Picked again, it stays at its step when what is picked is there, else it moves to the earliest step that has it.
- **Read only**: Parameters lists it with its value, the step and what uses it. The value can't be typed.
- **Without a value** (a face that is gone, a step that is suppressed, failed or behind the history marker) it has no number at all: the steps that use it fail and say why, and come back with it.
- **Several numbers**: a centre, an inertia and the like have one name for each number: `Balance.x`, `Balance.y`, `Balance.z`, `J.xx`. The name alone (`Balance`) is no number and is refused. Renaming the measurement renames them all.
- A measurement that is used can't be deleted. The message names what uses it.
- Deleting the step it is measured after moves it to the step before.

A mass, a centre and an inertia follow the materials as well as the shape. As parameters their centres and moments are in the coordinates of the component measured, where its features are; the row gives them where the design shows the component.

Not every kept measurement is a parameter; its row says why. The mass, the volume and the surface area of a component with components placed in it are parameters; its centres and its inertia are not, and neither is anything of bodies in several placements. Components are placed after every step, so a measurement between two placed components has no step of its own, and an inertia about an edge or a construction axis that is in another component than its body has none either. A number read off the display mesh (`exact` is `false`) is only about right and drives nothing. A measurement kept by an older version gets a name in expressions when it is renamed or picked again.

## In the Browser

Open **Measurements** to see each saved name, quantity and current value or state with Measure closed. Click a row to highlight its references. The Browser and **Kept** select the same measurement, even when two placements have measurements with the same name.

Double-click a row or press F2 to open its name and **Pick again** in Measure. With Measure closed, select a row and press Delete to remove just that measurement. Undo restores it. You can also edit or delete a measurement from its row menu. When both lists are closed, the selection and highlight clear. Measurements that show in the view keep updating. If none shows, or **Measurements** is hidden or a sketch is open, they stop updating until you open either list again.

## In the view

A kept measurement that shows is drawn as Measure draws the same value: a distance between its two ends, a diameter or a radius across the circle or the hole, a length beside the edge, an angle as an arc, an area on its face, with its name in front of the value. A centre of mass or of volume is a point: a cross in a ring, the mark Properties and Mass Center give it, which shows through the body it is in. A volume, a mass, a surface area of whole bodies and an inertia have no place on the model and show their label alone. They stay when Measure is closed. Drag the label to place it. Labels stay clear of the ribbon, the panels, the navigator and the navigation bar, and of each other. In a smaller window a placed label moves in with the free part of the view.

The eye of a row under **Measurements** in the Browser hides or shows one, and the eye of the folder all of them: the folder gives back the ones that showed. Hiding keeps the measurement and the place of its label. Each is one undo step and is saved with the design. While a value is measured again, and when it is not there now or lost, there is no drawing, and the label says so in place of the number.

## Commands

| Command | Does |
|---|---|
| `measurement.add` | keeps a measurement: `value`, the `items`, for an `inertia` what it is `about`, and a `name` (default: what it measures and a number, such as `Distance 1`); `show_callout: true` shows it in the view |
| `measurement.list` | measures every kept measurement in the design as it is shown now; it changes nothing and adds no undo step |
| `measurement.edit` | renames a measurement, or picks what it measures again (`items`, `about`), under the same id |
| `measurement.callout` | shows or hides one in the view (`visible`) and places its label (`position`) |
| `measurement.delete` | takes one out of the design |

Adding, editing, showing, placing and deleting are one undo step each. `browser.visibility` with `tree_folders: ["c0/measurements"]` hides or shows them all. All need no window and open no dialog, so they run the same from a script, MCP and the control channel:

```json
{"commands": [
  {"command": "measurement.add", "params": {"name": "Pin gap", "value": "distance", "items": [
    {"type": "face", "body": "Pin", "at": [24.9, 20, 5]},
    {"type": "face", "body": "Plate", "at": [25, 20, 5]}
  ]}},
  {"command": "measurement.list", "params": {}}
]}
```

An item is a `face`, an `edge`, a whole `body` or a `component` with everything in it (`component`, its id or name, or the placement's ids as `occurrence`; neither is the whole design). A face or an edge is picked by a point on it (`at`, where the design shows it) or by its `index`; which one a point lies on is decided with exact geometry. Points of a sketch, vertices, construction geometry and the faces and edges of a mesh body have no lasting name yet and are refused. So is the cut face of a section, which goes with the section.

## What is measured

The numbers are those of `inspect.measure`.

| `value` | Of | Unit |
|---|---|---|
| `distance` | two items: the closest distance | `mm` |
| `center_distance` | two items: between centres or axes | `mm` |
| `max_distance` | two items: the farthest distance | `mm` |
| `angle` | two items, or one arc's sweep | `deg` |
| `diameter`, `radius` | one circle, arc or round face | `mm` |
| `length` | one edge | `mm` |
| `area` | one face | `mm2` |
| `volume` | one or more closed bodies, or one component | `mm3` |
| `mass` | one or more closed bodies, or one component | `g` |
| `surface_area` | one or more bodies, or one component | `mm2` |
| `center_of_mass`, `center_of_volume` | as `mass` | `parts`: `x`, `y`, `z` in mm |
| `inertia` | as `mass`, about the centre of mass or a point | `parts`: `xx`, `yy`, `zz`, `xy`, `yz`, `xz` in g·mm² |
| `inertia` | as `mass`, about an axis | `g_mm2` |
| `principal_moments`, `radii_of_gyration` | as `mass`, about the centre of mass | `parts`: `p1`, `p2`, `p3` in g·mm² and mm |
| `second_moments_of_area` | one flat face, with a straight edge along it the X axis | `parts`: `xx`, `yy`, `xy` in mm⁴ |

The mass and what follows it are those of `component.properties`, by the same calculation (Properties in the app, where each has a **Keep** button that also shows it in the view). The products of inertia are the entries of its tensor. The centre of volume ignores the materials. `about` takes what `component.properties` takes: a point, a construction point or axis, X, Y, Z, a line, or a straight edge or round face of the component measured, whose axis is found again after every change. A given point or line stays where it is on the first of the bodies measured when that goes to another component, into a linked design or back. A corner, a sketch line and a component's origin have no lasting name yet and are refused. The row's `about` says what it is about, in the design's coordinates. A body without a closed volume has a surface area and no mass: it is refused with that reason. In a component such bodies are left out, as in Properties. A second moment of area is about the face's centroid.

`exact` says whether the number was read off the exact shape. It is `false` where `inspect.measure` reads the display mesh, such as a farthest distance between flat faces: such a number is only about right, and is no parameter. A mesh body's triangles are its exact shape, but the farthest distance between two of them is exact only up to about 660 triangles each: of finer ones only some corners are compared. The distances also give their two ends, `from` and `to`.

Each row also has `parameter`: its `name` in expressions, the step it is measured `after` (its name, and its id as `feature`) and the `value` there, in the row's unit (or `values`, each number with its own name), or `why` it has none.

## Where it stands now

Each measurement has a `state`, and each of its items too. A face or an edge that is there also says which one it is now (`index`) and where it was picked (`at`), in the words `measurement.add` takes. Only an `ok` one has a number. Any other says `why`, and never the number it had before.

- `ok`: everything was found and measured.
- `not_now`: something it measures is not in the model now but still in the design: a feature that makes it is suppressed or behind the history marker, or another configuration is active. It comes back by itself.
- `lost`: what made it was deleted or replaced, its placed component was removed or replaced by another one, or it can't be told from others of its name. `measurement.edit` with new `items` picks it again.
- `unchecked`: it is there but could not be measured, or a newer version saved a value this one does not know.

Faces, edges and bodies are found as a [review markup](review-markups.md) finds them, by the same code: by the lasting name, then by the point picked, also on another body it was joined into. A measurement follows its body when it is renamed, and to the sheet Convert to Sheet Metal makes of it. Another body never takes over its measurements: not one given a deleted body's name, nor the last copy left of a pattern for a copy that is gone. When Split Body cuts a body, its measurements stay with the piece that keeps the name, also when the cut goes through the face or edge measured and the point picked is on the other piece. A face or edge that only the other piece has is measured there.

The point goes with the body. It is kept where the feature that made the body put it, and the steps after that which move the body, a Move in place or a move to another component, are applied to it as they are in the design now. So a step that is suppressed, rolled back, edited or deleted takes the point along. What is joined into another body goes where that body goes from then on, not where it went before. A face that became one with a face of that body is not the one measured any more, so its measurement is lost. It matters where several edges have one name, as the four edges of a flat surface do: of those, the middle of the one picked is kept. When a change of the shape leaves the point beside them, the nearest one is taken only if every other is at least twice as far. Else, and where two of them meet at the point, the measurement is lost rather than read off the wrong edge.

They are looked up in the body's own component, then measured in the placement they were picked in, kept with its full path. So a moved component keeps its measurements and gives the new distance, and two placements of one component stay two things. A placement moved into another component takes them along. A part extracted to a file of its own, replaced with a link, or brought back by Break Link keeps them too, as do the parts inside it. A body of separate pieces is a body for each piece in a link: its faces and edges are measured on the piece that has them, and a measurement of the whole body is lost. Several placements of a part at one place are a body each in the link, and each measurement stays with its own. Where the placement can't be told any more, the measurement is lost: it never takes the number of another placement, also when a subassembly is placed twice and the same part is in both. A position not captured yet counts, as does an exploded view: the number belongs to what is shown.

## What is saved

`measurements` in the design, only when there are any: the `id`, the `name`, the `value` and the `items` with their body, the feature that made it, the lasting name, the point picked (where the feature that made the body put it, in the body's own coordinates), the active configuration and the placement. One that is a parameter also has its name in expressions (`param`) and the id of the step it is measured after (`after`). A component is saved as its placement, without a body, and an `inertia` about something else than the centre of mass saves that as `about`. At most 1,000 a design.

While the design is edited, only the measurements that an expression uses are measured, and only when the model at their step has changed. All others are measured when `measurement.list` is called (the open list in Measure, the expanded Measurements folder and the labels in the view share one call), and then only what has changed or moved since the last call. Adding a measurement or replacing its references checks that the picks give a reading before saving them. A rename also returns the current reading or state, even for a lost measurement. A volume, a mass and what else depends on the materials, and a number read off the display mesh are measured each time, but everything kept of the same bodies is worked out once.

## Tests

`crates/engine/src/cmd/markups_tests.rs`, beside the markups that share the lookup, and `crates/ui-egui/src/measurement_ui_tests.rs` for the Measure window, the Browser and Keep in Properties. Links are tested in `crates/engine/src/cmd/component_extract.rs` and `component_link_tree_tests.rs`, measuring beside the window in `crates/ui-egui/src/control_job.rs`.
