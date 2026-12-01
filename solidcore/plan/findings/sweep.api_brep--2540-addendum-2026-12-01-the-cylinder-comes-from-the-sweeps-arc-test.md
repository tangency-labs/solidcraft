# Addendum: #2540's cylinder comes from the linear sweep's arc test (2026-12-01)

Addendum to `sweep.api_brep--2540-near-straight-spline-is-not-a-cylinder.md`, which left
where the cylinder comes from unmeasured.

![A chord with three marked points at parameters 0, 0.45 and 0.9. A dashed arc is the circle through the three points. A pale band lies each side of the arc. A thick curve, the cubic, starts and ends on the chord's ends, crosses the arc at the middle point and stays inside the band all along.](primitive.primitive_creation_p1--11394-near-straight-cubic-fits-a-circle.svg)

*Figure 1. Look at the thick curve: it is not the dashed circle, yet it never leaves the band the arc test allows.*

- **Where:** `PrimitiveCreation::create_linear_sweep`
  (`crates/solidcore/src/primitive/primitive_creation/p1/primitives.rs`). With
  `UpstreamFixes::linear_sweep_arc_is_cylinder` on (SolidCraft runs every flag), a profile
  curve that `Curve::is_arc(k, 8, arc_zero)` accepts is swept as its fitted circle's
  cylinder. It is not the recognition of a swept net (`copy_and_add_analytics`, which the
  record measured), not a record read back, and no combination of flags beyond that one.
- **Values**, worked in exact arithmetic from the span's four control points:
  - the circle through the span's points at 0, 0.45 and 0.9 of its parameter has radius
    216985.5604; with the span drawn the other way round, 252422.8046. Both are under the
    test's limit, the arc's length over `SM_EFF_ZERO_SQRT` (802887);
  - the seven points the test then holds to that circle are +2.85e-8, +2.47e-8, +3.7e-9,
    -1.96e-8, -3.01e-8, -1.28e-8 and +4.72e-8 off it;
  - the arc zero is `1e-9 * (1 + the ends' largest coordinate)`. In the plane z = 0 of
    SolidCraft's sketch (tangency-labs/solidcraft#11394, |x| up to 70.34) it is 7.13e-8, and
    the span is an arc. In this record's plane x = -22 (largest coordinate 26.34) it is
    2.73e-8, and the span is none. That is why the record's sweep and the rig entry never met
    the cylinder under any flag set.
- **What the cylinder did** (through SolidCraft's extrude, 10 mm, main at 333dd9fc35): the
  body's volume was 69.76334902858173, and 69.76334897407838 with the loop drawn the other
  way round, against the profile's 69.76334900132439
  (`5581067920105950431 / 80000000000000000`, Green's theorem). Its wall missed the span's
  end by 4.2e-8. Read back from its flat arrays, the cylinder's own NURBS form was refused by
  `Cone::is_nurb_surface_cylinder`: the form's two legs are 0.4460551 and 0.4460419 long, 1.31e-5
  apart, against a point zero of 1.41e-8 (the end tangents of an arc of 4.1e-6 rad meet at a
  point that rounding moves along the chord).
- **A distance does not separate the cases.** The issue's round-number span (control points
  1e-6 off its chord) is within 6.4e-19 of the circle of radius 135000 through its points, and
  a symmetric one within 1.1e-13 of radius 137030. Any piece that turns little lies closer to
  the circle through three of its points than to its own chord.
- **Now:** the sweep takes no polynomial B-spline for an arc (`profile_arc`,
  `BSplineCurve::is_polynomial`). A curve whose coordinates are polynomials of degree
  `n >= 1` lies on no circle: in `|c(t) - m|² = r²` the coefficient of `t^(2n)` is the squared
  length of the curve's leading coefficient. The span is swept as itself in either plane and
  drawn either way round, with the profile's volume.
- **Not covered:** a rational B-spline or an ellipse that turns little still goes through the
  sampled test, and so does the profile of a revolve (`sweep/analytic_revolution.rs`). Neither
  is measured here.
- **Tests:** `tests/issue_2540_near_straight_spline_extrusion.rs`
  (`with_arcs_swept_as_cylinders_the_span_is_swept_as_itself`),
  `primitives.rs` (`a_polynomial_profile_curve_is_no_arc`, which holds the radii, the zeros
  and both placements), `b_spline_curve/p1.rs`
  (`a_curve_is_polynomial_without_weights_or_with_equal_ones`).
  `tests/issue_1477_arc_sweep_cylinder.rs`: the cubic of SolidCraft #17462 is swept as itself
  (`issue_17462_a_very_short_cubic_is_swept_as_itself`), and the test of its cylinder about
  the sweep direction now sweeps the same arc as its rational quadratic.
