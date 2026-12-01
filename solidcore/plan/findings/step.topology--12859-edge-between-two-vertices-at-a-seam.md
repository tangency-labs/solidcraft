# step.topology: an edge between two vertices beside a closed spline's seam

`open_or_closed` (`crates/solidcore-step/src/topology.rs`) maps a STEP edge onto its closed
B-spline. Two vertices within the tolerance of the curve's seam cut the curve into two arcs: the
few micrometres between them, and the rest. The edge is the one it runs through in the curve's
direction. The reader refused every such edge ("a short edge across a closed spline's seam"), and
its nearest-point search put a vertex a hair before the seam at the curve's start.

![Two closed curves side by side, each with a seam mark at its right and two vertices V1 and V2
just below the seam, V1 nearer it. A dashed arrow inside each shows the curve's direction,
counter-clockwise. Left: the thick arc runs from V1 up through the seam and all the way round to
V2. Right: the thick arc is only the short piece from V2 to V1.](step.topology--12859-edge-between-two-vertices-at-a-seam.svg)

*Figure 1. Look at the thick arc: the same two vertices bound the whole curve on the left and a
few micrometres on the right.*

- **Now:** the search (`project`) refines beside both ends of a closed curve and keeps the nearer
  result. The long arc is the whole curve, both vertices at the seam. The short arc is its own
  interval on the curve started anew at the edge's start.
- **Short or long:** read from the lengths of the edge's two pieces, from its start to the seam
  and from the seam to its end, not from its share of the parameter range (a knot span of any
  length may lie on the last micrometre of a curve). Both proved at most twice the tolerance
  long: the short arc. One proved longer: the rest of the curve. The lengths are the kernel's
  enclosures (`curve_length_at_most`), never samples, and a length it does not settle is refused.
- **Read:** Patrikalakis, Maekawa and Cho, *Shape Interrogation for Computer Aided Design and
  Manufacturing*, §7.2.1: a bounded curve's end points are handled apart from its interior, and
  the distances compared for the absolute minimum
  (https://web.mit.edu/hyperbook/Patrikalakis-Maekawa-Cho/node135.html). On a closed curve the two
  end points are one point in space, so both are candidates.
- **Tests:** `a_point_a_hair_before_a_closed_curves_seam_projects_before_the_seam`,
  `an_edge_round_a_closed_spline_between_two_vertices_at_its_seam_is_the_whole_curve`,
  `a_short_edge_across_a_closed_splines_seam_is_that_edge_not_the_whole_curve`,
  `a_short_edge_across_a_seam_is_short_however_its_knots_are_spaced`.
