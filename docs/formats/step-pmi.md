# Semantic PMI in a STEP export

`file.export_step` with `pmi: true` writes the model annotations' datums, geometric tolerances and dimensions, and the sketch dimensions that have a tolerance or are exact, into the STEP file as AP242 semantic PMI, on the faces and edges they control. Without `pmi` the file is the same as before.

In the app, tick **Include GD&T and dimensions** under **File > Export > CAD & 2D > STEP options**. It starts off for each export, and is greyed out when the model has no GD&T or dimensions. The status line says how many were written, and Messages lists each one that was not, with the reason. An export without the tick says on the status line that they were left out.

```json
{
  "command": "file.export_step",
  "params": {"path": "bracket.step", "pmi": true}
}
```

The reply's `pmi` says how many datums, tolerances and dimensions were written and lists each datum, frame or dimension that was not, with the reason. Notes are not written (they are personal documentation, not PMI); `not_written` has one line saying how many the design has, such as `1 note: notes are not written to STEP`. Nothing is dropped without a line in `not_written`.

What is written:

| Model annotation | STEP records |
|---|---|
| Datum on a face | `DATUM_FEATURE` with a `GEOMETRIC_ITEM_SPECIFIC_USAGE` per face, its `DATUM`, and the `SHAPE_ASPECT_RELATIONSHIP` between them |
| Datum on a model edge | the same, with one `GEOMETRIC_ITEM_SPECIFIC_USAGE` of the edge's `EDGE_CURVE` |
| Datum on a ⌀ or R dimension | one `DIMENSIONAL_SIZE_WITH_DATUM_FEATURE` named by the datum's letters, its `applies_to` the record itself, with a `GEOMETRIC_ITEM_SPECIFIC_USAGE` per cylinder, cone or sphere face the dimension's circle lies on, its `DATUM`, and the `SHAPE_ASPECT_RELATIONSHIP` between them; the dimension's value and tolerance hang on it as on a `DIMENSIONAL_SIZE` |
| Frame | the characteristic's tolerance entity (`FLATNESS_TOLERANCE`, `POSITION_TOLERANCE` and so on) with its zone value as a `LENGTH_MEASURE_WITH_UNIT`, on a `SHAPE_ASPECT` of the controlled faces |
| Frame on a model edge | the same tolerance entity, on a `SHAPE_ASPECT` of the edge's `EDGE_CURVE` |
| Frame's datums | `DATUM_SYSTEM` of `DATUM_REFERENCE_COMPARTMENT`s, primary first, Ⓜ or Ⓛ as a simple datum reference modifier |
| Ⓜ or Ⓛ on the zone | `GEOMETRIC_TOLERANCE_WITH_MODIFIERS` |
| ⌀ or S⌀ zone | `TOLERANCE_ZONE` with `TOLERANCE_ZONE_FORM` `cylindrical or circular` or `spherical` |
| ⌀ or R dimension on a plane | `DIMENSIONAL_SIZE` named `diameter` or `radius` on a `SHAPE_ASPECT` of the cylinder, cone or sphere faces its circle lies on |
| ⌀ or R with a count (`4×`) | `DIMENSIONAL_SIZE` on a `COMPOSITE_GROUP_SHAPE_ASPECT` described as `pattern of features`, related by a `SHAPE_ASPECT_RELATIONSHIP` to one `SHAPE_ASPECT` per like feature with its faces. The kernel finds the like features: the whole round holes (or bosses) of the body with the measured one's radius and length, within the body's tolerance. A count that does not match how many there are is not written |
| Distance between two projected model edges, or faces seen edge-on | `DIMENSIONAL_LOCATION` named `linear distance` between two `SHAPE_ASPECT`s, each with a `GEOMETRIC_ITEM_SPECIFIC_USAGE` of the `EDGE_CURVE` the end was projected from |
| Angle between two projected model edges, or faces seen edge-on | `ANGULAR_LOCATION` named `angular location` between two `SHAPE_ASPECT`s of the edges' `EDGE_CURVE`s, angle selection `.SMALL.` under 180°, `.EQUAL.` at 180° and `.LARGE.` above; its value and limits are `PLANE_ANGLE_MEASURE_WITH_UNIT`s in the file's radian unit |
| Distance from a projected circle's centre | the same, with a `CENTRE_OF_SYMMETRY` at that end, derived by a `SHAPE_ASPECT_DERIVING_RELATIONSHIP` from a `SHAPE_ASPECT` of the hole's or boss's cylinder face and identified with its axis, an `AXIS1_PLACEMENT` in a `CONSTRUCTIVE_GEOMETRY_REPRESENTATION` named `supplemental geometry` |
| Distance to a projected model corner | the same, with a `GEOMETRIC_ITEM_SPECIFIC_USAGE` of the corner's `VERTEX_POINT` at that end |
| ⌀ or R of an ordinary sketch, with a tolerance or exact | as a ⌀ or R on a plane, on the cylinder faces the sketch's circle or arc made |
| Length or distance of an ordinary sketch, with a tolerance or exact | `DIMENSIONAL_LOCATION` named `linear distance` between two `SHAPE_ASPECT`s of the flat faces square to it that the sketch made at its ends; an end at a circle's centre is the axis of the circle's cylinder, as for a projected circle's centre |
| Angle between two lines of an ordinary sketch, with a tolerance or exact | `ANGULAR_LOCATION` between the flat faces the two lines made |
| Dimension value | `DIMENSIONAL_CHARACTERISTIC_REPRESENTATION` with a `SHAPE_DIMENSION_REPRESENTATION` holding the `nominal value` |
| ± deviations or limits | `PLUS_MINUS_TOLERANCE` with a `TOLERANCE_VALUE` of the `lower limit` and `upper limit` as deviations from the nominal (limits 20.1 / 19.9 on 20 are written as +0.1 / -0.1) |
| ISO 286 class (`H7`, `g6`) | `PLUS_MINUS_TOLERANCE` of a `LIMITS_AND_FITS` with the deviation letters, `hole` or `shaft` by their case, and the grade |
| Exact (basic) or auxiliary dimension | a `DESCRIPTIVE_REPRESENTATION_ITEM` named `dimensional note`, `theoretical` or `auxiliary`, among the items of its `SHAPE_DIMENSION_REPRESENTATION`; a basic dimension has no tolerance |

A sketch dimension with neither a tolerance nor the exact mark only sizes the sketch: it is not PMI, and no line names it. The faces are found by their persistent names (`F2:side:c1`) and only taken where they are exactly what the dimension measures. STEP has no sign for the way a length or an angle runs, so a negative one is written without it and its tolerance is mirrored: -30° +1°/-2° is 30° +2°/-1°. One that finds no face is listed with why: its faces are gone from the part, are tapered, are on several bodies, or have names worked out from geometry (`face_name_exact`), which can be another face's; an end is on construction geometry or a construction point; no feature uses the sketch; or its kind is not put on faces yet (a distance between two circles' edges, a diameter about a centreline, an arc's length, an offset, a pattern's spacing). A body that a Move or an Align took away from its sketch is not followed yet: its dimensions are listed with the features that moved it. A dimension its sketch isn't solved to is listed as well: a sketch whose constraints conflict keeps the geometry it had, so the part doesn't have that size. A length of 0 is listed too, as a STEP length is above 0. Copies a pattern or mirror made are not included. `annotation.list` lists the same dimensions with their faces, and `annotation.check` those that find none.

Not written yet, each listed in `not_written`: frames on a dimension other than ⌀ or R, projected zones, annotations on one placed copy of a part or across components, frames naming a datum that is not written, angles from the sketch's own axes, arc sweeps and other dimension kinds, distances from the centre of a circle on more than one curved face or of an ellipse, a count on a dimension other than ⌀ or R, a datum or frame on a counted dimension, and fits between two classes (`H7/g6`).

## Designs with components

A design with components keeps its tree: the products, names and placements are the same as in the export without `pmi`. This is also so with `structure: component`.

- A requirement is written once, on the part its annotation plane belongs to, however often that part is placed.
- Each part has its own datum letters, so two parts can each have a datum A.
- A subassembly posed differently in two places is two products in the file. Its requirements are written on both and counted once in the reply.
- A requirement that reaches another component is not written. That is one on a plane of the bracket that points at the pin, and also one on a plane of the design itself that points at a part. It is listed in `not_written` with the body and component it points at. A requirement on one placed copy of a part is listed too.
- Each line of `not_written` about an annotation starts with the component's name, or `the design` for a plane that belongs to no component: `Pin: datum A on Front: …`. The line that counts the design's notes has no such start: `2 notes: notes are not written to STEP`.

With `bodies` or `visible_only: true` the file is flat: one part with every body where it is placed. The app exports this way, with every placed body listed. `structure: component` always keeps the tree: it refuses `bodies`, and takes `visible_only: true` only when no body is hidden. A flat file holds each datum letter once, for the first datum that can be written. Any other datum with that letter is listed in `not_written`, and so is each frame that names it: a frame is only written with the datums of its own component.

`stamp` and `ap242_edition` work with `pmi` in both. `face_names`, `persistent_face_names` and `named_selections` need the flat file, and `structure: products` does not take `pmi`.

[samples/pmi-block.step](samples/pmi-block.step) is a 40 × 30 × 10 mm block with datums A and B, flatness, perpendicularity, a ⌀ position Ⓜ and circular runout, as the writer writes it today (a test keeps it current).

## Reading it back

`file.insert_step` or `doc.open` with `pmi: true` (in the app, **Include GD&T and dimensions** in the options asked when a STEP file is opened or inserted) reads the semantic PMI of a STEP file read by SolidCraft's own reader and adds it as model annotations on the bodies the import made. Each goes on the component of its body, on a new annotation plane of that component named `STEP PMI`, square to the component's front view, so each part of an assembly, and each file inserted, has its own datum A. With `flatten: true` all the bodies are on one component, which has one datum A: the file's first comes in, and another part's datum A, with the tolerances that name it, is listed in `not_read`. Each datum and frame box is put beside the point its leader ends at. The reply's `pmi` gives the plane (`planes` lists them all when several components have annotations), how many datums and frames came in, and one line in `not_read` for each record that did not, with the reason.

The kernel reads every record in the table above (`solidcraft_kernel::step_read_pmi`). It finds a face by the `ADVANCED_FACE` the imported face came from (every piece of a face the import cut), a `VERTEX_POINT` by the one imported vertex at its point (within that vertex's tolerance), and an `EDGE_CURVE` by the imported edge whose faces came from the file faces it bounds, or, when several edges bound the same two faces (a D-cut shaft's flat), by the one that runs between its ends' vertices. What that does not decide is listed, never guessed. Lengths are read in the file's length unit and angles in its plane angle unit, SI or conversion based.

What comes in:

| STEP records | Model annotation |
|---|---|
| `DATUM_FEATURE` and its `DATUM` | a datum with the same letters, on the first face or edge of the datum feature (any others are listed in `not_read`); the same letters again on that face or edge are the same datum |
| `DIMENSIONAL_SIZE_WITH_DATUM_FEATURE` and its `DATUM` | a datum with the same letters, on the size's first face |
| A geometric tolerance | a frame of the same characteristic (`COAXIALITY_TOLERANCE` as concentricity) on the first toleranced face or edge, with its zone value, a ⌀ zone, Ⓜ or Ⓛ on the zone, and its datum system's datums in order with their Ⓜ or Ⓛ |

A tolerance comes in as the file has it or not at all: without one of its conditions it would ask for something else. When a frame holds a condition SolidCraft can't keep yet, the frame is left out, and its line in `not_read` gives its name and the condition:

- a modifier other than Ⓜ and Ⓛ, on the tolerance or on one of its datums (free state, tangent plane, common zone);
- a value for each unit of length or area, a maximum value, an unequally divided zone;
- a projected zone, a zone of changing width, with a direction or with boundaries of its own;
- a zone form the frame has no sign for. `cylindrical or circular`, `within a cylinder` and `within a circle` read as ⌀, `spherical` and `within a sphere` as S⌀, and `between two …`, `unknown` or no name as the value alone;
- the angle a runout is measured at;
- a frame of several rows (each row is listed) or another link to a second tolerance.

Not brought in yet, each listed in `not_read`: dimensions (on the model they are plane dimensions on projected edges, and the file names no plane) of every kind, datum targets by their letter and number, datum features and tolerances on a group of other features, spherical zones (S⌀), annotations on a vertex or a centre, frames naming a datum that did not come in or that is on another component, and records whose faces or edges did not come in as one item of the imported bodies. Text notes get one line with their number, and so do callouts that are only drawn: a file whose PMI is only graphical gives that one line.

A name from the file is cut to its first 60 characters in these lines. A datum with more letters than that is listed and not read, and so is a frame that names it.
