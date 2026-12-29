# Associative tolerance stacks

`inspect.tolerance_stack` evaluates a one-dimensional clearance chain with worst-case,
RSS and deterministic Monte Carlo results. Each contributor takes exactly one source:

- `nominal`: a fixed number in millimetres.
- `parameter`: a design parameter, including a sketch or feature dimension's parameter.
- `drawing_dimension`: a drawing and dimension identified by their stable IDs.

Parameter values are read at full evaluation precision. Lengths are converted to
millimetres; existing unitless parameter inputs retain their millimetre interpretation.
Angles, areas, volumes and masses cannot supply a length.

## Follow a drawing dimension

Use the drawing ID returned by `drawing.create` or `drawing.inspect`, and the dimension
ID returned by `drawing.dimension.add`, `.from_model` or `.inspect`:

```json
{
  "contributors": [
    {
      "name": "Housing span",
      "drawing_dimension": {
        "drawing": "DRAWING_ID",
        "dimension": "DIMENSION_ID"
      },
      "tolerance": 0.1
    },
    {"name": "Insert", "nominal": 79, "tolerance": 0.2, "sign": -1}
  ],
  "trials": 10000,
  "seed": 42
}
```

Replace the placeholders with the actual IDs (13 lowercase base32 characters).
The named drawing does not need to be open. Its ID prevents a later drawing selection
from changing which dimension supplies the contributor.

The command resolves the dimension's saved geometry references each time it runs,
using the view's configuration and assembly position. It reads model millimetres,
independent of the drawing scale, display units, decimal places or overridden text.
An angular dimension cannot supply a length. A drawing chain, baseline or ordinate
dimension requires `member`, the zero-based index of the member to use.

For example, the request above gives a nominal clearance of 1 mm for an 80 mm housing.
After changing the housing to 82 mm, running the same request gives 3 mm. The independent
bilateral tolerances sum to 0.3 mm, so the latter worst-case bounds are 2.7 and 3.3 mm.
The reply includes the drawing reference beside each contributor's current nominal.

## Resolve a broken link

When a parameter, drawing, dimension or its geometry disappears, the command refuses
the calculation and names the contributor index, contributor name and source reference.
It never substitutes the drawing's historical `last_good` value or a nearby face.
Suppressed, failed, ambiguous and unmeasurable dimensions also refuse the calculation.
If `drawing.dimension.inspect` reports `exact: false`, the stack cannot use that
measurement. Inspection only reports the problem. Restore the exact reference or
add a dimension with `drawing.dimension.add` and update the contributor's dimension
ID. Check that the replacement reports `exact: true` before running the stack again.

For a lost or ambiguous reference, open the named drawing, inspect the dimension with
`drawing.dimension.inspect`, and use `drawing.dimension.repair` to select its replacement.
For a deleted parameter or dimension, restore the source or update that contributor's
reference. Running the unchanged chain again then measures the repaired geometry.

This command is a read-only inspection. Reuse its JSON request to recalculate the same
chain; it does not save a tolerance-study object or a cached result in the design.
