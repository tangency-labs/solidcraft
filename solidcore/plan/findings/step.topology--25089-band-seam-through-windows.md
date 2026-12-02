# step.topology: a band's seam through the windows that cover every angle

A band face (a cylinder or cone wall between its two rims, written without a seam) gets one in
`band_seam` (`crates/solidcore-step/src/assembly/seams.rs`): a ruling from rim to rim that no
other loop of the face reaches. A wall with windows that overlap in angle has no such ruling, and
the face was refused ("a band whose other loops leave its seam no angle"), so the part came in
open. The same wall written as two half faces read, cut along rulings that cross the windows.

![The wall of a tube unrolled: angle about the axis across, 0 degrees at the left edge and 360 at
the right, height up, a rim along the bottom and the top. Window 2 spans the middle, high up.
Window 1 lies lower, split by the left and right edges, since it runs across angle 0, and it
overlaps window 2 in angle near the left. A vertical seam runs at one angle from the bottom rim up
to window 1, a dashed stretch crosses the window, and a second seam edge runs from the window's
top up to the top rim.](step.topology--25089-band-seam-through-windows.svg)

*Figure 1. Look at the vertical line: no angle runs from rim to rim clear of both windows, so the
seam goes through window 1, as two edges with the window between them.*

- **Now:** where no angle is clear on a cylinder or cone, `seam_through_loops` takes one ruling
  through the loops it crosses. Its crossings with every loop, from the lowest up, must be one of
  the lower rim, two of each window it meets, one after the other, and one of the upper rim, each
  further than the tolerance from the next; every piece of every loop must meet it once or not at
  all (`meets`, the test `wound_band_seam` uses). Between a window's two crossings the ruling is in
  the window's hole, so the stretches left in the face run rim to window, window to window, window
  to rim. Each crossed loop is split there, and each stretch is a seam edge joining the loops at
  its ends, out and back (`join_by_seam`). The rulings tried are the middles of the ranges between
  the blocked arcs' ends, widest first, away from the loops' vertices and the joints of their
  pieces.
- **Why it is a seam:** each stretch joins two of the face's boundaries into one, so the band
  with the windows it crosses becomes one disc on the surface's parameters, the windows it misses
  holes in it. On the parameters each stretch appears twice, at the ruling's angle and a turn
  on, as any seam does.
- **Read:** J. Erickson and S. Har-Peled, "Optimally cutting a surface into a disk", *Discrete &
  Computational Geometry* 31 (2004) 37–59: a surface with boundary is cut into a disc by a cut
  graph whose paths join its boundaries; a path from one boundary to the next joins them, and a
  path from a boundary to itself would cut a piece off. Here the cut is one ruling, its paths
  joining the rims through the windows it crosses, each window crossed once.
- **Not taken:** a sphere's or a revolution's band (meridians, not rulings), and a ruling that
  crosses one window twice (a window not convex in height along it). Where every ruling does,
  the face is refused, naming it: "a band whose other loops leave its seam no angle, and no
  ruling that crosses each of them once".
- **Tests** (`crates/solidcore-step/src/topology_tests.rs`):
  `a_band_whose_windows_together_cover_every_angle_gets_its_seam_through_one`,
  `a_band_seam_runs_through_two_windows_from_one_to_the_next`,
  `a_band_seam_never_crosses_one_window_twice`,
  `a_band_whose_every_ruling_crosses_a_window_twice_is_refused`; and in SolidCraft
  `a_tube_whose_windows_together_cover_every_angle_imports_closed`.
