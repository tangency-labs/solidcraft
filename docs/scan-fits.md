# Compare bearing seats before choosing a diameter

A pair of circular sections may describe one bore, two seats or a taper.
Use `scan.fit` to see what the scan supports before creating geometry.
The CLI and MCP take the same command parameters. The comparison does
not edit the design.

## Try two sections of one bore

Insert an XYZ point cloud in millimetres with `pointcloud.insert`. For this
example, put nine points on the mounting face at Z = 10, using every pair
of X = 4, 20, 36 and Y = 4, 12, 20. Then add two rings around (12, 12).
The first has radius 3.02 at Z = 2 and the second radius 3.04 at Z = 8.
Sample each every 15 degrees from 0 through 345. Use the returned cloud
number in place of 1 in this `scan.fit` request.

```json
{
  "cloud": 1,
  "plane": [0,1,2,3,4,5,6,7,8],
  "seats": [
    [9,10,11,12,13,14,15,16,17,18,19,20,21,22,23,24,25,26,27,28,29,30,31,32],
    [33,34,35,36,37,38,39,40,41,42,43,44,45,46,47,48,49,50,51,52,53,54,55,56]
  ],
  "relation": "shared",
  "equal_size": true,
  "nominal_diameter_mm": 6.00,
  "tolerance_mm": 0.03
}
```

With the same number of samples on each ring, the common radius is
(3.02 + 3.04) / 2 = 3.03 mm. The nine datum samples count once.

| Choice | Diameter | Lower ring error | Upper ring error | Within 0.03 mm |
|---|---:|---:|---:|---:|
| Common axis and size | 6.06 mm | −0.01 mm | +0.01 mm | 57/57 |
| Nominal size on that axis | 6.00 mm | +0.02 mm | +0.04 mm | 33/57 |

## Read the comparison

Use zero-based indices into the retained cloud, before display filters.
Each index may appear in just one region. To omit a suspect sample, keep
it in its region and list it once in `exclude`. Each region needs at least
three noncollinear points after exclusions. Select 1–32 sections and at
most 100,000 samples in total. The tolerance is an inclusive band in
millimetres, from 0.0001 to 1000.

The plane stays locked. Each section gives four views of the same samples.

- `measured` uses that section's own plane normal as its axis direction.
  Choose one circular cross section per region. A strip along the wall or
  an oblique cut can give a misleading direction.
- `perpendicular` refits each section separately with the datum normal.
- `constrained` also applies the requested relationships. The default
  `shared` fits one axis. `parallel` allows separate centres. `symmetric`
  places exactly two centres opposite one another around the projection
  of `midpoint` (three design coordinates in mm). By default each seat
  has its own radius. Set `equal_size` to solve for one radius. Each sample
  has equal weight, so denser sections have more influence.
- `nominal` tries an explicit diameter on all constrained axes without
  moving them. Omit `nominal_diameter_mm` to keep the constrained sizes.

For each choice, read the sample count, count in tolerance, RMS and maximum
absolute error. `worst` gives up to ten original indices, world points and
signed errors in mm. Positive radial errors are outside the cylinder.
Datum errors are signed along the reported normal. These are distances to
a plane and infinite cylinders. They do not measure end faces or certify a
part. A taper angle describes a possible explanation for two different
radii at different stations. Two sections cannot establish a cone.

Review the span, tilt, arc depth, radius noise factor, section plane RMS
and warnings. A short arc can give a small error but an uncertain radius.
An arc no deeper than its radial RMS is refused. No outliers are discarded
automatically. The fit does not infer a bore's length or a clocking angle.

A narrow strip of datum samples can have small residuals while leaving the
normal uncertain. The fit is marked weak if the RMS spread across the strip
is at most √2 times the RMS distance from the plane. Select a wider region
to better establish the direction.

## Apply, edit and refit

Pass the returned `fit` and `preview` fields together to `scan.fit_apply`.
If `weak` is true, inspect the reasons and select better samples or
explicitly set `accept_weak` to true. A nominal size can miss the tolerance
even when the measurements are strong. Check both totals before applying.

At the end of the root timeline this creates a construction plane, a sketch
with fixed centres and driving diameter constraints, and normal axes through
the centres. A shared axis and equal size give one circle. Separate circles
of equal size share a driving dimension through equality constraints.
Use `parameters.change` with a name from `diameter_parameters` and an
expression such as `6.1 mm` to edit the size. Undo reverses an application
or a refit in one step.

Read `scan.fit_report` with the returned `sketch` id, including after
reopening the design. Its report records the acceptance time values.
A missing or changed cloud sets `stale_source`. The point order, coordinates,
units, up axis and placement matter. Rebuild never fits the scan again.
Review the regions again after a reload, even if the point count is unchanged.

To replace a fit, call `scan.fit` on the current cloud, then pass the fresh
`fit` and `preview` to `scan.fit_apply` with `refit` set to the old sketch
id. Keep the same cloud, seat order and number of axes and driving sizes.
Refitting orients the new normal toward the accepted normal. Signed datum
errors and the constrained axes follow that orientation.
A change to the original geometry or its dimensions sets `geometry_changed`
and blocks replacement. Undo that edit or create a separate fit to keep it.
