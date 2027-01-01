# Kept measurements

A distance, a diameter or another figure that the design remembers and measures again after every change: "is the gap between pin and plate still 0.1 mm?". The design keeps what is measured, never the number, so a saved number can't be out of date.

## In the Measure window

Every result in **Measure** that a design can keep has a **Keep** button: a pair's distance, centre distance, closest and farthest distance and angle, and each picked item's own diameter, radius, length, area or arc angle. A click keeps that value under a default name, such as `Distance 1`.

The button is off where the design has no lasting way back to what was picked, and says why: a point, sketch geometry, a plane, an axis, a construction point, a face or edge of a mesh body, or an edge or a corner of a section's cut face, which go with the section. Offsets in X, Y and Z, perimeters, the area inside several edges, slot sizes, second moments of area and positions are no kept values and have no button.

The area where a section cuts a body can be kept too. Right-click the cut face in the view and choose **Keep Cut Area**: the design keeps the body, the plane and its distance, under a name such as `Cut area 1`, and measures the cut again whether the section is on show or not. It is the area of the whole cut of that body in that plane, also when the cut has several pieces or another plane of the section hides a part of it. A cut face picked in Measure has the **Keep** button on its area when it is the whole cut.

Under the results, **Kept** lists every kept measurement of the design with its value in the design's units:

- **Updating** while it is measured. The list measures after the rebuild, beside the window's thread, and only while it is open. An old number never shows in the meantime.
- **About** before a number that was read off the display mesh (`exact` is `false`).
- **Not now**, **Lost** or **Not measured** in place of a number, with the reason under the row.

A click on a row lights the faces, edges and bodies it measures and offers its name to change and **Pick again**. That clears the window's picks, except for what is left of a measurement that misses something. Pick what it is to measure, then press **Use these picks**. The cross at the end of a row deletes the measurement. Each of these runs the command below, so it is one undo step.

A measurement of a whole body comes from the command: Measure picks no bodies, so it can't be picked again there. A cut can: **Pick again** takes the cut face of a section, when that is the whole cut.

## As a parameter

A kept measurement can be used by name in the expressions of later steps, like a parameter: keep the distance between two end faces as `End span`, and give a pattern the spacing `(End_span - 20 mm) / 4`. When the part gets longer, the distance is measured again and the holes move, with nothing picked again.

- **Its name** in expressions is the measurement's name with `_` for what a name can't have: `End span` is `End_span`. A name that something else has already gets a number. Renaming the measurement in Measure, or the parameter in **Parameters**, renames both and every expression that uses it.
- **Where it is measured**: just after one step of the History, the earliest one that gives the value it has when it is kept. Only steps after that one can use it. A step that would have to wait for itself is refused, and the message names the steps: "`End_span` is measured after `Bar`, so `Bar` cannot use it". What a later step does to the face or edge changes the number in Measure, not the parameter; Measure shows both then. Picked again, it stays at its step when what is picked is there, else it moves to the earliest step that has it.
- **Read only**: Parameters lists it with its value, the step and what uses it. The value can't be typed.
- **Without a value** (a face that is gone, a step that is suppressed, failed or behind the history marker) it has no number at all: the steps that use it fail and say why, and come back with it.
- A measurement that is used can't be deleted. The message names what uses it.
- Deleting the step it is measured after moves it to the step before.

Not every kept measurement is a parameter; its row says why. Components are placed after every step, so a measurement between two placed components has no step of its own, nor has a cut whose plane follows something in another component than the body. A number read off the display mesh (`exact` is `false`) is only about right and drives nothing. A measurement kept by an older version gets a name in expressions when it is renamed or picked again.

## Commands

| Command | Does |
|---|---|
| `measurement.add` | keeps a measurement: `value`, one or two `items`, the plane of a `cut_area` in `cut`, and a `name` (default: what it measures and a number, such as `Distance 1`) |
| `measurement.list` | measures every kept measurement in the design as it is shown now; it changes nothing and adds no undo step |
| `measurement.edit` | renames a measurement, or picks what it measures again (`items`, `cut`), under the same id |
| `measurement.delete` | takes one out of the design |

Adding, editing and deleting are one undo step each. All four need no window and open no dialog, so they run the same from a script, MCP and the control channel:

```json
{"commands": [
  {"command": "measurement.add", "params": {"name": "Pin gap", "value": "distance", "items": [
    {"type": "face", "body": "Pin", "at": [24.9, 20, 5]},
    {"type": "face", "body": "Plate", "at": [25, 20, 5]}
  ]}},
  {"command": "measurement.list", "params": {}}
]}
```

An item is a `face`, an `edge` or a whole `body`. A face or an edge is picked by a point on it (`at`, where the design shows it) or by its `index`; which one a point lies on is decided with exact geometry. Points of a sketch, vertices, construction geometry and the faces and edges of a mesh body have no lasting name yet and are refused. So is the cut face of a section, which goes with the section: its area is kept as a `cut_area` of the body.

### The area of a cut

A block 20 × 10 × 10 mm with a ⌀4 mm hole from top to bottom has a cut of 200 − 4π = 187.4336 mm² at half its height. This keeps it as `CutArea`, and a later step can be `CutArea / 20 mm` wide:

```json
{"command": "measurement.add", "params": {"name": "CutArea", "value": "cut_area",
  "items": [{"type": "body", "body": "Block"}], "cut": {"plane": "XY", "at": "5 mm"}}}
```

`cut` says where the body is cut, in one of two ways:

- `plane` with `offset` or `at`, as `inspect.section.measure` takes them: XY, XZ, YZ, a construction plane or `{origin, normal}`. A construction plane is followed: when it moves, the cut moves with it. Any other plane stays where it is in the component of the body, so it goes along when that component is moved. The distance is kept as it is given. As an expression it follows its parameters (`"at": "height / 2"`), but it can't use a driven dimension or a kept measurement: those are measured in the model, which can wait for this number.
- `section`, the id of a plane of the section on show, which is what **Keep Cut Area** gives. One that belongs to a saved section and follows a plane, an axis, a face or an edge goes on following it, with its distance; any other one is kept where it is. A slice cuts twice, and `point`, a point on the cut, says which cut is meant.

The step it is measured after is the last one that changes the body or moves what the plane follows. The value is never 0 mm² and never the one before when the plane does not cut the body: it then has no number, says so, and the steps that use it stop with that reason. The same holds for a cut that can't be read exactly, a mesh body, an open body and a sheet with a perforation, whose holes are not part of the body.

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
| `volume` | one closed body | `mm3` |
| `cut_area` | one closed body, where the plane `cut` cuts it | `mm2` |

`exact` says whether the number was read off the exact shape. It is `false` where `inspect.measure` reads the display mesh, such as a farthest distance between flat faces: such a number is only about right, and is no parameter. A mesh body's triangles are its exact shape, but the farthest distance between two of them is exact only up to about 660 triangles each: of finer ones only some corners are compared. The distances also give their two ends, `from` and `to`.

Each row also has `parameter`: its `name` in expressions, the step it is measured `after` (its name, and its id as `feature`) and the `value` there, in the row's unit, or `why` it has none. A `cut_area` has `cut` as well: the `offset`, what its plane `follows`, and the `origin` and `normal` of the plane as the design shows it now.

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

`measurements` in the design, only when there are any: the `id`, the `name`, the `value` and the `items` with their body, the feature that made it, the lasting name, the point picked (where the feature that made the body put it, in the body's own coordinates), the active configuration and the placement. A `cut_area` also has `cut`: the plane, what it follows and its distance. One that is a parameter also has its name in expressions (`param`) and the id of the step it is measured after (`after`). At most 1,000 a design.

While the design is edited, only the measurements that an expression uses are measured, and only when the model at their step has changed. All others are measured when `measurement.list` is called (the open list in Measure calls it), and then only what has changed or moved since the last call. A volume and a number read off the display mesh are measured each time.

## Tests

`crates/engine/src/cmd/markups_tests.rs`, beside the markups that share the lookup, and `crates/ui-egui/src/measurement_ui_tests.rs` for the Measure window. Links are tested in `crates/engine/src/cmd/component_extract.rs` and `component_link_tree_tests.rs`, measuring beside the window in `crates/ui-egui/src/control_job.rs`.
