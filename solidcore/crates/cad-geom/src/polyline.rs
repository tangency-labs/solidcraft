//! Points along a polyline by length: the point a share of the way along it, and how far along
//! it the point nearest a given one lies (a drawing leader's end on an edge, #22195). Also the
//! stretches between its corners ([`smooth_runs`]). Points are [`Vec3`].

use cad_values::{Vec2, Vec3};

use crate::affine::distance_along;
use crate::det::DetMath;
use crate::vec_geom::{Vec2Geom, Vec3Geom};
use crate::vector::length_and_unit;

/// The polyline's pieces, each from one point to the next.
fn pieces(line: &[Vec3]) -> impl Iterator<Item = (Vec3, Vec3)> + '_ {
    line.iter().copied().zip(line.iter().skip(1).copied())
}

/// A polyline with the arc length of each of its points from the first, measured once to find
/// any number of points along it.
pub(crate) struct Measured<'a> {
    points: &'a [Vec3],
    /// How far along the polyline each point lies.
    marks: Vec<f64>,
}

impl<'a> Measured<'a> {
    pub(crate) fn new(points: &'a [Vec3]) -> Self {
        let mut walked = 0.0;
        let further = pieces(points).map(|(a, b)| {
            walked += (b - a).len();
            walked
        });
        let first = points.first().map(|_| 0.0);
        Self {
            marks: first.into_iter().chain(further).collect(),
            points,
        }
    }

    /// The length of the polyline: zero with fewer than two points.
    #[cfg(test)]
    pub(crate) fn length(&self) -> f64 {
        self.marks.last().copied().unwrap_or(0.0)
    }

    /// The point at the arc length `length` from the first point: an end beyond either of
    /// them. `None` without points.
    pub(crate) fn along(&self, length: f64) -> Option<Vec3> {
        // The first piece that ends no sooner, and from there the first that has length.
        let ends = self.marks.get(1..).unwrap_or_default();
        let reached = ends.partition_point(|end| *end < length);
        let rest = pieces(self.points).zip(&self.marks).skip(reached);
        for ((from, to), start) in rest {
            let long = (to - from).len();
            if long > 0.0 {
                let share = ((length - start) / long).max(0.0);
                return Some(from + (to - from) * share);
            }
        }
        self.points.last().copied()
    }
}

/// The stretches of `line` between its corners: where it turns by more than `turn` (radians) from
/// one piece to the next, one stretch ends and the next starts at that point. Points on top of the
/// one before them are left out, and so is a stretch of fewer than two points. A curve known only
/// as points is smooth between its corners, and a spline through all of them would round those off.
#[must_use]
pub fn smooth_runs(line: &[Vec3], turn: f64) -> Vec<Vec<Vec3>> {
    let least = turn.det_cos();
    let mut runs: Vec<Vec<Vec3>> = Vec::new();
    let mut run: Vec<Vec3> = Vec::new();
    let mut way: Option<Vec3> = None;
    for &p in line {
        let Some(&last) = run.last() else {
            run.push(p);
            continue;
        };
        let Some(next) = (p - last).normalized() else {
            continue;
        };
        if way.is_some_and(|way| way.dot(next) < least) {
            runs.push(std::mem::replace(&mut run, vec![last]));
        }
        run.push(p);
        way = Some(next);
    }
    if run.len() > 1 {
        runs.push(run);
    }
    runs
}

/// The distance from `p` to the segment from `a` to `b`.
#[must_use]
pub fn point_segment_distance(p: Vec2, a: Vec2, b: Vec2) -> f64 {
    let ab = b - a;
    let l2 = ab.len2();
    let t = if l2 > 0.0 {
        ((p - a).dot(ab) / l2).clamp(0.0, 1.0)
    } else {
        0.0
    };
    (p - (a + ab * t)).len()
}

/// 1 when `p` is on the left of the segment from `a` to `b` or in line with it, else -1.
#[must_use]
pub fn segment_side(p: Vec2, a: Vec2, b: Vec2) -> f64 {
    if (b - a).cross(p - a) >= 0.0 {
        1.0
    } else {
        -1.0
    }
}

fn is_finite(p: Vec3) -> bool {
    p.x.is_finite() && p.y.is_finite() && p.z.is_finite()
}

enum Segment {
    Zero,
    Finite(f64, Vec3),
    Overflow,
}

/// Segment length and unit direction, scaled so large finite segments do not overflow `l * l`.
fn segment_length_and_unit(a: Vec3, b: Vec3) -> Segment {
    let d = b - a;
    if !is_finite(d) {
        return Segment::Overflow;
    }
    match length_and_unit(d.into()) {
        Some((l, u)) if l.is_finite() => Segment::Finite(l, Vec3::from(u)),
        Some(_) => Segment::Overflow,
        None => Segment::Zero,
    }
}

fn total_length(line: &[Vec3]) -> Option<f64> {
    if !line.iter().all(|&p| is_finite(p)) {
        return None;
    }
    let mut total = 0.0;
    for (a, b) in pieces(line) {
        match segment_length_and_unit(a, b) {
            Segment::Finite(l, _) => total += l,
            Segment::Zero => {}
            Segment::Overflow => return None,
        }
    }
    (total > 0.0 && total.is_finite()).then_some(total)
}

fn scaled_dist(a: Vec3, b: Vec3) -> f64 {
    let d = b - a;
    if !is_finite(d) {
        return f64::INFINITY;
    }
    length_and_unit(d.into()).map_or(0.0, |(l, _)| l)
}

/// The point `t` of the way along polyline `line` (0 its first point, 1 its last), by length; `None`
/// for a line of no length, infinite length, or non-finite inputs.
#[must_use]
pub fn polyline_point_at(line: &[Vec3], t: f64) -> Option<Vec3> {
    if !t.is_finite() {
        return None;
    }
    let total = total_length(line)?;
    let goal = total * t.clamp(0.0, 1.0);
    let mut acc = 0.0;
    for (a, b) in pieces(line) {
        let Segment::Finite(l, _) = segment_length_and_unit(a, b) else {
            continue;
        };
        if acc + l >= goal {
            let frac = ((goal - acc) / l).clamp(0.0, 1.0);
            let p = a + (b - a) * frac;
            return is_finite(p).then_some(p);
        }
        acc += l;
    }
    line.last().copied()
}

/// The mean heading of `segments`, each from its first point to its second and counted once
/// whatever its length, as a unit vector: the way the guide rails run where they cross a loft
/// section (#40111). `None` when the segments have no heading between them.
#[must_use]
pub fn mean_heading(segments: impl IntoIterator<Item = (Vec3, Vec3)>) -> Option<Vec3> {
    segments
        .into_iter()
        .filter_map(|(a, b)| (b - a).normalized())
        .fold(Vec3::ZERO, |sum, d| sum + d)
        .normalized()
}

/// Where each of `rows` lies along the lines through their corresponding points, as a share of
/// the way from the first row (0) to the last (1): each row on from the one before by the mean
/// distance its points move, over the points both have (a step between rows with none counts
/// nothing). The spacing of a loft's sections by their vertices, or by their middles with one
/// point a row (#40111). `None` where the rows have no length between them or two of them sit
/// on top of each other (a step under 1e-9 of the whole).
#[must_use]
pub fn row_spacing(rows: &[Vec<Vec3>]) -> Option<Vec<f64>> {
    let mut along = vec![0.0];
    let mut total = 0.0;
    for (a, b) in rows.iter().zip(rows.iter().skip(1)) {
        let count = a.len().min(b.len()).max(1) as f64;
        total += a.iter().zip(b).map(|(p, q)| p.dist(*q)).sum::<f64>() / count;
        along.push(total);
    }
    let apart = |step: f64| step.partial_cmp(&(1e-9 * total)) == Some(std::cmp::Ordering::Greater);
    if total.partial_cmp(&1e-9) != Some(std::cmp::Ordering::Greater)
        || along
            .iter()
            .zip(along.iter().skip(1))
            .any(|(u, v)| !apart(v - u))
    {
        return None;
    }
    for u in &mut along {
        *u /= total;
    }
    Some(along)
}

/// Whether a path whose direction at a run of places is `directions` runs against `headings`
/// there anywhere: at some place the two point apart (a negative dot product). Places missing
/// either are passed over. A loft through sections spaced by their vertices that heads back
/// where its guide rails run on (#40111).
#[must_use]
pub fn runs_against(
    directions: impl IntoIterator<Item = Option<Vec3>>,
    headings: impl IntoIterator<Item = Option<Vec3>>,
) -> bool {
    directions
        .into_iter()
        .zip(headings)
        .any(|(d, h)| matches!((d, h), (Some(d), Some(h)) if d.dot(h) < 0.0))
}

/// Where a point `end` stops along a sampled path (`line`, with its direction `tangents` at each
/// sample), measured by length along the path: `(total, stop, reached)`. `total` is the path's
/// length; `reached` how far along it sample `i - 1` lies (0 for `i == 0`). `stop` is where `end`
/// lies when it is past sample `i - 1`'s plane (square to the path there) and short of sample
/// `i`'s, read linearly between the two; `None` otherwise. A guide rail that ends between two
/// stations says how far short of the path's end it stops (#33928).
#[must_use]
pub fn polyline_stop_between(
    line: &[Vec3],
    tangents: &[Vec3],
    i: usize,
    end: Vec3,
) -> (f64, Option<f64>, f64) {
    let mut run = Vec::with_capacity(line.len());
    let mut total = 0.0;
    for (k, p) in line.iter().enumerate() {
        if let Some(prev) = k.checked_sub(1).and_then(|j| line.get(j)) {
            total += prev.dist(*p);
        }
        run.push(total);
    }
    let reached = i
        .checked_sub(1)
        .and_then(|h| run.get(h))
        .copied()
        .unwrap_or(0.0);
    let stop = i.checked_sub(1).and_then(|h| {
        let along = |k: usize| Some((end - *line.get(k)?).dot(tangents.get(k)?.normalized()?));
        let (a, b) = (along(h)?, along(i)?);
        let (ra, rb) = (*run.get(h)?, *run.get(i)?);
        (a >= 0.0 && b < 0.0).then(|| ra + (rb - ra) * a / (a - b))
    });
    (total, stop, reached)
}

/// How far along polyline `line` its point nearest `at` lies, as a part of its length (0 to 1);
/// `None` when the polyline has no length, infinite length, or non-finite inputs. A drawing leader
/// picked on an edge keeps this fraction so it follows the edge when the model changes.
#[must_use]
pub fn polyline_fraction_at(line: &[Vec3], at: Vec3) -> Option<f64> {
    if !is_finite(at) {
        return None;
    }
    let total = total_length(line)?;
    let (mut acc, mut best) = (0.0, None::<(f64, f64)>);
    for (a, b) in pieces(line) {
        let Segment::Finite(l, u) = segment_length_and_unit(a, b) else {
            continue;
        };
        let d = b - a;
        // Project onto the unit direction before dividing by `l` so large finite segments do not
        // overflow `l * l`.
        let raw_s = distance_along(a.into(), u.into(), at.into()) / l;
        if raw_s.is_nan() {
            acc += l;
            continue;
        }
        let s = raw_s.clamp(0.0, 1.0);
        let gap = scaled_dist(a + d * s, at);
        let frac = (acc + s * l) / total;
        if gap.is_finite() && frac.is_finite() && best.is_none_or(|(g, _)| gap < g) {
            best = Some((gap, frac));
        }
        acc += l;
    }
    best.map(|(_, f)| f.clamp(0.0, 1.0))
}

/// Whether a rail that ends at `last` can level off to the end of a path after leaving it at `p`
/// (heading `t`). `ends` is the path's end point, its heading there and its heading at its start;
/// `left` is how much of the path lies past `p`, and `step` the spacing of its stations there.
/// The rail's end has to lie ahead of `p`, between the two planes through the path's end square
/// to its end and to its start (one plane on a straight path, so a rail stopping short of it is
/// refused) or short of the start's by at most a quarter of what it is short of the end's (a moved
/// copy of a path that starts leaning toward its bend, as a drawn one does by a hair), and closer to the end plane than to the path beside it; and the path left has to be
/// about as long as the rail's shortfall (`left <= 2 * short + step`), so a rail lost partway
/// along is not stretched over the rest. `None` when a heading has no direction; any NaN refuses.
pub fn rail_end_levels(
    last: Vec3,
    p: Vec3,
    t: Vec3,
    ends: (Vec3, Vec3, Vec3),
    left: f64,
    step: f64,
) -> Option<bool> {
    let (end, t_end, t_start) = ends;
    let (t_end, t_start) = (t_end.normalized()?, t_start.normalized()?);
    let d = end - last;
    let (short, back) = (d.dot(t_end), d.dot(t_start));
    let tol = 1e-9 * (1.0 + d.dot(d).sqrt() + left.abs());
    let leans = back <= 0.25 * short;
    let between = (short.min(back) <= tol || leans) && short.max(back) >= -tol;
    let near = rail_end_near(last, p, t, (end, t_end), left, step)?;
    Some(back.is_finite() && between && near)
}

/// The part of [`rail_end_levels`] that doesn't read the path's start: the rail's end lies ahead
/// of `p`, closer to the plane square to the path's end (`end`: the point and its heading) than to
/// the path beside it, and the path left is about as long as the rail's shortfall. A rail's start
/// is asked the same way with every heading turned round. `None` when the heading has no
/// direction; any NaN refuses.
pub fn rail_end_near(
    last: Vec3,
    p: Vec3,
    t: Vec3,
    end: (Vec3, Vec3),
    left: f64,
    step: f64,
) -> Option<bool> {
    let d = end.0 - last;
    let short = d.dot(end.1.normalized()?);
    let beside = d.dot(d) - short * short;
    let near = 3.0 * short * short <= beside;
    let ahead = (last - p).dot(t) >= 0.0;
    let fits = left <= 2.0 * short.abs() + step;
    let finite = [short, beside, left, step].iter().all(|v| v.is_finite());
    Some(finite && ahead && near && fits)
}

/// Whether `line`'s last point lies nearer to `at` than its first: the line runs toward `at`. `false`
/// for an empty line, for ends as far as each other, and for a NaN.
#[must_use]
pub fn ends_nearer(line: &[Vec3], at: Vec3) -> bool {
    match line {
        [first, .., last] => last.dist(at) < first.dist(at),
        _ => false,
    }
}

/// Whether a rail starts where its sweep's profile does, and whether it ends as it starts:
/// `(starts, ends)`. It starts there when its first point lies within `tol` of the plane through
/// the path's first point parallel to the profile's (of normal `normal`), whichever way the path
/// leaves the profile; it ends as it starts when it does, and its last point lies as far from the
/// path's last point, and the same way, as its first from the path's first, as a copy of the path
/// moved in the profile's plane does (#38330). `None` for an empty line or a normal of no length;
/// a NaN is `false`.
#[must_use]
pub fn rail_beside_path(
    rail: &[Vec3],
    path: &[Vec3],
    normal: Vec3,
    tol: f64,
) -> Option<(bool, bool)> {
    let start = *rail.first()? - *path.first()?;
    let end = *rail.last()? - *path.last()?;
    let starts = start.dot(normal.normalized()?).abs() <= tol;
    Some((starts, starts && end.dist(start) <= tol))
}

/// The first sample of a path (`line`, heading `tangents`) whose plane, square to the path there,
/// `at` does not lie past.
#[must_use]
pub fn first_plane_ahead(line: &[Vec3], tangents: &[Vec3], at: Vec3) -> Option<usize> {
    line.iter()
        .zip(tangents)
        .position(|(p, t)| (at - *p).dot(*t) <= 0.0)
}

/// Where the first `run.len()` samples of a path (`line`, heading `tangents`) take a rail that
/// starts past their planes: its first piece `head`, up to the plane of the sample `left` along
/// the path, shared out by length along the path (`run`, each sample's), each point brought
/// straight onto its sample's plane. `None` when a heading has no direction.
#[must_use]
pub fn rail_head_points(
    head: &[Vec3],
    line: &[Vec3],
    tangents: &[Vec3],
    run: &[f64],
    left: f64,
) -> Option<Vec<Vec3>> {
    let first = *head.first()?;
    run.iter()
        .zip(line.iter().zip(tangents))
        .map(|(at, (p, t))| {
            square_onto(polyline_point_at(head, at / left).unwrap_or(first), *p, *t)
        })
        .collect()
}

/// `q` moved along `t` onto the plane through `p` square to `t`; `None` when `t` has no direction.
#[must_use]
pub fn square_onto(q: Vec3, p: Vec3, t: Vec3) -> Option<Vec3> {
    let t = t.normalized()?;
    Some(q - t * (q - p).dot(t))
}

#[cfg(test)]
mod tests {
    use super::{
        Measured, ends_nearer, point_segment_distance, polyline_fraction_at, polyline_point_at,
        segment_side, smooth_runs,
    };
    use crate::Aabb2;
    use crate::det::DetMath;
    use crate::vec_geom::Vec3Geom;
    use cad_values::{Vec2, Vec3};

    #[test]
    fn a_line_that_runs_toward_a_point_ends_nearer_to_it() {
        let p = |x: f64| Vec3::new(x, 1.0, 0.0);
        assert!(ends_nearer(&[p(9.0), p(20.0), p(2.0)], p(0.0)));
        assert!(!ends_nearer(&[p(2.0), p(20.0), p(9.0)], p(0.0)));
        assert!(!ends_nearer(&[p(2.0), p(-2.0)], p(0.0)));
        assert!(!ends_nearer(&[p(9.0), p(f64::NAN)], p(0.0)));
        assert!(!ends_nearer(&[p(9.0)], p(0.0)) && !ends_nearer(&[], p(0.0)));
    }

    /// #38663: how far a point is from a segment and on which side of it, and the distance to a
    /// box that tells a run of segments is farther off.
    #[test]
    fn a_point_beside_a_segment_has_a_distance_and_a_side() {
        let (a, b) = (Vec2::new(0.0, 0.0), Vec2::new(10.0, 0.0));
        for (p, distance, side) in [
            (Vec2::new(4.0, 3.0), 3.0, 1.0),
            (Vec2::new(4.0, -3.0), 3.0, -1.0),
            (Vec2::new(13.0, 4.0), 5.0, 1.0),
            (Vec2::new(-3.0, -4.0), 5.0, -1.0),
            (Vec2::new(12.0, 0.0), 2.0, 1.0),
        ] {
            assert!((point_segment_distance(p, a, b) - distance).abs() < 1e-12);
            assert!((segment_side(p, a, b) - side).abs() < 1e-12);
            let mut bounds = Aabb2::EMPTY;
            assert_eq!(bounds.distance2_to(p), f64::INFINITY);
            bounds.add(a);
            bounds.add(b);
            assert!((bounds.distance2_to(p) - distance * distance).abs() < 1e-12);
        }
        assert!((point_segment_distance(Vec2::new(3.0, 4.0), a, a) - 5.0).abs() < 1e-12);
    }

    #[test]
    fn a_point_along_a_measured_polyline_is_found_by_its_arc_length() {
        // 3 along X, a piece without length, and 4 along Y.
        let points = [
            Vec3::ZERO,
            Vec3::new(3.0, 0.0, 0.0),
            Vec3::new(3.0, 0.0, 0.0),
            Vec3::new(3.0, 4.0, 0.0),
        ];
        let measured = Measured::new(&points);
        assert_eq!(measured.length(), 7.0);
        let at = |length: f64| measured.along(length).unwrap();
        assert_eq!(at(0.0), Vec3::ZERO);
        assert_eq!(at(1.5), Vec3::new(1.5, 0.0, 0.0));
        assert_eq!(at(3.0), Vec3::new(3.0, 0.0, 0.0));
        assert_eq!(at(5.0), Vec3::new(3.0, 2.0, 0.0));
        assert_eq!(at(7.0), Vec3::new(3.0, 4.0, 0.0));
        // Beyond either end it is that end.
        assert_eq!(at(-1.0), Vec3::ZERO);
        assert_eq!(at(9.0), Vec3::new(3.0, 4.0, 0.0));
        assert_eq!(Measured::new(&points[..1]).along(1.0), Some(Vec3::ZERO));
        assert_eq!(Measured::new(&points[..1]).length(), 0.0);
        assert_eq!(Measured::new(&[]).along(0.0), None);
        // A piece without length at the start is passed over.
        let stalled = [Vec3::ZERO, Vec3::ZERO, Vec3::new(2.0, 0.0, 0.0)];
        let measured = Measured::new(&stalled);
        assert_eq!(measured.along(0.0), Some(Vec3::ZERO));
        assert_eq!(measured.along(1.0), Some(Vec3::new(1.0, 0.0, 0.0)));
        // The point a share of the way along is the one at that share of its length.
        let share = polyline_point_at(&points, 5.0 / 7.0).unwrap();
        assert!(share.dist(Vec3::new(3.0, 2.0, 0.0)) < 1e-12, "{share:?}");
    }

    /// #40200: a polyline of samples along an arc is one stretch, and one that turns a square
    /// corner is two that meet there. A point given twice is no corner, and points in one place are
    /// no stretch.
    #[test]
    fn a_polyline_breaks_at_its_corners_only() {
        let arc: Vec<Vec3> = (0..=18)
            .map(|i| {
                let t = f64::from(i) * 5.0_f64.to_radians();
                Vec3::new(10.0 * t.det_cos(), 10.0 * t.det_sin(), 0.0)
            })
            .collect();
        let turn = 30.0_f64.to_radians();
        assert_eq!(smooth_runs(&arc, turn), std::slice::from_ref(&arc));
        let corner = arc.last().copied().unwrap();
        let end = corner + Vec3::Z * 5.0;
        let mut bent = arc.clone();
        bent.extend([corner, end]);
        assert_eq!(smooth_runs(&bent, turn), [arc, vec![corner, end]]);
        assert!(smooth_runs(&[end, end], turn).is_empty());
    }

    /// A drawing leader on an edge's polyline (#22195): the fraction of its length nearest a
    /// picked point, and the point a fraction along it, are each other's inverse and measure by
    /// length.
    #[test]
    fn polyline_fraction_and_point_measure_by_length() {
        let line = [
            Vec3::new(0.0, 0.0, 0.0),
            Vec3::new(10.0, 0.0, 0.0),
            Vec3::new(10.0, 30.0, 0.0),
        ];
        let f = polyline_fraction_at(&line, Vec3::new(12.0, 10.0, 5.0)).unwrap();
        assert!((f - 0.5).abs() < 1e-12, "{f}");
        let p = polyline_point_at(&line, f).unwrap();
        assert!(p.dist(Vec3::new(10.0, 10.0, 0.0)) < 1e-12, "{p:?}");
        assert_eq!(
            polyline_fraction_at(&line, Vec3::new(-5.0, 1.0, 0.0)),
            Some(0.0)
        );
        assert_eq!(polyline_point_at(&line, 2.0), Some(line[2]));
        let still = [Vec3::new(1.0, 1.0, 1.0); 2];
        assert_eq!(polyline_fraction_at(&still, Vec3::new(0.0, 0.0, 0.0)), None);
        assert_eq!(polyline_point_at(&still, 0.5), None);
        assert_eq!(polyline_point_at(&line, f64::NAN), None);
    }

    /// #40111: segments of different lengths each count once toward the heading; ones that
    /// cancel, or none, have no heading.
    #[test]
    fn segments_head_the_mean_of_their_ways() {
        let o = Vec3::new(1.0, 2.0, 3.0);
        let heading = super::mean_heading([
            (o, o + Vec3::new(0.1, 0.0, 0.0)),
            (o, o + Vec3::new(0.0, 30.0, 0.0)),
            (o, o),
        ])
        .unwrap();
        let half = 0.5_f64.sqrt();
        assert!(
            heading.dist(Vec3::new(half, half, 0.0)) < 1e-12,
            "{heading:?}"
        );
        let x = Vec3::new(2.0, 0.0, 0.0);
        assert_eq!(super::mean_heading([(o, o + x), (o + x, o)]), None);
        assert_eq!(super::mean_heading([]), None);
    }

    /// #40111: rows lie along the loft by the mean distance their points move, a row of one
    /// point by its own; rows on top of each other, or of no length, have no spacing.
    #[test]
    fn rows_are_spaced_by_the_mean_move_of_their_points() {
        let p = |x: f64, y: f64| Vec3::new(x, y, 0.0);
        let rows = [
            vec![p(0.0, 0.0), p(0.0, 4.0)],
            vec![p(1.0, 0.0), p(3.0, 4.0)],
            vec![p(1.0, 6.0)],
        ];
        let along = super::row_spacing(&rows).unwrap();
        let expected = [0.0, 2.0 / 8.0, 1.0];
        assert!(
            along
                .iter()
                .zip(expected)
                .all(|(a, e)| (a - e).abs() < 1e-12),
            "{along:?}"
        );
        let middles = [vec![p(0.0, 0.0)], vec![p(3.0, 4.0)], vec![p(3.0, 9.0)]];
        let along = super::row_spacing(&middles).unwrap();
        assert!((along[1] - 0.5).abs() < 1e-12, "{along:?}");
        assert_eq!(
            super::row_spacing(&[vec![p(1.0, 0.0)], vec![p(1.0, 0.0)], vec![p(2.0, 0.0)]]),
            None
        );
        assert_eq!(super::row_spacing(&[vec![p(1.0, 0.0)]]), None);
    }

    /// #40111: a path runs against the headings where it points away from one; at right
    /// angles, or where a place lacks either, it does not.
    #[test]
    fn a_path_runs_against_headings_it_points_away_from() {
        let (x, y) = (Vec3::new(1.0, 0.0, 0.0), Vec3::new(0.0, 1.0, 0.0));
        let back = Vec3::new(-1.0, 0.2, 0.0);
        assert!(super::runs_against(
            [Some(x), Some(back)],
            [Some(x), Some(x)]
        ));
        assert!(!super::runs_against([Some(x), Some(y)], [Some(x), Some(x)]));
        assert!(!super::runs_against([None, Some(back)], [Some(x), None]));
    }

    #[test]
    fn polyline_rejects_non_finite_queries_or_total_and_handles_large_segments() {
        let unit = [Vec3::ZERO, Vec3::new(10.0, 0.0, 0.0)];
        // NaN or infinite query point must return None, never Some(NaN).
        assert_eq!(
            polyline_fraction_at(&unit, Vec3::new(f64::NAN, 0.0, 0.0)),
            None
        );
        assert_eq!(
            polyline_fraction_at(&unit, Vec3::new(f64::INFINITY, 0.0, 0.0)),
            None
        );

        // Large finite segment (> 1.34e154) must not overflow l * l into Some(NaN).
        let huge_seg = [Vec3::ZERO, Vec3::new(1e200, 0.0, 0.0)];
        let f = polyline_fraction_at(&huge_seg, Vec3::new(0.5e200, 0.0, 0.0)).unwrap();
        assert!((f - 0.5).abs() < 1e-12, "{f}");
        let p = polyline_point_at(&huge_seg, 0.5).unwrap();
        assert!(
            (p.x - 0.5e200).abs() <= 1e188 && p.y == 0.0 && p.z == 0.0,
            "{p:?}"
        );

        // Infinite total length must be rejected by both functions instead of returning
        // Some(line.last()) or Some(NaN).
        let inf_line = [
            Vec3::ZERO,
            Vec3::new(f64::MAX, 0.0, 0.0),
            Vec3::new(f64::MAX, f64::MAX, 0.0),
        ];
        assert_eq!(polyline_point_at(&inf_line, 0.0), None);
        assert_eq!(polyline_point_at(&inf_line, 0.5), None);
        assert_eq!(polyline_fraction_at(&inf_line, Vec3::ZERO), None);
    }

    /// #33928: a point between two samples' planes is read linearly between them; one before
    /// the first plane, or past the last, has no stop.
    #[test]
    fn a_point_between_two_stations_stops_between_them() {
        let line: Vec<Vec3> = (0..=10)
            .map(|k| Vec3::new(f64::from(k) * 10.0, 0.0, 0.0))
            .collect();
        let tangents = vec![Vec3::new(1.0, 0.0, 0.0); line.len()];
        let (total, stop, reached) =
            super::polyline_stop_between(&line, &tangents, 10, Vec3::new(99.9, 5.0, 0.0));
        assert!((total - 100.0).abs() < 1e-12 && (reached - 90.0).abs() < 1e-12);
        assert!(stop.is_some_and(|s| (s - 99.9).abs() < 1e-9), "{stop:?}");
        assert_eq!(
            super::polyline_stop_between(&line, &tangents, 10, Vec3::new(85.0, 0.0, 0.0)).1,
            None
        );
        assert_eq!(
            super::polyline_stop_between(&line, &tangents, 0, Vec3::new(5.0, 0.0, 0.0)),
            (100.0, None, 0.0)
        );
    }
}

#[cfg(test)]
mod rail_end_tests {
    use super::{first_plane_ahead, rail_beside_path, rail_end_levels, rail_head_points};
    use crate::det::DetMath;
    use crate::vec_geom::Vec3Geom;
    use cad_values::Vec3;

    /// A guide rail beside a path (#34925): on a straight path a rail stopping short of the end
    /// is refused (the two end planes are one), while a moved copy of a bending path, ending
    /// between the plane square to the path's end and the one square to its start, levels off;
    /// not when the path left is far longer than the rail's shortfall, nor on a NaN.
    #[test]
    fn rail_end_levels_between_the_end_planes() {
        let (x, z) = (Vec3::new(1.0, 0.0, 0.0), Vec3::new(0.0, 0.0, 1.0));
        let (o, end) = (Vec3::new(0.0, 0.0, 0.0), Vec3::new(10.0, 0.0, 0.0));
        let straight = (end, x, x);
        assert_eq!(
            rail_end_levels(Vec3::new(9.5, 5.0, 0.0), o, x, straight, 1.0, 1.0),
            Some(false)
        );
        assert_eq!(
            rail_end_levels(Vec3::new(10.0, 5.0, 0.0), o, x, straight, 1.0, 1.0),
            Some(true)
        );
        // A path bending from +z to +x, ending at `end`: a rail end 2 behind it along z lies
        // between the plane x = 10 and the plane z = 0; one at (9, 0, -2) is short of both.
        let bent = (end, x, z);
        let last = Vec3::new(10.0, 0.0, -2.0);
        let p = Vec3::new(9.0, 0.0, -3.0);
        assert_eq!(rail_end_levels(last, p, x, bent, 1.0, 1.0), Some(true));
        assert_eq!(
            rail_end_levels(Vec3::new(9.0, 0.0, -2.0), p, x, bent, 1.0, 1.0),
            Some(false)
        );
        assert_eq!(rail_end_levels(last, p, x, bent, 30.0, 1.0), Some(false));
        assert_eq!(
            rail_end_levels(last, Vec3::new(11.0, 0.0, -3.0), x, bent, 1.0, 1.0),
            Some(false)
        );
        assert_eq!(
            rail_end_levels(last, p, x, bent, f64::NAN, 1.0),
            Some(false)
        );
        assert_eq!(rail_end_levels(last, p, x, (end, o, z), 1.0, 1.0), None);
        // A path that starts leaning toward its bend: a copy moved 10 along -x from a path that
        // turns from `lean` to 23 deg off +z ends 10 sin(lean) short of the start's plane, and
        // still levels off. One leaning most of the way there is nearly straight, and refused.
        let heading = |deg: f64| {
            let (sin, cos) = deg.to_radians().det_sin_cos();
            Vec3::new(sin, 0.0, cos)
        };
        for (lean, levels) in [(1e-6, true), (0.001, true), (3.0, true), (15.0, false)] {
            let ends = (end, heading(23.0), heading(lean));
            let p = Vec3::new(9.0, 0.0, -3.0);
            assert_eq!(
                rail_end_levels(o, p, z, ends, 1.0, 1.0),
                Some(levels),
                "{lean}"
            );
        }
    }

    /// A rail beside a path (#38330): one starting in the profile's plane starts with the path
    /// whichever way the path leaves it, one starting farther along does not, and only a moved
    /// copy ends as it starts. Its head is shared out over the samples it starts past, each point
    /// square to the path there.
    #[test]
    fn a_rail_starts_in_the_profiles_plane() {
        let z = Vec3::new(0.0, 0.0, 1.0);
        let path = [Vec3::new(0.0, 0.0, 0.0), Vec3::new(-3.0, 0.0, 40.0)];
        let moved = |dx: f64, dz: f64| path.map(|p| p + Vec3::new(dx, 0.0, dz));
        let ask = |rail: &[Vec3]| rail_beside_path(rail, &path, z, 1e-3);
        assert_eq!(ask(&moved(-10.0, 0.0)), Some((true, true)));
        assert_eq!(ask(&moved(-10.0, 0.01)), Some((false, false)));
        let [a, b] = moved(-10.0, 0.0);
        assert_eq!(
            ask(&[a, b - Vec3::new(0.0, 0.0, 0.01)]),
            Some((true, false))
        );
        assert_eq!(
            ask(&[Vec3::new(f64::NAN, 0.0, 0.0), b]),
            Some((false, false))
        );
        assert_eq!(ask(&[]), None);
        assert_eq!(rail_beside_path(&path, &path, path[0], 1e-3), None);

        // Samples along +x at 0, 1, 2 and 3: a rail starting at x = 1.5 is past two planes, and
        // its first piece, 1.5 long up to the plane x = 3, is shared out at x = 0, 1 and 2.
        let x = Vec3::new(1.0, 0.0, 0.0);
        let line: Vec<Vec3> = (0..4).map(|k| x * f64::from(k)).collect();
        let first = Vec3::new(1.5, 5.0, 0.0);
        assert_eq!(first_plane_ahead(&line, &[x; 4], first), Some(2));
        assert_eq!(first_plane_ahead(&line, &[x; 4], first * 9.0), None);
        let head = [first, Vec3::new(3.0, 8.0, 0.0)];
        let got = rail_head_points(&head, &line, &[x; 4], &[0.0, 1.0, 2.0], 3.0).unwrap();
        for (q, want) in got.iter().zip([(0.0, 5.0), (1.0, 6.0), (2.0, 7.0)]) {
            assert!(
                q.dist(Vec3::new(want.0, want.1, 0.0)) < 1e-12,
                "{q:?} {want:?}"
            );
        }
        assert_eq!(got.len(), 3);
    }
}
