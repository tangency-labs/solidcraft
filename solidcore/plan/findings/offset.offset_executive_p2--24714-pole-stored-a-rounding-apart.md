# A lofted corner face stored its pole as two points, and no offset of the stored face is regular (2026-12-02)

Issue solidcraft#24714: a shell of a square-to-round body (a circle of radius 1500 on z = 0, a
rectangle 9000 x 8000 on z = 7000, four flat triangles and four ruled corner faces, built with
Boundary surfaces and stitched) was refused at any wall: "the offset is refused at face 3: its
offset by -12 is not proved regular" (`OffsetFailure::NotCertified`), the same at 1 mm.

This record was first written for another change (0372d4e19e, a wider pole test in the offset
certificate). That change was wrong and is withdrawn; the section "What was tried first and
withdrawn" says why. Everything else below describes the branch as it is now.

![Left, face 3: a ruled face between a quarter circle and a line that end in one point V, the
side u = 1 of the face. Middle, V as the loft stored it: the arc's end and the line's end,
1.06e-12 mm apart. Right, a scale of powers of ten: the gap in z, 9.1e-13, lies far above what a
side may differ by and still be a pole, 3.2e-27, and far below the vertex's tolerance, 1.2e-2.
Below the scale: now the loft stores V once, the gap is 0.](offset.offset_executive_p2--24714-pole-stored-a-rounding-apart.svg)

*Look at the middle: one vertex of the body, stored as two control points of the face's net.*

## Mechanism

Each corner face is ruled between a quarter of the circle and the side of a flat triangle, which
end in the same point: the side `u = 1` (or `u = 0`) of the face is meant as a pole. The two
curves come from two sketches, one on z = 0 and one on an inclined plane, so the one sketch point
arrives as two points one unit in the last place of 7000 apart, and the net stored both:

    (-2.7554552980815444e-13, -1500.0,              0.0)
    (-1.3010426069826032e-15, -1500.0000000000005,  9.115185458282344e-13)

`detect_pole` (`offset/construction/sheets.rs`) takes a side for a pole when its control points
agree, one coordinate at a time, within `gamma(32)` of that coordinate's own size: 1.96e-27 in x
and 3.24e-27 in z here, against gaps of 2.74e-13 and 9.12e-13. The side was no pole,
`RegularityForms::new` took the general path, the normal `S_u x S_v` fell along the side to 4.5e-9
(from 1.7e7 across the face), and `certify_regular_on` spent its 20,000 patches.

That refusal is right for the surface as stored. Read exactly, the stored net has a fourth side
1.06e-12 mm long that points where the rounding left it. On that side the stored normal is 6.9 to
9.1 degrees from the normal of the face that was meant, `S + 12 n` there is 1.44 to 1.91 mm from
where the meant face's offset is (the body's tolerance is 0.012 mm), and the least radius of
curvature found on the stored face is 2.07e-12 mm. The face meant has radii of 1332 mm and more.
So the fault is not in the certificate. It is in what was stored.

## Where the two points come from, and the change

The corner face is a loft of two curves one way with no curves across (`nurbs/network.rs`).
`build` already finds that every curve ends at one point there (`all_meet`, within the network's
crossing tolerance): it is how a three-sided loft is told from curves that meet end to end, which
are refused (`MeetAtEnd`). `construct` then skinned each fitted curve with its own end, so the net
got one control point for each curve at the side it had just decided was a point. The face made
over it (`crates/kernel/src/boundary_network.rs`, `face_of`) has one vertex there.

Now the loft stores that end once: every control point of the collapsed side is the first curve's
end (`Network::meet`). The net has an exact pole, and the offset certificate takes its exact pole
path with nothing to zero.

What kind of statement that is: at this layer nothing says "these curves share a vertex" except
the builder's own rule that curves ending within its crossing tolerance (0.01 mm from SolidCraft)
end at one point. It is the construction choosing its own output inside the tolerance it already
works to, in the one case it has already decided is a point; no certificate is asked to accept
anything. What the surface leaves each curve by at that end is inside that tolerance and is for
the caller's bound of each curve from the surface, as the fit's deviation is (`input_gap` in
SolidCraft, which gives the edges their tolerance). For ends farther apart than rounding, up to
the crossing tolerance, the surface changes from a four-sided net with a very short side to a
three-sided one.

## What was tried first and withdrawn

0372d4e19e widened `detect_pole`: a side was one point when its control points agreed within the
rounding of the net's largest coordinate (5.0e-11 mm on this body). The review of the pull request
found, rightly, that the pole path then certifies another surface than the stored one. It sets the
side's row to zero and proves regularity, and bounds the offset net, for the net with the side
made one point. With that allowance, on the kernel:

| net | read as a pole | what was certified | the stored surface |
|---|---|---|---|
| bilinear, x = 2^40, the corner stored twice 2^-10 apart in z | yes | offset by 1 at the side: (x, 0, -1), bound 6.1e-4 | `S + 1 n` there is (x + 1, 0, 0): sqrt(2) away |
| bilinear, side 100 at the origin, the corner stored twice 2^-45 apart in z | yes | offset by 1 at the side: (0, 0, -1), bound 3.9e-14 | `S + 1 n` there is (1, 0, 0): sqrt(2) away |
| a flat triangle, quadratic towards its corner, the corner stored twice 2.8e-14 apart | yes | `Regular` at -12, 12, -1, 1 | its normal at the side is more than 20 degrees off; least radius found 1.1e-13 mm (inward), 4.1e-15 mm (outward) |

The allowance is withdrawn entirely (e758b14a3e): `detect_pole` and `smooth_pole_boundary` are as
they were, and the tests and the tetrahedron record that asserted the certification of such nets
are removed. With the pole test as it was, the first two nets answer `Folds { largest: 9.8e-4 }`
and `Folds { largest: 2.8e-14 }`, and the third `NotCertified`.

## Tests

- `nurbs::network::tests::curves_one_way_that_end_in_one_point_loft_to_a_side_that_is_that_point`:
  two lines that end in one point, the second's end stored 2.8e-14 away in every coordinate, loft
  to a net with exactly one side that is that point bit for bit; its offset is certified regular
  at 12 and 1 either way (it is a plane's). Without the change the side holds two points and the
  test fails.
- `offset::construction::sheets::tests::a_side_inside_the_rounding_of_the_nets_size_is_still_a_side`
  and `..::a_flat_triangle_whose_corner_is_stored_twice_is_not_certified_as_its_plane`: the three
  nets of the table. Each derives the stored surface's own normal at the side (and, for the
  bilinear nets, `1 + d K < -1e6` there) and asserts that the side is no pole and the offset is
  not certified regular. They fail on 0372d4e19e.

## Measured on the reported design

Replayed with a command-line tool built from this branch (`solid.shell`, the faces at (0, 0, 0)
and (0, 0, 7000), inside). Loading the design computes its Boundary features again.

| | 12 mm | 1 mm |
|---|---|---|
| `main` c06b578e64 | "the offset is refused at face 3: its offset by -12 is not proved regular" | the same, "by -1" |
| this branch | "the offset is refused at face 0: a gap in its offset's loops cannot be bridged within tolerance" | the same |

In the body as it is built now, each of the four corner faces (3, 4, 7, 8, nets of 35 x 2) has
one side whose control points are one point bit for bit. As `main` builds the body those sides
are 1.02e-12 to 1.05e-12 mm long.

A stand-in made the same way on other numbers, a tetrahedron with corners (0, 0, 0), (60, 0, 0),
(0, 40, 0) and (0, 0, 30) from four Boundary surfaces lofted between edges of different sketches
and a stitch, shelled 2 mm inward and open at z = 0 (a script, not a test):

| | result |
|---|---|
| `main` | refused: "a wall of 2 mm does not fit, and no thinner wall builds either" |
| this branch | one closed body, 7 faces, 12 edges, 8 vertices, 5214.807800230699 mm3; closed form `12000 - K^3 / 144`, `K = 120 - 2 (5 + sqrt(29))`: 5214.807800230695 |

Two lines lofted one way whose far ends are a chosen distance apart (a script, not a test),
the face's edges and vertices in the kernel:

| ends apart | `main` | this branch |
|---|---|---|
| 0.005 mm | 4 edges, 4 vertices | 3 edges, 3 vertices |
| 1e-6 mm | 4 edges, 4 vertices | 3 edges, 3 vertices |
| 0 | 3 edges, 3 vertices | 3 edges, 3 vertices |

So ends that are apart by more than rounding and less than the crossing tolerance, which gave a
four-sided face with one very short edge, now give a three-sided face. Issue solidcraft#21312's
script gives the same four failed tests with the same numbers as on `main`.

## The shell is still refused, later

The certificate was the first obstacle, not the last. With the corner faces certified, the shell of
this body (and of stand-ins made the same way on other numbers) is refused at the loop gaps
(`OffsetFailure::LoopGapUncertified`), for three separate reasons met in this order
(`offset_executive/step_gaps.rs`, traced with temporary prints on the first state of this branch,
where the corner faces were certified as their pole nets):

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
   the pole. On the reported body the face's rim edge stops 120.46 mm from the pole's image
   (`docs/offset-and-shell.md` section 5.2 names this as open).

None of the three is part of this change.

## Not covered

- A body already saved with such a face keeps its stored net until the Boundary feature is
  computed again; its shell is refused at the certificate as before, rightly.
- A net from elsewhere (an import) whose pole row agrees only to rounding is still a side to the
  certificate, and refused.
- The pole path itself, for a side that `detect_pole` does accept with a residual that is not
  zero, certifies the net with the side made one point and not the stored net. That is so before
  this change and after it: a side whose gap lies in a coordinate large enough for the
  per-coordinate allowance, and every rational polar cap (the octant of a sphere of radius 10
  stores its pole row's middle point as 10 - 3.1e-16, and its stored normal on that side is 90
  degrees from the cap's). Not changed here.
- This body has such a side too. Face 2, the flat triangle made from curves both ways, stores
  its corner (-4500, -4000, 7000) as a row of eleven points that differ by up to 7.3e-12 in a
  coordinate, up to 1.4e-12 out of the triangle's plane. The allowance there is 2.8e-11 to
  5.0e-11, so the side is read as a pole and the face is certified regular, on `main` as here,
  while the stored normal at the two ends of that side is 23 and 43 degrees from the plane's. The
  builder's path for curves both ways is not changed by this change.
- A cone's apex and a cusp are refused as before.
