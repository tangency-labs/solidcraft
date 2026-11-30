//! What a drawing's offset section measures and decides of plain numbers.
//!
//! [`box_reach`] encloses a body in a cutting prism: how far a box of given half sizes reaches
//! along a direction, whichever way the box sits to it. [`hatch_origin`] anchors a section's
//! hatch lines so that no line runs through a vertex: the lines are laid at the middle of the
//! widest gap between the heights the vertices have across them, modulo the spacing.
//!
//! The cut's faces and its jogs ([`CutPlane`]): which planar face lies on a cutting plane and
//! faces out of the side the section keeps ([`faces_out_of`]), which side of a jog a point
//! lies on ([`CutPlane::past_middle`]), and, along the cut's depth (each cutting plane's `y`,
//! the parent view's normal), which spans of a jog have cut material on both sides
//! ([`covered_on_both_sides`]) and so which of a jog's edges is drawn, clipped or left out
//! ([`jog_edge`]).

use crate::geom::vector3d::Vec3;
use crate::math::det::hypot;

/// How far a box with half sizes `half` (its centre at the origin, its sides along the axes)
/// reaches along the direction `axis`: the sum of each half size times the size of the
/// direction's component along it. For a unit direction this is the half width of the box's
/// shadow on it.
#[must_use]
pub fn box_reach(half: [f64; 3], axis: [f64; 3]) -> f64 {
    let [x, y, z] = axis;
    Vec3::from(half).dot(Vec3::new(x.abs(), y.abs(), z.abs()))
}

/// Where the hatch lines of a section are anchored. `normal` is the unit direction square to the
/// lines, `starts` are the points of the section's outline (the vertex heights are taken from
/// them), and `spacing` is the distance between lines. The result is the point
/// `normal * phase`, `phase` in `[0, spacing)`: the middle of the widest gap between the
/// vertex heights (each their height along `normal` modulo `spacing`, the gap after the highest
/// running on to the lowest plus `spacing`). A point that is not finite has no height and is
/// left out; with no heights the anchor is the origin.
#[must_use]
pub fn hatch_origin(
    normal: [f64; 2],
    starts: impl IntoIterator<Item = [f64; 2]>,
    spacing: f64,
) -> [f64; 2] {
    let [nx, ny] = normal;
    let mut heights: Vec<f64> = starts
        .into_iter()
        .map(|[x, y]| ((nx * x) + (ny * y)).rem_euclid(spacing))
        .filter(|height| height.is_finite())
        .collect();
    heights.sort_unstable_by(f64::total_cmp);
    let first = heights.first().copied().unwrap_or_default();
    let next = heights
        .iter()
        .copied()
        .skip(1)
        .chain(std::iter::once(first + spacing));
    let phase = heights
        .iter()
        .copied()
        .zip(next)
        .max_by(|(a, b), (c, d)| (b - a).total_cmp(&(d - c)))
        .map_or(0.0, |(a, b)| ((a + b) * 0.5).rem_euclid(spacing));
    [nx * phase, ny * phase]
}

/// How near antiparallel a face's unit normal and a cutting plane's must be, by their dot
/// product, for the face to face out of the side the section keeps: within `1e-9` of `-1`.
pub const FACING: f64 = 1.0 - 1e-9;

/// A cutting plane of a section: a point on it and the unit axes of its frame. Its normal,
/// `x` x `y`, points into the side the section keeps; for a drawing's cutting line `x` runs
/// along the line's segment and `y` along the parent view's normal (the cut's depth).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CutPlane {
    /// A point on the plane.
    pub origin: Vec3,
    /// The unit direction along the plane's segment.
    pub x: Vec3,
    /// The unit direction of the cut's depth.
    pub y: Vec3,
}

impl CutPlane {
    /// The plane's normal, `x` x `y`.
    #[must_use]
    pub fn normal(&self) -> Vec3 {
        self.x.cross(self.y)
    }

    /// How far `p` lies along the cut's depth from the plane's origin.
    #[must_use]
    pub fn depth(&self, p: Vec3) -> f64 {
        p.distance_along(self.origin, self.y)
    }

    /// Whether `p` lies past the middle of this plane's segment from its origin to `end`
    /// (measured along `x`): for a jog, whether `p` is on the side of the leg after it.
    #[must_use]
    pub fn past_middle(&self, p: Vec3, end: Vec3) -> bool {
        p.distance_along(self.origin, self.x) > 0.5 * end.distance_along(self.origin, self.x)
    }

    /// The lowest height above the plane (along its normal) of the box with centre `centre`
    /// and half sizes `half`, its sides along the axes.
    #[must_use]
    pub fn box_lowest(&self, centre: Vec3, half: [f64; 3]) -> f64 {
        let n = self.normal();
        centre.distance_along(self.origin, n) - box_reach(half, [n.x, n.y, n.z])
    }

    /// The depths the box with centre `centre` and half sizes `half` spans, low then high.
    #[must_use]
    pub fn box_depths(&self, centre: Vec3, half: [f64; 3]) -> [f64; 2] {
        let (mid, reach) = (
            self.depth(centre),
            box_reach(half, [self.y.x, self.y.y, self.y.z]),
        );
        [mid - reach, mid + reach]
    }
}

/// Whether a planar face on the plane `face` lies in the cutting plane `cut` within `tol` (its
/// origin's height above `cut`) and faces against `cut`'s normal ([`FACING`]), out of the side
/// the section keeps.
#[must_use]
pub fn faces_out_of(cut: &CutPlane, face: &CutPlane, tol: f64) -> bool {
    let n = cut.normal();
    face.normal().dot(n) <= -FACING && face.origin.distance_along(cut.origin, n).abs() <= tol
}

/// The depth span (on `first`, the cutting line's first plane) of the material a face of a
/// cut reaches a jog with. The face lies on `face`, and `segments` are its material's straight
/// sides in `face`'s coordinates; the jog meets `face` at `at`. The sides along the jog
/// (both ends within `tol` of it, across `face`'s `x`) are the material there, each as its
/// span of depths, low then high. A wall can cover only part of the jog's edge.
#[must_use]
pub fn spans_at_jog(
    face: &CutPlane,
    segments: impl IntoIterator<Item = [[f64; 2]; 2]>,
    at: Vec3,
    first: &CutPlane,
    tol: f64,
) -> Vec<[f64; 2]> {
    let x = at.distance_along(face.origin, face.x);
    let shift = first.depth(face.origin);
    segments
        .into_iter()
        .filter(|[a, b]| (a[0] - x).abs() <= tol && (b[0] - x).abs() <= tol)
        .map(|[a, b]| [a[1].min(b[1]) + shift, a[1].max(b[1]) + shift])
        .collect()
}

/// The depths of an edge's ends `a` and `b` on `first`, in that order, or none when they are
/// `tol` apart at most: an edge seen end on along the cut's depth.
#[must_use]
pub fn depth_span(first: &CutPlane, a: Vec3, b: Vec3, tol: f64) -> Option<[f64; 2]> {
    let (a, b) = (first.depth(a), first.depth(b));
    ((b - a).abs() > tol).then_some([a, b])
}

/// The span between two depths, low then high.
fn sorted([a, b]: [f64; 2]) -> [f64; 2] {
    [a.min(b), a.max(b)]
}

/// The sorted union of `spans`, joining only those apart by `tol` at most.
#[must_use]
pub fn covered_spans(mut spans: Vec<[f64; 2]>, tol: f64) -> Vec<[f64; 2]> {
    spans.sort_unstable_by(|a, b| a[0].total_cmp(&b[0]));
    let mut merged: Vec<[f64; 2]> = Vec::new();
    for [lo, hi] in spans {
        if let Some(last) = merged.last_mut().filter(|last| lo <= last[1] + tol) {
            last[1] = last[1].max(hi);
        } else {
            merged.push([lo, hi]);
        }
    }
    merged
}

/// The intersection of two sorted unions of spans.
#[must_use]
pub fn shared_spans(a: &[[f64; 2]], b: &[[f64; 2]]) -> Vec<[f64; 2]> {
    let (mut i, mut j) = (0, 0);
    let mut shared = Vec::new();
    while let (Some(&[a0, a1]), Some(&[b0, b1])) = (a.get(i), b.get(j)) {
        let (lo, hi) = (a0.max(b0), a1.min(b1));
        if lo < hi {
            shared.push([lo, hi]);
        }
        if a1 <= b1 {
            i += 1;
        } else {
            j += 1;
        }
    }
    shared
}

/// The parts of `span` that the sorted union `covered` leaves, ignoring gaps of `tol` or less.
#[must_use]
pub fn uncovered_spans([lo, hi]: [f64; 2], covered: &[[f64; 2]], tol: f64) -> Vec<[f64; 2]> {
    let mut cursor = lo;
    let mut kept = Vec::new();
    let first = covered.partition_point(|span| span[1] <= lo);
    for &[a, b] in covered.iter().skip(first).take_while(|span| span[0] < hi) {
        if a > cursor + tol {
            kept.push([cursor, a]);
        }
        cursor = cursor.max(b);
    }
    if hi > cursor + tol {
        kept.push([cursor, hi]);
    }
    kept
}

/// The material a cut leg puts against a jog's edge between the depths `ends` (either way
/// round): all of it, or, where the leg's face is a cut face with an original wall trimmed out
/// of it, the part of it that face's spans at the jog (`face`, [`spans_at_jog`]) cover, joined
/// across gaps of `tol`.
#[must_use]
pub fn edge_material(ends: [f64; 2], face: Option<Vec<[f64; 2]>>, tol: f64) -> Vec<[f64; 2]> {
    let span = sorted(ends);
    match face {
        Some(spans) => shared_spans(&[span], &covered_spans(spans, tol)),
        None => vec![span],
    }
}

/// The depths of a jog that cut material covers on both sides: the material spans of its
/// edges, each with the side of the jog it is on, joined on each side across gaps of `tol`
/// and then intersected.
#[must_use]
pub fn covered_on_both_sides(
    edges: impl IntoIterator<Item = (bool, [f64; 2])>,
    tol: f64,
) -> Vec<[f64; 2]> {
    let (after, before): (Vec<_>, Vec<_>) = edges.into_iter().partition(|(side, _)| *side);
    let side = |spans: Vec<(bool, [f64; 2])>| {
        covered_spans(spans.into_iter().map(|(_, s)| s).collect(), tol)
    };
    shared_spans(&side(before), &side(after))
}

/// `spans` of depth on `first` as depths on `plane` instead (measured from its origin).
#[must_use]
pub fn depths_from(first: &CutPlane, plane: &CutPlane, spans: &[[f64; 2]]) -> Vec<[f64; 2]> {
    let shift = first.depth(plane.origin);
    spans
        .iter()
        .map(|&[lo, hi]| [lo - shift, hi - shift])
        .collect()
}

/// How a jog's edge spanning `span` is drawn where cut material covers the depths `covered`
/// on both sides of the jog.
#[derive(Clone, Debug, PartialEq)]
pub enum JogEdge {
    /// Drawn whole: no covered depth reaches it.
    Kept,
    /// Left out: cut material lies on both sides of all of it.
    Omitted,
    /// Drawn only over these spans, the rest lying between cut material.
    Clipped(Vec<[f64; 2]>),
}

/// How a jog's edge between the depths `ends` (either way round) is drawn, given the depths
/// `covered` with cut material on both sides of the jog ([`covered_on_both_sides`]), ignoring
/// gaps of `tol` or less.
#[must_use]
pub fn jog_edge(ends: [f64; 2], covered: &[[f64; 2]], tol: f64) -> JogEdge {
    let span = sorted(ends);
    let kept = uncovered_spans(span, covered, tol);
    if kept.as_slice() == [span] {
        JogEdge::Kept
    } else if kept.is_empty() {
        JogEdge::Omitted
    } else {
        JogEdge::Clipped(kept)
    }
}

/// The points of a cutting line (a polyline turning square at each inner point) with every
/// inner segment no longer than `tol` closed: a body cut with that tolerance cannot tell a jog
/// that short from none, and the kernel merges its two ends into one vertex, so the cut is made
/// as if it were not there. A short segment is closed by moving the segment after it back by
/// it, onto the line of the one before; the segment after that one, square to the moved one
/// and so along the closed one, takes up the difference, so no point moves by more than `tol`
/// and nothing farther along the line moves at all. Segments left running straight on are
/// joined. The two end segments are carried on by the cut whatever their length, so they are
/// never closed; a line closed down to its two ends is one straight cut.
#[must_use]
pub fn close_short_segments(points: &[[f64; 2]], tol: f64) -> Vec<[f64; 2]> {
    let mut out: Vec<[f64; 2]> = points.to_vec();
    let length = |a: [f64; 2], b: [f64; 2]| hypot(b[0] - a[0], b[1] - a[1]);
    let mut i = 1;
    // Segment `i - 1` to `i`; inner segments only (both ends are inner points).
    while i + 1 < out.len() {
        let (Some(&a), Some(&b)) = (out.get(i - 1), out.get(i)) else {
            break;
        };
        if i >= 2 && length(a, b) <= tol {
            let d = [b[0] - a[0], b[1] - a[1]];
            if let Some(next) = out.get_mut(i + 1) {
                *next = [next[0] - d[0], next[1] - d[1]];
            }
            out.remove(i);
            // The point before may now lie on a straight run; look again from there.
            i -= 1;
        } else {
            i += 1;
        }
    }
    join_straight_runs(out, tol)
}

/// The length of the shortest inner segment of a cutting line's `points` (one with both ends
/// inner points) that is no longer than `tol`, if one is. A body whose own tolerance is `tol`
/// cannot hold a step that short as two vertices, so neither a cut along it nor its cut faces
/// can be exact.
#[must_use]
pub fn inner_segment_within(points: &[[f64; 2]], tol: f64) -> Option<f64> {
    let inner = points
        .get(1..points.len().saturating_sub(1))
        .unwrap_or_default();
    inner
        .windows(2)
        .filter_map(|w| match *w {
            [a, b] => Some(hypot(b[0] - a[0], b[1] - a[1])),
            _ => None,
        })
        .filter(|length| *length <= tol)
        .min_by(f64::total_cmp)
}

/// The length of the step that closing a cutting line's `points` ([`close_short_segments`]) with
/// `tol` leaves where steps that were each no longer than `tol` add up to one longer than it,
/// if there is one. Closing is per step: each short step moves the leg after it, and the step
/// after that takes up the difference, so a staircase of short steps (each at most `tol`) is
/// closed until the running difference passes `tol`, and that difference is kept as one step.
/// It is the shortest inner segment of the closed line longer than `tol`, no longer than the
/// short steps together, and not one of the line's own inner segments (a step the line had
/// keeps its length).
#[must_use]
pub fn accumulated_step(points: &[[f64; 2]], tol: f64) -> Option<f64> {
    let inner = |points: &[[f64; 2]]| -> Vec<f64> {
        points
            .get(1..points.len().saturating_sub(1))
            .unwrap_or_default()
            .windows(2)
            .filter_map(|w| match *w {
                [a, b] => Some(hypot(b[0] - a[0], b[1] - a[1])),
                _ => None,
            })
            .collect()
    };
    let own = inner(points);
    let together: f64 = own.iter().filter(|l| **l <= tol).sum();
    if together <= 0.0 {
        return None;
    }
    inner(&close_short_segments(points, tol))
        .into_iter()
        .filter(|l| *l > tol && *l <= together * (1.0 + 1e-9))
        .filter(|l| !own.iter().any(|o| (o - l).abs() <= 1e-12 * (1.0 + l)))
        .min_by(f64::total_cmp)
}

/// `points` without the inner points that lie, within `tol`, on the straight run from the
/// point before them to the point after.
fn join_straight_runs(points: Vec<[f64; 2]>, tol: f64) -> Vec<[f64; 2]> {
    let mut out: Vec<[f64; 2]> = Vec::with_capacity(points.len());
    for p in points {
        if let [.., before, last] = out.as_slice() {
            let (u, v) = (
                [last[0] - before[0], last[1] - before[1]],
                [p[0] - last[0], p[1] - last[1]],
            );
            let along = u[0] * v[0] + u[1] * v[1];
            let across = (u[0] * v[1] - u[1] * v[0]) / hypot(u[0], u[1]).max(f64::MIN_POSITIVE);
            if along > 0.0 && across.abs() <= tol {
                out.pop();
            }
        }
        out.push(p);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_box_reaches_its_half_size_along_an_axis() {
        assert_eq!(box_reach([1.0, 2.0, 3.0], [1.0, 0.0, 0.0]), 1.0);
        assert_eq!(box_reach([1.0, 2.0, 3.0], [0.0, 0.0, -1.0]), 3.0);
    }

    #[test]
    fn a_box_reaches_the_sum_of_its_slanted_shadows() {
        // 3-4-5: 0.6 * 1 + 0.8 * 2 = 2.2 along (0.6, -0.8, 0); the sign of a component does not matter.
        let reach = box_reach([1.0, 2.0, 3.0], [0.6, -0.8, 0.0]);
        assert!((reach - 2.2).abs() < 1e-12, "{reach}");
    }

    #[test]
    fn hatch_lines_run_through_the_widest_gap_between_vertex_heights() {
        // Heights 1, 2, 9 on spacing 10: gaps 1, 7 and (1 + 10) - 9 = 2; the widest, 2 to 9, has its middle at 5.5.
        let origin = hatch_origin([0.0, 1.0], [[3.0, 1.0], [-4.0, 12.0], [0.0, 9.0]], 10.0);
        assert_eq!(origin, [0.0, 5.5]);
    }

    #[test]
    fn hatch_lines_wrap_past_the_highest_vertex() {
        // Heights 1 and 2 on spacing 10: the widest gap, 2 to 11, has its middle at 6.5.
        let origin = hatch_origin([1.0, 0.0], [[1.0, 7.0], [2.0, 7.0]], 10.0);
        assert_eq!(origin, [6.5, 0.0]);
    }

    #[test]
    fn hatch_lines_with_no_vertex_anchor_at_the_origin() {
        assert_eq!(
            hatch_origin([0.0, 1.0], [[f64::NAN, 0.0]], 10.0),
            [0.0, 0.0]
        );
        assert_eq!(
            hatch_origin([0.0, 1.0], std::iter::empty(), 10.0),
            [0.0, 0.0]
        );
    }

    /// A leg along x at the origin, its depth along y: its normal is z.
    fn leg() -> CutPlane {
        CutPlane {
            origin: Vec3::new(0.0, 0.0, 0.0),
            x: Vec3::new(1.0, 0.0, 0.0),
            y: Vec3::new(0.0, 1.0, 0.0),
        }
    }

    #[test]
    fn a_face_on_the_cutting_plane_facing_against_it_faces_out() {
        // The face's frame (y, x) has normal y x x = -z, against the leg's z; its origin is 1e-7 above.
        let face = CutPlane {
            origin: Vec3::new(5.0, 3.0, 1e-7),
            x: Vec3::new(0.0, 1.0, 0.0),
            y: Vec3::new(1.0, 0.0, 0.0),
        };
        assert!(faces_out_of(&leg(), &face, 1e-6));
        // Twice as far above as the tolerance allows, it lies off the plane.
        assert!(!faces_out_of(&leg(), &face, 0.5e-7));
        // With the leg's own frame its normal is z, the kept side: it faces in.
        assert!(!faces_out_of(
            &leg(),
            &CutPlane {
                origin: face.origin,
                ..leg()
            },
            1e-6
        ));
    }

    #[test]
    fn a_box_below_a_cutting_plane_reaches_its_half_size_below_its_centre() {
        // Centre 2 above along z with half height 3: its lowest point is 2 - 3 = -1.
        let plane = leg();
        assert_eq!(
            plane.box_lowest(Vec3::new(9.0, 9.0, 2.0), [1.0, 1.0, 3.0]),
            -1.0
        );
        // Along the depth y: centre 4 with half size 1 spans depths 3 to 5.
        assert_eq!(
            plane.box_depths(Vec3::new(9.0, 4.0, 2.0), [1.0, 1.0, 3.0]),
            [3.0, 5.0]
        );
    }

    #[test]
    fn a_point_past_the_middle_of_a_jog_is_on_the_next_legs_side() {
        // A jog from x = 0 to its next leg at x = 4: its middle is 2.
        let jog = leg();
        let next = Vec3::new(4.0, 0.0, 0.0);
        assert!(jog.past_middle(Vec3::new(3.0, 7.0, 0.0), next));
        assert!(!jog.past_middle(Vec3::new(1.0, 7.0, 0.0), next));
    }

    #[test]
    fn a_faces_sides_along_the_jog_are_its_material_there() {
        // The face's origin is at depth 10 on the first plane and the jog meets it at its x = 2.
        let face = CutPlane {
            origin: Vec3::new(0.0, 10.0, 0.0),
            ..leg()
        };
        let at = Vec3::new(2.0, 99.0, 0.0);
        let sides = [
            [[2.0, 5.0], [2.0, 1.0]],        // along the jog: depths 10 + 1 to 10 + 5
            [[2.0, 1.0], [3.0, 1.0]],        // across it
            [[2.0 + 1e-9, 6.0], [2.0, 8.0]], // along it within the tolerance: 16 to 18
        ];
        assert_eq!(
            spans_at_jog(&face, sides, at, &leg(), 1e-6),
            vec![[11.0, 15.0], [16.0, 18.0]]
        );
    }

    #[test]
    fn an_edge_seen_end_on_has_no_depth_span() {
        let plane = leg();
        // Ends at depths 3 and 1, kept in their order.
        assert_eq!(
            depth_span(
                &plane,
                Vec3::new(0.0, 3.0, 0.0),
                Vec3::new(5.0, 1.0, 0.0),
                1e-6
            ),
            Some([3.0, 1.0])
        );
        // Ends apart only across the depth.
        assert_eq!(
            depth_span(
                &plane,
                Vec3::new(0.0, 3.0, 0.0),
                Vec3::new(5.0, 3.0, 7.0),
                1e-6
            ),
            None
        );
    }

    #[test]
    fn spans_join_across_gaps_of_the_tolerance_and_intersect() {
        // 0..1 and 1.05..2 join across a gap of 0.05 <= 0.1; 3..4 stays apart.
        assert_eq!(
            covered_spans(vec![[3.0, 4.0], [1.05, 2.0], [0.0, 1.0]], 0.1),
            vec![[0.0, 2.0], [3.0, 4.0]]
        );
        // [0, 2] u [3, 4] with [1, 3.5]: [1, 2] and [3, 3.5].
        assert_eq!(
            shared_spans(&[[0.0, 2.0], [3.0, 4.0]], &[[1.0, 3.5]]),
            vec![[1.0, 2.0], [3.0, 3.5]]
        );
        // 0..10 less 2..3 and 3.05..5 (a gap of 0.05, ignored) keeps 0..2 and 5..10.
        assert_eq!(
            uncovered_spans([0.0, 10.0], &[[2.0, 3.0], [3.05, 5.0]], 0.1),
            vec![[0.0, 2.0], [5.0, 10.0]]
        );
    }

    #[test]
    fn a_legs_material_is_its_faces_part_of_the_edge() {
        // An edge from depth 4 down to 0 is all material without a trimmed face...
        assert_eq!(edge_material([4.0, 0.0], None, 0.1), vec![[0.0, 4.0]]);
        // ...and only where the face's sides, 1..2 and 2.05..3 (joined) and 5..6, meet it.
        assert_eq!(
            edge_material(
                [4.0, 0.0],
                Some(vec![[5.0, 6.0], [2.05, 3.0], [1.0, 2.0]]),
                0.1
            ),
            vec![[1.0, 3.0]]
        );
    }

    #[test]
    fn a_jog_is_covered_where_both_sides_have_material() {
        // Before: 0..4. After: 1..2 and 2.05..6, joined to 1..6. Both: 1..4.
        let edges = [(false, [0.0, 4.0]), (true, [1.0, 2.0]), (true, [2.05, 6.0])];
        assert_eq!(covered_on_both_sides(edges, 0.1), vec![[1.0, 4.0]]);
        // One side alone covers nothing.
        assert_eq!(
            covered_on_both_sides([(true, [0.0, 4.0])], 0.1),
            Vec::<[f64; 2]>::new()
        );
    }

    #[test]
    fn depths_on_the_first_plane_shift_to_another_planes_origin() {
        // A plane whose origin is at depth 3 on the first: depth 5 is 2 from it.
        let other = CutPlane {
            origin: Vec3::new(7.0, 3.0, 1.0),
            ..leg()
        };
        assert_eq!(depths_from(&leg(), &other, &[[5.0, 6.0]]), vec![[2.0, 3.0]]);
    }

    #[test]
    fn a_jog_edge_is_kept_omitted_or_clipped_by_the_covered_depths() {
        let covered = [[1.0, 4.0]];
        // 5..6 is beyond the covered depths, either way round.
        assert_eq!(jog_edge([6.0, 5.0], &covered, 0.1), JogEdge::Kept);
        // 1.05..3.95 lies within them up to gaps of 0.05.
        assert_eq!(jog_edge([3.95, 1.05], &covered, 0.1), JogEdge::Omitted);
        // 0..6 keeps 0..1 and 4..6.
        assert_eq!(
            jog_edge([0.0, 6.0], &covered, 0.1),
            JogEdge::Clipped(vec![[0.0, 1.0], [4.0, 6.0]])
        );
    }

    #[test]
    fn a_step_no_longer_than_the_tolerance_is_closed_and_the_legs_join() {
        // The step from (5, 0) up 0.001 closes: the last leg moves down 0.001 onto y = 0.
        let line = [[0.0, 0.0], [5.0, 0.0], [5.0, 0.001], [9.0, 0.001]];
        assert_eq!(
            close_short_segments(&line, 0.001),
            vec![[0.0, 0.0], [9.0, 0.0]]
        );
        // A step longer than the tolerance stays.
        assert_eq!(close_short_segments(&line, 0.0005), line.to_vec());
    }

    #[test]
    fn the_segment_after_a_closed_step_takes_up_the_difference() {
        // The step of 0.001 closes, the middle leg moves down onto y = 0 and the next step,
        // from y = 0 to 4, grows by 0.001; the last leg and its points stay.
        let line = [
            [0.0, 0.0],
            [5.0, 0.0],
            [5.0, 0.001],
            [7.0, 0.001],
            [7.0, 4.0],
            [9.0, 4.0],
        ];
        assert_eq!(
            close_short_segments(&line, 0.001),
            vec![[0.0, 0.0], [7.0, 0.0], [7.0, 4.0], [9.0, 4.0]]
        );
    }

    #[test]
    fn short_steps_that_add_up_to_a_longer_one_are_reported() {
        // Steps of 9, 9 and 9 millionths with a tolerance of 20 millionths: the first closes, the
        // second (now 18 millionths from the first leg) closes, the third (27) is kept.
        let stair = [
            [0.0, 0.1],
            [1.0, 0.1],
            [1.0, 0.1 + 9e-6],
            [2.0, 0.1 + 9e-6],
            [2.0, 0.1 + 18e-6],
            [3.0, 0.1 + 18e-6],
            [3.0, 0.1 + 27e-6],
            [4.0, 0.1 + 27e-6],
            [5.0, 0.1 + 27e-6 + 1.0],
        ];
        let found = accumulated_step(&stair, 2e-5);
        assert!(
            found.is_some_and(|l| (l - 27e-6).abs() < 1e-12),
            "{found:?}"
        );
        // One short step, closed whole: nothing accumulates.
        let one = [[0.0, 0.0], [5.0, 0.0], [5.0, 1e-5], [9.0, 1e-5]];
        assert_eq!(accumulated_step(&one, 2e-5), None);
        // A kept step the line had is not an accumulated one.
        let kept = [[0.0, 0.0], [5.0, 0.0], [5.0, 3e-5], [9.0, 3e-5]];
        assert_eq!(accumulated_step(&kept, 2e-5), None);
    }

    #[test]
    fn the_shortest_inner_segment_within_the_tolerance_is_found() {
        // Inner segments 0.003 (the step at x = 5) and 2 (the middle leg) and 0.002 (the step at
        // x = 7); the end segments, 5 and 2 long, do not count.
        let line = [
            [0.0, 0.0],
            [5.0, 0.0],
            [5.0, 0.003],
            [7.0, 0.003],
            [7.0, 0.005],
            [9.0, 0.005],
        ];
        let found = inner_segment_within(&line, 0.0025);
        assert!(
            found.is_some_and(|l| (l - 0.002).abs() < 1e-15),
            "{found:?}"
        );
        assert_eq!(inner_segment_within(&line, 0.001), None);
        // A short end segment is not inner.
        let ends = [[0.0, 0.0], [0.001, 0.0], [0.001, 3.0], [0.002, 3.0]];
        assert_eq!(inner_segment_within(&ends, 0.01), None);
        assert_eq!(inner_segment_within(&[[0.0, 0.0], [1.0, 0.0]], 1.0), None);
    }

    #[test]
    fn a_short_end_segment_is_never_closed() {
        // The cut carries both end segments on, however short.
        let line = [[0.0, 0.0], [0.001, 0.0], [0.001, 3.0], [0.002, 3.0]];
        assert_eq!(
            close_short_segments(&line, 0.01),
            vec![[0.0, 0.0], [0.001, 0.0], [0.001, 3.0], [0.002, 3.0]]
        );
    }
}
