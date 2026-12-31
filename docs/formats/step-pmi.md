# PMI in a STEP export

`file.export_step` with `pmi: true` writes the model annotations' datums, geometric tolerances and dimensions, and the sketch dimensions that have a tolerance or are exact, into the STEP file as AP242 PMI, on the faces and edges they control. Each is written twice: as data that a program reads (semantic PMI), and as a drawing that a person looks at, linked to its data when that can be written. Without `pmi` the file is the same as before.

In the app, tick **Include PMI** under **File > Export > CAD & 2D > STEP options**. It starts off for each export, and is greyed out when the model has no datums, geometric tolerances or dimensions. The status line says how many were written, and Messages lists each one that was not, with the reason. An export without the tick says on the status line that they were left out. **Write as** under the tick chooses data and drawings, data only, or drawings only (`pmi_form`: `both`, `data` or `drawings`).

```json
{
  "command": "file.export_step",
  "params": {"path": "bracket.step", "pmi": true}
}
```

The reply's `pmi` says how many datums, tolerances and dimensions were written and lists each datum, frame or dimension that was not, with the reason. Notes are not written (they are personal documentation, not PMI); `not_written` has one line saying how many the design has, such as `1 note: notes are not written to STEP`. Nothing is dropped without a line in `not_written`. `drawings` says how many annotations are drawn and `linked` how many of those lead to their data. When only one side of an annotation can be written, its line says `drawing only` or `data only` and why.

What is written as data:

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

Not written as data yet, each listed in `not_written`: frames on a dimension other than ⌀ or R, projected zones, annotations on parts placed in an assembly, frames naming a datum that is not written, distances that are not the straight distance between their two ends (see below), angles from the sketch's own axes, arc sweeps and other dimension kinds, distances from the centre of a circle on more than one curved face or of an ellipse, a count on a dimension other than ⌀ or R, a datum or frame on a counted dimension, and fits between two classes (`H7/g6`).

A `linear distance` in the file has two ends and no direction. A horizontal or vertical dimension between two corners measures less than the distance between them, and so does an aligned one between corners at different heights above its plane. Such a dimension is listed in `not_written` with both lengths. This is checked between corners, the axes of holes and bosses, and from either to a straight edge. A distance between two edges is not checked: between edges at different heights the file has the length that the plane shows, which is the distance of the faces beside them and not of the edges.

## The drawings

Each annotation is drawn as the view shows it, on its annotation plane, with the frame, the datum box or the dimension's lines, its leader and what ends it. A leader to a face ends where the face was picked, or on the nearest point of the face when the face has moved since. A drawing is lines and filled triangles, not text in a font. The layout follows section 8 of the CAx-IF recommended practice for PMI 4.1.

| Drawn | STEP records |
|---|---|
| The lines and the filled areas on one plane | a `TESSELLATED_CURVE_SET` and a `COMPLEX_TRIANGULATED_SURFACE_SET` in a `TESSELLATED_GEOMETRIC_SET` that is a `REPOSITIONED_TESSELLATED_ITEM`, named by the kind of annotation (`position`, `diameter dimension`, `datum`), in a `TESSELLATED_ANNOTATION_OCCURRENCE` |
| A leader to a point off the annotation plane | an occurrence of its own, on a plane that holds the leader |
| One annotation | a `DRAUGHTING_CALLOUT` of its occurrences, the one on the annotation plane first |
| The annotation plane | an `ANNOTATION_PLANE` for each callout: x is the reading direction, the normal points to the reader |
| All of them | the file's one `DRAUGHTING_MODEL`, which holds the planes, and a `TESSELLATED_SHAPE_REPRESENTATION` beside it, which holds the sets and gives them their unit. Every edition is written this way |
| Link to the data | a `DRAUGHTING_MODEL_ITEM_ASSOCIATION` named `PMI representation to presentation link`, from the callout to the datum feature, tolerance or dimension |
| Link to the faces and edges | a second one from the callout to each `SHAPE_ASPECT` that the data is on. A datum feature is a shape aspect itself, so it needs only the first link. A drawing without data gets a `SHAPE_ASPECT` of its own where the faces are known |
| What the drawing says | an `equivalent unicode string` in the callout's `pmi validation property`, such as `FCF\w⌖\w⌀0.3Ⓜ\wA\wB` or `DIM\w⌀12 +0.1/−0.05` |

All drawings of a file have the same lettering height. `pmi_text_height_mm` sets it. Without it, it is one of the usual heights (1, 1.4, 1.8, 2.5, 3.5, 5 or 7 and their multiples of ten), at most 2.5 % of the longest side of the bodies written. The reply gives it as `text_height_mm`. Numbers are in millimetres and degrees, as the data is. Annotations on a hidden plane are written too, both ways.

These are written as a drawing only, because their data can't be written yet: a fit between two classes, a frame with a projected zone, a datum or frame on a counted dimension, a count that can't be checked, a frame naming a datum that is only drawn, a distance that is not the straight distance between its two ends, an angle from the sketch's own axis, an edge's own length, and an annotation on a face that is found by a name worked out from geometry (that one has no link to a face). An annotation that is lost, contradicts the model, or is not on the bodies written is not drawn either.

A design that came from a STEP file keeps no drawings of that file, so none are written back. An export has only the drawings of the annotations in the design, one for each. Saved views and sections are not written yet.

Two rules of the Edition 4 schema disagree with the practice, and here the file follows the practice and the public NIST test files. The schema lets only one `DRAUGHTING_MODEL_ITEM_ASSOCIATION` of a model name a callout, and only one name a shape aspect (`item_identified_representation_usage`, UR1 and UR2), where the practice asks for a link to the data and one to each group of faces.

## Letters, bodies and components

Datum letters belong to a component, so two components can each have a datum A. The file holds each letter once, for the first datum that can be written. Any other datum with that letter is listed in `not_written`, and so is each frame that names it: a frame is only written with the datums of its own component.

The export is flat: for a design with components, list the bodies in `bodies`, or give `visible_only: true` (the app lists every placed body). `face_names` and `stamp` work with `pmi`.

[samples/pmi-block.step](samples/pmi-block.step) is a 40 × 30 × 10 mm block with datums A and B, flatness, perpendicularity, a ⌀ position Ⓜ and circular runout, as the writer writes it today (a test keeps it current).

## Reading it back

`file.insert_step` or `doc.open` with `pmi: true` (in the app, **Include PMI** in the options asked when a STEP file is opened or inserted) reads the semantic PMI of a STEP file read by SolidCraft's own reader and adds it as model annotations on the bodies the import made. Each goes on the component of its body, on a new annotation plane of that component named `STEP PMI`, square to the component's front view, so each part of an assembly, and each file inserted, has its own datum A. With `flatten: true` all the bodies are on one component, which has one datum A: the file's first comes in, and another part's datum A, with the tolerances that name it, is listed in `not_read`. Each datum and frame box is put beside the point its leader ends at. The reply's `pmi` gives the plane (`planes` lists them all when several components have annotations), how many datums and frames came in, and one line in `not_read` for each record that did not, with the reason.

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

## Review the text of a drawn annotation

Import without `split_to_files` to review annotations, because the linked design created by a split does not retain the original STEP text. After `file.insert_step`, use the `feature` number from its reply. The original STEP file may be offline. The command reads the copy in the design, even if you imported without the PMI option.

```json
{
  "command": "annotation.graphics.read",
  "params": {"feature": 7, "search": "⌀10"}
}
```

Omit `search` to see all callouts and standalone occurrences in the import. The search ignores case and checks the name, kind hints and each supplied text. To narrow the review to particular results, pass their `item` numbers in `items`, for example `[200, 220]`. An empty list selects none. Record numbers belong to one file.

For each reading, compare the literal text with the validation property named `equivalent unicode string`. Each text names its source record and the occurrence or callout that owns it. A literal can also name its placement. The reply lists annotation plane records and directly linked advanced face records. These are references into the file. Check the actual target and units before entering any value.

| State | What to check |
| --- | --- |
| `linked` | The file links the drawing to data. Check those records first, even if the importer could not use them. |
| `unknown` | Look at `reasons` for missing text, a placeholder, differing strings or a broken reference. For example, `+0.02` and `+0.03` stay separate. |
| `check` | Compare the supplied text with the drawing. A name such as “diameter” is only a hint. |

The command does not recognise strokes, choose a value, or confirm a requirement. No reading enters `annotation.list`, inspection, or export. Reopening the design recomputes the readings on request. The reader refuses duplicate STEP ids and limits a review to 10,000 drawings, 100,000 occurrences, 200,000 link visits and 4 MiB of copied text.
