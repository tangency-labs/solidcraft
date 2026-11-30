# query.curve_surface_gap: a correspondence that leaves a collapsed side

`curve_face_gap_bound` matches a curve to a face's surface through the nearest points of 257
equally spaced samples (`correspondence_samples`) and interpolates them with a cubic. Each drop
starts from its neighbour's parameters. At a curve end on a side of the net collapsed to one
point, every parameter of that side is equally near. A drop there can still take another one
than its neighbour's, and the cubic then leaves the side between the last two samples. The
proved bound holds for any correspondence, but it grows with that swing.

![Left: in the uv box, the samples of a curve lying on the side v = 1 run along that side, and
the last one, at the apex where the side u = 0 is one point, was dropped lower on u = 0; the
cubic through them leaves v = 1 between the last two samples. Right: the same samples with
that end moved up along u = 0 to its neighbour's v, the same point in space; the cubic stays
on v = 1.](query.curve_surface_gap--23054-collapsed-side-correspondence.svg)

*Figure 1. Look at the last sample on the left: the drop at the apex took another v, and the
cubic leaves the side to reach it. On the right that end has its neighbour's v.*

## Measured

On a Boundary Surface triangle of tangency-labs/solidcraft#23054 (two curves from one point,
a quarter circle of radius 6000 and a line 7365 long), at `d06bf42745`: the line lies within
2.0e-12 of its face (sampled at 401 points, each projected by Newton steps), and its proved gap
was 11.6. Twice that is the edge's tolerance, so the face was refused as "an edge tolerance
over 1 mm". On the test triangle in `curve_surface_gap.rs`
(`a_side_from_a_collapsed_corner_is_bounded_by_its_distance`), the drop at the apex gave
v = 1.58e-3 for the side at v = 0 and v = 0.99916 for the side at v = 1. Halfway between the
last two samples, the cubic's point was 8.8e-3 and 4.7e-3 off the curve, and the bounds were
9.57e-3 and 5.08e-3 for a gap of about 1e-11.

## What changed

Where the surface moves by at most the caller's `floor` between an end's own parameters and
those with one of them replaced by its neighbour's, `curve_face_gap_bound` also bounds over the
samples with that end slid back, and keeps the smaller bound (`slid_ends`). On the #23054
triangle the line's bound is now 2.5e-7. `seam_bound` uses the same samples and still takes
them as dropped.
