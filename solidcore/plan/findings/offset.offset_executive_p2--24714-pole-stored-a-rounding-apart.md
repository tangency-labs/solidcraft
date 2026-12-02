# A pole stored one rounding apart was not read as a pole, and no offset of its face was proved regular (2026-12-02)

Issue solidcraft#24714: a shell of a square-to-round body (a circle of radius 1500 on z = 0, a
rectangle 9000 x 8000 on z = 7000, four flat triangles and four ruled corner faces, built with
Boundary surfaces and stitched) was refused at any wall: "the offset is refused at face 3: its
offset by -12 is not proved regular" (`OffsetFailure::NotCertified`), the same at 1 mm.

![Left, face 3: a ruled face between a quarter circle and a line that end in one point V, the
side u = 1 of the face. Middle, V as stored: the arc's end and the line's end, 1.06e-12 mm
apart. Right, a scale of powers of ten: the gap in z, 9.1e-13, lies above what the pole test
allowed, 3.2e-27, and inside the rounding of the net's largest coordinate,
5.0e-11.](offset.offset_executive_p2--24714-pole-stored-a-rounding-apart.svg)

*Look at the scale on the right: the gap between the two stored ends against what a pole was
allowed before and is allowed now.*

## Mechanism

Each corner face is ruled between a quarter of the circle and the side of a flat triangle, which
end in the same point: the side `u = 1` (or `u = 0`) of the face is a pole. The two rows of the
net come from two sketches, one on z = 0 and one on an inclined plane, so the pole is stored as
two control points one unit in the last place of 7000 apart:

    (-2.7554552980815444e-13, -1500.0,              0.0)
    (-1.3010426069826032e-15, -1500.0000000000005,  9.115185458282344e-13)

`detect_pole` (`offset/construction/sheets.rs`) compared the control points of a side one
coordinate at a time, each against `gamma(32)` of that coordinate's own size. The pole lies on
the planes x = 0 and z = 0, so it allowed 1.96e-27 in x and 3.24e-27 in z against gaps of 2.74e-13
and 9.12e-13. The side was no pole, `RegularityForms::new` took the general path, the normal
`S_u x S_v` fell along the side to 4.5e-9 (from 1.7e7 across the face), and
`certify_regular_on` spent its 20,000 patches. The certified offset (`certified_offset`, `smooth_pole_boundary`) reads poles through the
same test.

The stored net, read exactly, does fold there: the 1.06e-12 mm side points where rounding left it,
and the curvature passes 1 / 12 per mm about 5e-6 mm from the vertex (vertex tolerance 0.012 mm).
The face meant has radii of curvature of 1332 mm and more.

## What the test does now

A side's control points are one point when they agree, in every coordinate, within the rounding
of the net's largest coordinate over all three axes (`coincidence`: `gamma(32)` of twice
`Patch::size`). A computed coordinate is off by `gamma(n)` of the sum of its terms' sizes
(Higham, section 3.1), the size of what it was computed from, however small it comes out;
`eval::collapse` bounds a row's rounding by the largest coordinate in the same way. On this body
the allowance is 5.0e-11 mm. The pole path is unchanged: it divides the vanishing factor out,
proves the leaving tangents coplanar, and carries the distance between the stored points into its
bounds (`pole_residual`).

## Measured

`certify_regular` on the body's eight offset faces, d = -12, 12, -1, 1 (a probe on the body's
record, not a test):

| faces | before | after |
|---|---|---|
| 0, 1, 2, 9 (flat triangles) | Regular | Regular |
| 3, 4, 7, 8 (corners) | NotCertified, 20,000 patches each; least radius found 1.4e-12 to 3.5e-12 mm | Regular; least radius found 1276.43 to 1331.74 mm (d < 0), 75,783.6 to 77,341.9 mm (d > 0) |

A stand-in of the same construction on other numbers (a circle of radius 30, a rectangle
160 x 110 on z = 90, the pole stored 1.6e-14 apart, one unit in the last place of 90) is refused
the same way before ("its offset by -2 is not proved regular") and certified after.

## The test body

The case that builds end to end is a tetrahedron with corners (0, 0, 0), (60, 0, 0), (0, 40, 0)
and (0, 0, 30) made the same way: three sketches (the legs on XY and XZ, the oblique face's
triangle on its own plane, its frame at the triangle's centroid), four Boundary surfaces each
lofted between two edges of different sketches that end in one corner, and a stitch. Its record
is `crates/solidcore-ops/tests/data/issue_24714_tetrahedron_of_lofted_faces.record.json`, as
SolidCraft wrote it. The poles at (0, 0, 30) and (0, 40, 0) are stored 3.6e-15 and 7.1e-15
apart. Shelled 2 inward and open at z = 0 (`a_tetrahedron_of_lofted_faces_whose_poles_are_stored_a_rounding_apart_shells`,
`solidcore-ops/src/offset/tests.rs`):

| | before | after |
|---|---|---|
| ops `shell(-2)` | `Err(WallFolds { largest: Some(9.2e-16) })`: a fold "proved" on the stored 7e-15 side of a flat face | `Ok`, 7 faces, 12 edges, 8 vertices, the full check passes |
| volume | none | 5214.807800230693; closed form `12000 - K^3 / 144`, `K = 120 - 2 (5 + sqrt(29))`: 5214.807800230695 |

## The shell is still refused, later

The certificate was the first obstacle, not the last. With the corner faces certified, the shell of
this body (and of the stand-ins) is refused at the loop gaps
(`OffsetFailure::LoopGapUncertified`), for three separate reasons met in this order
(`offset_executive/step_gaps.rs`, traced with temporary prints):

1. At each corner of the rectangle the two flat sides' offsets meet along a line from the rim to
   the point where the corner face's offset ends (26.85 mm long at a 12 mm wall).
   `close_loop_gap` finds it as the section of the two offsets, through both ends within 5e-13,
   but the proof it asks for has no bound for an `OffsetSurface`
   (`curve_surface_gap_bound_within`, `NetSurface::of`), and `plane_section_bridge` takes only a
   face that is a plane by kind. The flat sides are B-splines with a collapsed side (no plane
   has their parameters), so their offsets are `S + d n`.
2. A gap whose edge an earlier closure split has no original vertex (`close_gaps_of_faces`
   reads it from one of the gap's two edges only), so no bridge is sought for it.
3. Beside its pole a corner face is not extended far enough to reach the rim plane: the
   extension across a side is a share of the ruling, and the ruling's length falls to nothing at
   the pole. On the body above the face's rim edge stops 120.46 mm from the pole's image
   (`docs/offset-and-shell.md` section 5.2 names this as open).

A change tried for 1 (the bridge taken from a face whose extended surface is proved to lie in a
plane, `surface::implicit::lies_on`) and for 2 (the vertex read from the gap's other edge) closed
the first seven gaps on the body; 3 stands. Neither is part of this change.

## Not covered

- A pole whose stored points are farther apart than rounding (an imported net whose pole row
  agrees to 1e-10 of its size) is still a side to this test. `eval::collapse` classifies such a
  row as a pole within a reach; the certificate's bounds do not cover a surface a tolerance away
  from the stored one.
- The pole path's test that the leaving tangents are coplanar is relative to the tangents' own
  length (`gamma(64) * max_v`). It was not the obstacle here (two tangents are always coplanar).
- A cone's apex and a cusp are refused as before.
