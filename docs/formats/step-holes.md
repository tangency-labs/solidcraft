# Holes in a STEP export

`file.export_step` with `holes: true` writes the holes of the design's **Hole** features into the STEP file as AP242 hole records beside the shape: what each hole is, its sizes, its tolerance, where it starts, which way it goes and which faces it has. A receiver that reads them does not have to recognise the holes from the faces. Without `holes` the file is the same as before.

```json
{
  "command": "file.export_step",
  "params": {"path": "plate.step", "holes": true, "ap242_edition": 4}
}
```

Pass `ap242_edition` too: Edition 1, which SolidCraft writes unless told otherwise, has no record for the hole of a designed part (see [Editions](#editions)).

The reply's `holes` says how many holes were `written` and has a line in `not_written` for each Hole feature, or for some of its holes, that was not written or not said in full, with the reason:

```json
{
  "holes": {
    "written": 5,
    "not_written": ["Tapped M6: a tapped hole (M6x1) is not supported yet"]
  }
}
```

## What is written

| Hole feature | STEP records |
|---|---|
| Simple or drilled hole | `BASIC_ROUND_HOLE` with its diameter, its depth or that it goes through, and a `BASIC_ROUND_HOLE_OCCURRENCE` on the part's shape |
| Its place | an `AXIS2_PLACEMENT_3D` where its axis meets the face it starts on, its axis pointing into the material |
| Counterbore | `COUNTERBORE_HOLE_DEFINITION` with the drilled hole's sizes and an `EXPLICIT_ROUND_HOLE` for the counterbore's diameter and depth, and a `COUNTERBORE_HOLE_OCCURRENCE` |
| Countersink | `COUNTERSINK_HOLE_DEFINITION` with the drilled hole's sizes, the countersink's diameter and its included angle, and a `COUNTERSINK_HOLE_OCCURRENCE` |
| How a blind hole ends | `ROUND_HOLE_BOTTOM_CONDITION`, flat or conical with the drill point's included angle (Edition 4) |
| ± deviations or limits of a ⌀ dimension | `TOLERANCE_VALUE` with the lower and upper deviation |
| ISO 286 class of a ⌀ dimension (`H7`) | `LIMITS_AND_FITS` with the deviation letters, `hole` or `shaft` by their case, and the grade |
| Its faces | an `ITEM_IDENTIFIED_REPRESENTATION_USAGE` of the occurrence with the `ADVANCED_FACE`s: wall, bottom and recess |

- **The source is the Hole feature.** A hole made with a sketch and a cut, or one that came in with an imported file, is not written and not mentioned. The sizes are the feature's; the depth of a blind hole is to its shoulder, as in the feature.
- **Every hole is one of its own.** Four holes of a pattern are four holes, not one with a number: the record holds the hole's place, and each hole has its own faces and may have its own tolerance. A copy made by a pattern, a mirror or a moved body is written where it is, as long as its faces are those of the feature's own hole again.
- **A tolerance comes from a ⌀ dimension** of the [model annotations](step-pmi.md) on the hole's wall, its counterbore's wall or its countersink's cone. A dimension with a count (`4×`) gives it to all of its holes. Tolerances of R dimensions, depths and angles are not written. When two dimensions give one diameter different tolerances, the hole is written without one and `not_written` says so.
- **`holes` and `pmi` are independent.** With both, the same ⌀ dimension is written twice: as the hole's tolerance and as the dimension on the face it is on.
- **In an assembly a part has its holes once**, however often it is placed. As separate products (`structure: "products"`) or in a flat file, each placed body has its own. `bodies` and `visible_only` leave out the holes of the other bodies; two places of a part that keep different bodies are two parts in the file, each with its holes.

## Not written

Each is named in `not_written`:

- tapped holes, mounting holes of press-in hardware, and holes with a seat on the far side, a head clearance or bridge layers: a diameter, a depth and one recess do not say all of them;
- holes in sheet metal, whose faces are not named after the hole;
- a hole that a later feature changed, closed, put material in or removed, a copy of a pattern or mirror that a later feature closed or put material in, and one whose faces read otherwise than the feature's own hole;
- a hole that the file's edition has no record for.

Suppressed Hole features, and those after the end of the timeline, have no holes in the model and are not mentioned.

## Editions

| `ap242_edition` | Holes | How a blind hole ends |
|---|---|---|
| 1 (default) | not written, each feature is named | not written |
| 3 | written | not written, each feature is named |
| 4 | written | written |

Edition 1 has `ROUND_HOLE` only as a machining feature of a process plan: its rule `machining_feature_life_cycle` allows an `INSTANCED_FEATURE` only on a product definition whose life cycle stage is `manufacturing planning`. SolidCraft writes the designed part (`design`), so such a record would make the file invalid.

`inspect.holes` and the replies of `file.insert_step` and `doc.open` show the records of a file that was read ([Holes the file describes](../step-import.md#holes-the-file-describes)).
