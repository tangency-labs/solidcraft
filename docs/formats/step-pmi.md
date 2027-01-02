# Semantic PMI in a STEP export

`file.export_step` with `pmi: true` writes the model annotations' datums, geometric tolerances and dimensions, and the sketch dimensions that have a tolerance or are exact, into the STEP file as AP242 semantic PMI, on the faces and edges they control. Without `pmi` the file is the same as before.

In the app, tick **Include GD&T and dimensions** under **File > Export > CAD & 2D > STEP options**. It starts off for each export, and is greyed out when the model has no GD&T or dimensions. The status line says how many were written, and Messages lists each one that was not, with the reason. An export without the tick says on the status line that they were left out.

```json
{
  "command": "file.export_step",
  "params": {"path": "bracket.step", "pmi": true}
}
```

The reply's `pmi` says how many datums, tolerances and dimensions were written and lists each datum, frame or dimension that was not, with the reason. Notes are not written (they are personal documentation, not PMI); `not_written` has one line saying how many the design has, such as `1 note: notes are not written to STEP`. Notes that are part of the requirements (`requirement: true`) are not written yet either, and have their own line, such as `1 requirement note: requirement notes are not written to STEP`. Nothing is dropped without a line in `not_written`.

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

Not written yet, each listed in `not_written`: frames on a dimension other than ⌀ or R, projected zones, annotations on parts placed in an assembly, frames naming a datum that is not written, distances that are not the straight distance between their two ends (see below), angles from the sketch's own axes, arc sweeps and other dimension kinds, distances from the centre of a circle on more than one curved face or of an ellipse, a count on a dimension other than ⌀ or R, a datum or frame on a counted dimension, and fits between two classes (`H7/g6`).

A `linear distance` in the file has two ends and no direction. A horizontal or vertical dimension between two corners measures less than the distance between them, and so does an aligned one between corners at different heights above its plane. Such a dimension is listed in `not_written` with both lengths. This is checked between corners, the axes of holes and bosses, and from either to a straight edge. A distance between two edges is not checked: between edges at different heights the file has the length that the plane shows, which is the distance of the faces beside them and not of the edges.

Datum letters belong to a component, so two components can each have a datum A. The file holds each letter once, for the first datum that can be written. Any other datum with that letter is listed in `not_written`, and so is each frame that names it: a frame is only written with the datums of its own component.

The export is flat: for a design with components, list the bodies in `bodies`, or give `visible_only: true` (the app lists every placed body). `face_names` and `stamp` work with `pmi`.

[samples/pmi-block.step](samples/pmi-block.step) is a 40 × 30 × 10 mm block with datums A and B, flatness, perpendicularity, a ⌀ position Ⓜ and circular runout, as the writer writes it today (a test keeps it current).

## Reading it back

`file.insert_step` or `doc.open` with `pmi: true` (in the app, **Include GD&T and dimensions** in the options asked when a STEP file is opened or inserted) reads the semantic PMI of a STEP file read by SolidCraft's own reader and adds it as model annotations on the bodies the import made. Each goes on the component of its body. Standalone datums and frames use a new `STEP PMI` plane square to the component's front view. Each part of an assembly and each inserted file can have its own datum A. A diameter or radius uses a plane perpendicular to the cylinder axis, sharing the front plane when it can. With `flatten: true` all the bodies are on one component, which has one datum A: the file's first comes in, and another part's datum A, with the tolerances that name it, is listed in `not_read`. Each datum and frame box is put beside the point its leader ends at. The reply's `pmi` gives the plane (`planes` lists them all when there are several), the counts of datums, frames and driven sizes (`dimensions` when present), and one line in `not_read` for each record that did not, with the reason.

The kernel reads every record in the table above (`solidcraft_kernel::step_read_pmi`). It finds a face by the `ADVANCED_FACE` the imported face came from (every piece of a face the import cut), a `VERTEX_POINT` by the one imported vertex at its point (within that vertex's tolerance), and an `EDGE_CURVE` by the imported edge whose faces came from the file faces it bounds, or, when several edges bound the same two faces (a D-cut shaft's flat), by the one that runs between its ends' vertices. What that does not decide is listed, never guessed. Lengths are read in the file's length unit and angles in its plane angle unit, SI or conversion based.

What comes in:

| STEP records | Model annotation |
|---|---|
| `DATUM_FEATURE` and its `DATUM` | a datum with the same letters, on the face or edge of the datum feature; the same letters again on that face or edge are the same datum |
| `DIMENSIONAL_SIZE` named `diameter` or `radius` on one cylindrical face | A driven diameter or radius on a projected circular edge, with its deviations or a single ISO 286 fit class if present. The rim must be a whole circle shared with a plane. |
| `DIMENSIONAL_SIZE_WITH_DATUM_FEATURE` and its `DATUM` | the driven size and a datum on that dimension, with its own letters. A frame referring to that datum uses it on the same component. |
| A geometric tolerance | a frame of the same characteristic (`COAXIALITY_TOLERANCE` as concentricity) on the toleranced face or edge, with its zone value, a ⌀ zone, Ⓜ or Ⓛ on the zone, and its datum system's datums in order with their Ⓜ or Ⓛ |

A feature's faces are the ones it names itself, one at a time (`GEOMETRIC_ITEM_SPECIFIC_USAGE`) or as a set (`ITEM_IDENTIFIED_REPRESENTATION_USAGE`), and those of its members (`SHAPE_ASPECT_RELATIONSHIP`) when it is a group (`COMPOSITE_SHAPE_ASPECT`, `COMPOSITE_GROUP_SHAPE_ASPECT`, `ALL_AROUND_SHAPE_ASPECT`) or a `DATUM_FEATURE`, through groups inside groups. A member or face named twice counts once. A datum or tolerance comes in when that is one face or edge. On several, such as the two halves of a bore or a pattern of holes, it is left out, and its line in `not_read` gives their number: on the first alone it would ask for less. A datum or tolerance all around its feature is left out the same way, also when only a member of its group is all around. A group with no members, one that is a member of itself, one with a member that names no face, and one of more than 4096 features or 16 levels are listed too.

A tolerance comes in as the file has it or not at all: without one of its conditions it would ask for something else. When a frame holds a condition SolidCraft can't keep yet, the frame is left out, and its line in `not_read` gives its name and the condition:

- a modifier other than Ⓜ and Ⓛ, on the tolerance or on one of its datums (free state, tangent plane, common zone);
- a value for each unit of length or area, a maximum value, an unequally divided zone;
- a projected zone, a zone of changing width, with a direction or with boundaries of its own;
- a zone form the frame has no sign for. `cylindrical or circular`, `within a cylinder` and `within a circle` read as ⌀, `spherical` and `within a sphere` as S⌀, and `between two …`, `unknown` or no name as the value alone;
- the angle a runout is measured at;
- a frame of several rows (each row is listed) or another link to a second tolerance.

A diameter or radius can come in on its own. The reader converts the nominal value and each deviation to mm separately. The cylinder and its projected circle must agree with the nominal to within 0.0000001 mm. The tolerance does not widen that check. A conflicting value, an inverted interval, several tolerances, an unsupported qualifier or an ambiguous target leaves the dimension in `not_read`. A fit keeps its class, such as H7. No limits are inferred from the class. A dimensional note of `theoretical` or `auxiliary` sets the dimension's role to exact or auxiliary. Neither takes a tolerance.

A size with a datum applies to itself (`*` in older SolidCraft files) and names one datum through its relationship. If that link is missing or ambiguous, the size is left out. A size that cannot be placed does not create a separate datum on its face. A reference such as `dimension #320` in the report identifies a record in the file that was read. It is not a permanent identifier in the design.

Not brought in yet, each listed in `not_read`: other dimensions (including patterns and split cylinders), datum targets by their letter and number, datum features and tolerances on several faces or edges, between two ends or on the whole part, spherical zones (S⌀), annotations on a vertex or a centre, frames naming a datum that did not come in or that is on another component, and records whose faces or edges did not come in as one item of the imported bodies. Text notes get one line with their number, and so do callouts that are only drawn: a file whose PMI is only graphical gives that one line.

A name from the file is cut to its first 60 characters in these lines. A datum with more letters than that is listed and not read, and so is a frame that names it.

### Reading tables without applying them

With `pmi: true`, the built-in STEP reader can also return `pmi.table_sources` in
`file.insert_step` and `doc.open`. This is a list of source records in STEP instance number
order. It is absent when the file has no supported table or structured text. It describes the
source file, even when only one body was requested. These records add no model annotations
and do not change what an export writes.

Each record has an `id`, a `kind` (the long STEP name), outgoing `links` and a list of source
ids in `referenced_by`. An empty list means no referring record was found in this result.
Use a link's `role` and `target` to follow it. A target can also be outside the list, for
example a part shape, unit, dimension or presentation record. The numbers belong to this
file only. They are not persistent identifiers.

| Source | What to follow |
| --- | --- |
| `TABLE_REPRESENTATION_ITEM` | Follow each `row` to a `ROW_REPRESENTATION_ITEM`, then its `cell` links to the items. A table's name can supply a heading. A text item carries its own `text`. |
| `STRUCTURED_TEXT_REPRESENTATION` | Follow the items and their compositions. A block of text by itself does not establish a table or a manufacturing requirement. |
| `DEFAULT_TOLERANCE_TABLE` | Follow `tolerance_cell` links, then each cell's `member` links. Use measure names such as `lower limit` and `upper limit`, never the positions in a set. |
| Individual dimensions alongside defaults | A `DIMENSIONAL_CHARACTERISTIC_REPRESENTATION` links the dimension to its nominal representation. A `PLUS_MINUS_TOLERANCE` names its own dimension and range. A `TOLERANCE_VALUE` points to the individual lower and upper measures. |

For a list, `ordered: true` means the links preserve its order, including missing slots.
For a set, `ordered: false` means the order has no significance. An absent flag gives no
ordering guarantee. Moving a row does not redirect an explicit use of that row. The reader
reports property, representation, item, identification and document links where supplied.
An identified use can name one item or a list or set of items. A missing reference keeps its
slot even if another row has the same words. The reader does not reconstruct a view from a
row number or a matching caption.

A representation named `default tolerances` can carry a descriptive item named
`tolerance class`. Its name and text are source data. Look for an explicit relationship
between the representation and a table. Matching class names alone establish no link.
A document or other external target is identified by its file number only.

A supported length or angle gives its original `measure` with `quantity`, `value`, `unit_id`
and `unit` (for example `MILLIMETRE`). A conversion-based unit uses its stated name. No
conversion or interval selection is made. For example, two ranges meeting at 10 mm do not
say which includes 10 mm. Two sizes of 12 mm can have different ids. An individual ±0.05 mm
on one of them stays with that id, even when the table says ±0.2 mm.

Check `problem` on both the record and its links. A dangling reference keeps its target
number, a missing slot has no target, and a duplicate id is ambiguous. A missing or
unsupported unit cannot supply a numeric result. Source records are evidence, not a check
that a table is complete, non-overlapping or applicable. If the reader exceeds 4,096 records,
16,384 links or 1 MiB of copied text, it omits the entire list and explains why in
`pmi.not_read`. Other PMI and the imported bodies are unaffected.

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
