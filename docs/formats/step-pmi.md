# Semantic PMI in a STEP export

`file.export_step` with `pmi: true` writes the model annotations' datums and geometric tolerances into the STEP file as AP242 semantic PMI, on the faces they control. Without `pmi` the file is the same as before.

```json
{
  "command": "file.export_step",
  "params": {"path": "bracket.step", "pmi": true}
}
```

The reply's `pmi` says how many datums and tolerances were written and lists each datum or frame that was not, with the reason. Nothing is dropped without a line in `not_written`.

What is written:

| Model annotation | STEP records |
|---|---|
| Datum on a face | `DATUM_FEATURE` with a `GEOMETRIC_ITEM_SPECIFIC_USAGE` per face, its `DATUM`, and the `SHAPE_ASPECT_RELATIONSHIP` between them |
| Datum on a Ø or R dimension | the same, on every cylinder, cone or sphere face the dimension's circle lies on |
| Frame | the characteristic's tolerance entity (`FLATNESS_TOLERANCE`, `POSITION_TOLERANCE` and so on) with its zone value as a `LENGTH_MEASURE_WITH_UNIT`, on a `SHAPE_ASPECT` of the controlled faces |
| Frame's datums | `DATUM_SYSTEM` of `DATUM_REFERENCE_COMPARTMENT`s, primary first, Ⓜ or Ⓛ as a simple datum reference modifier |
| Ⓜ or Ⓛ on the zone | `GEOMETRIC_TOLERANCE_WITH_MODIFIERS` |
| Ø or SØ zone | `TOLERANCE_ZONE` with `TOLERANCE_ZONE_FORM` `cylindrical or circular` or `spherical` |

Not written yet, each listed in `not_written`: datums and frames on edges, frames on a dimension other than Ø or R, projected zones, annotations on parts placed in an assembly, and frames naming a datum that is not written. Dimensions and their tolerances are not written yet.

The export is flat: for a design with components, list the bodies in `bodies`. `face_names` and `stamp` work with `pmi`.

[samples/pmi-block.step](samples/pmi-block.step) is a 40 × 30 × 10 mm block with datums A and B, flatness, perpendicularity, a Ø position Ⓜ and circular runout, as the writer writes it today (a test keeps it current).
