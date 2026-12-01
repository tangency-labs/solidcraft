# sweep.rotational_sweep_geometry: a line ending a hair off the axis

`RotationalSweepGeometry::edge_sweep_higher` takes an edge end within its tolerance `eps` of the
axis as on it: that vertex sweeps no circle (`vertex_sweep_higher`), and the face is to close to
a point there. It revolved the edge's curve as it was, though. For a line ending a hair off the
axis, that gives a cone whose apex lies the same hair from the end, inside the face instead of on
its boundary, or (a line square to the axis) a plane trimmed by a circle of that radius on which
no edge lies. Moving the end to its foot on the axis before the line is revolved (`ends_on_axis`,
which the full revolve already used for B-spline ends) puts the apex on the boundary.

![Left, before: the two sides of a hexagon meeting at a corner Q a little past a dashed
horizontal axis; each side, continued, crosses the axis at its own point short of Q, marked as
the cones' apices. Right, after: the same corner, the sides drawn from Q's foot on the axis, so
both apices are that foot; Q is moved straight down onto the axis by a short dashed
line.](sweep.rotational_sweep_geometry--24712-line-end-on-axis.svg)

*Figure 1. Look at where the sides cross the axis: on the left short of the corner, on the right
at the corner's foot.*

## Measured

tangency-labs/solidcraft#24712: a hexagon of circumradius 20 (with or without a hole of diameter
22) swept along a line, a quarter turn of radius 20 and a line; its top corner lies on the turn's
axis, 1.3e-10 past it as the sketch solver left it. `sweep_along_segments` with the Level 2 check,
along the three pieces, the first two, the last two and the turn alone (16 bodies):

| Corners | Main 7591b9ff48 | Fix at d21aaf74ee |
|---|---|---|
| exact | 8 of 8 valid | 8 of 8 valid |
| solver's | 0 of 8 valid | 8 of 8 valid |

On main every body with the solver's corners failed with Bad Gap 2.38e-4, Bad Edge loc 2.38e-4
and Bad Surf Pole Approximation on the two cones at the corner, and with the last line also Bad
CurveCusp (offset 2.59e-5, tolerance 2.12e-3), the refusal of the issue. With the fix each has
its exact twin's counts.

A line from x0 to x = 2 on the x axis revolved about z (B-rep tolerance 1e-5, `eps` 1e-6):

| Turn | x0 | Trim curves, main | Trim curves, 42a9cc7c5c |
|---|---|---|---|
| 360 | 0 | 1 | 1 |
| 360 | 5e-7, 5e-6 | 4 | 1 |
| 90 | 0 | 3 | 3 |
| 90 | 5e-6 | 4 | 3 |

On main the extra trim curves are a circle or arc of radius x0, on which no edge lies since the
end's vertex sweeps none.

## Goldens

Eight rows of `sweep.rotational_sweep_geometry` move; the `near_axis` rows are the line above in
the fixtures. Each `near_axis` row now equals the `disc_*` row of the same line started on the axis
(`disc_line_full` 167 values, first block sum 29045.000018; `disc_line_quarter` 231 values,
57154.12891078), apart from x0 in the recorded vertex point.

| Row | n before | n after | First block sum before | First block sum after |
|---|---|---|---|---|
| `near_axis_in_tol_bline_full` | 263 | 167 | 71167.0000225 | 29045.0000185 |
| `near_axis_in_tol_line_full` | 263 | 167 | 71167.0000225 | 29045.0000185 |
| `near_axis_out_tol_bline_full` | 263 | 167 | 71167.000063 | 29045.000023 |
| `near_axis_out_tol_line_full` | 263 | 167 | 71167.000063 | 29045.000023 |
| `near_axis_out_tol_bline_quarter` | 263 | 231 | 71185.128994 | 57154.128916 |
| `near_axis_out_tol_line_quarter` | 263 | 231 | 71185.128994 | 57154.128916 |
| `gen0249` | 263 | 231 | 71154.138335 | 57123.096859 |
| `gen0075` | 231 | 231 | 56792.068299 | 56792.068213 |

`gen0249` loses the same block as the `near_axis` rows (a trim circle of a small radius).
`gen0075` moves by 1.5e-9 relative. Traced at 150b96c8c9: a line swept 0.001 degrees about an
axis along y, B-rep tolerance 1e-4, so `eps` 1e-4. Its start, and that end's vertex, lie 9.42e-6
from the axis, in the plane square to the axis through the base point, so the start's foot on the
axis is the base point. The sweep takes that vertex as on the axis (it sweeps no arc), and the
new cone has its apex at that foot, as for a line started on the axis; on main the apex was
where the line, continued, meets the axis, not at the foot. The line and the cone near that end
move by at most 9.42e-6, which fits the first block sum's change of 8.6e-5. `n` stays 231, the
count of the rows started on the axis, before and after: on main no trim arc of radius 9.42e-6
(1.6e-10 long over 0.001 degrees) was recorded either. The moved start stays 9.42e-6 from its vertex,
within `eps`, so the guard of 8794b4cfa6 keeps the move.

`near_axis_in_tol_*_quarter` did not move: main's side-curve test already dropped the arc of
radius 5e-7 there.
