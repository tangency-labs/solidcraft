//! Not upstream (solidcraft#42337): the least distance of two curves over their intervals, with
//! how far it is proved.
//!
//! `GlobalCurveSolve(SM_SO_MINIMIZE)` starts Newton from two guesses in each pair of leaf spans
//! and drops the pair when neither converges, so a flat minimum could be missed and a farther
//! point answered (50.934968 mm for 50.677175 mm between a conic and an ellipse). [`improve`]
//! starts from that answer and searches the curves' Bezier pieces, best bound first:
//!
//! - A piece lies within `h` of its chord, `h` the farthest control point's distance from it (the
//!   points within `h` of a segment are a convex set, and with positive weights the piece lies in
//!   its control points' hull). So two pieces are at least their chords' distance less both `h`
//!   apart.
//! - They are also at least as far apart as their control points along any one direction; taken
//!   along the chords' gap, this is exact at once for the two rims of a prism.
//! - Every distance compared with is one of two real points. The pair of pieces with the least
//!   bound is split (its wider piece halved) until no bound is below the best real distance.
//!
//! Two circles on one axis stay the same distance apart over a whole stretch, where such bounds
//! close slowest; the difference of their radii is a bound for them all.
//!
//! | Rust                       | Upstream |
//! |----------------------------|----------|
//! | [`improve`]                | none     |
//! | everything private         | none     |
//!
//! Deviations: not a port. The search stops at [`MAX_SPLITS`]; the pair is then left unproved and
//! [`SolutionArray::least_unproved`] says how low the true distance could be. It never refuses.
//! The bounds are computed in rounded arithmetic, some ulps of the coordinates, far below
//! [`PROVED_WITHIN`] for coordinates up to 1e8.

use std::cmp::Ordering;
use std::collections::BinaryHeap;

use crate::curve::curve::p2::{Curve, CurveKind};
use crate::curve::curve_cache::create_bezier_segment_block;
use crate::error::Result;
use crate::geom::extent1d::Extent1d;
use crate::geom::solution_array::{Solution, SolutionArray, SolutionObject, SolutionType};
use crate::geom::vector3d::{Point3, Vec3};
use crate::kernel::Kernel;
use crate::math::{max2, min2, EFF_ZERO};
use crate::nurbs::math::{NOW, NOZ};

const OP: &str = "curve::curve::closest_pair::improve";

/// A distance is proved when no pair of points can be nearer by more than this. An answer that is
/// this near the least one stands as it was found.
pub(crate) const PROVED_WITHIN: f64 = 1.0e-6;

/// The bound a search aims for, so that a better pair it finds is at the minimum and not merely
/// within [`PROVED_WITHIN`] of it.
const AIM: f64 = 1.0e-9;

/// The most piece pairs split. The random, nearly parallel and lopsided pairs measured for #42337
/// took at most a few hundred; only curves at one distance all along take this many (about 1.5 ms),
/// and are then proved to within 0.0004 mm on the walls of shelled splines, ellipses and conics.
const MAX_SPLITS: usize = 5000;

/// Splits between two looks at the kernel's cancel token.
const CANCEL_POLL: usize = 1024;

/// A piece of a curve: one Bezier segment, or a run of them.
struct Piece {
    /// The control points of the segment (or of every segment of the run), and their weights.
    points: Vec<(Point3, f64)>,
    /// Its parameters on the curve.
    range: [f64; 2],
    start: Point3,
    end: Point3,
    /// How far the control points lie from the chord at most.
    height: f64,
    /// Whether it is a run, of its two halves.
    run: bool,
    halves: Option<[usize; 2]>,
}

impl Piece {
    /// `None` without control points or for one that is not finite.
    fn new(points: Vec<(Point3, f64)>, range: [f64; 2], run: bool) -> Option<Self> {
        let (start, end) = (points.first()?.0, points.last()?.0);
        let mut height = 0.0;
        for &(p, w) in &points {
            if !(p.x.is_finite() && p.y.is_finite() && p.z.is_finite() && w.is_finite() && w > 0.0)
            {
                return None;
            }
            height = max2(height, p.distance(on_chord(p, start, end).1));
        }
        Some(Self {
            points,
            range,
            start,
            end,
            height,
            run,
            halves: None,
        })
    }

    /// The segment's two halves, by de Casteljau's steps at its middle.
    fn halved(&self) -> Option<[Self; 2]> {
        let mut row = self.points.clone();
        let mut left = Vec::new();
        let mut right = Vec::new();
        loop {
            left.push(*row.first()?);
            right.push(*row.last()?);
            if row.len() < 2 {
                break;
            }
            row = row
                .iter()
                .zip(row.iter().skip(1))
                .map(|(a, b)| between(*a, *b, 0.5))
                .collect();
        }
        right.reverse();
        let [lo, hi] = self.range;
        let mid = 0.5 * (lo + hi);
        Some([
            Self::new(left, [lo, mid], false)?,
            Self::new(right, [mid, hi], false)?,
        ])
    }

    /// A point of the piece near `t` of its chord, with its parameter on the curve.
    fn at(&self, t: f64) -> (Point3, f64) {
        let [lo, hi] = self.range;
        if self.run || t <= 0.0 || t >= 1.0 {
            return if t < 0.5 {
                (self.start, lo)
            } else {
                (self.end, hi)
            };
        }
        let mut row = self.points.clone();
        let mut last = row.len();
        while last > 1 {
            for i in 1..last {
                if let (Some(&a), Some(&b)) = (row.get(i - 1), row.get(i)) {
                    if let Some(slot) = row.get_mut(i - 1) {
                        *slot = between(a, b, t);
                    }
                }
            }
            last -= 1;
        }
        (row.first().map_or(self.start, |p| p.0), lo + (hi - lo) * t)
    }
}

/// The weighted point `t` of the way from `a` to `b` in homogeneous coordinates.
fn between(a: (Point3, f64), b: (Point3, f64), t: f64) -> (Point3, f64) {
    let (wa, wb) = ((1.0 - t) * a.1, t * b.1);
    let w = wa + wb;
    ((a.0 * wa + b.0 * wb) / w, w)
}

/// Where on the segment from `a` to `b` it comes nearest `p`: the share of its length and the point.
fn on_chord(p: Point3, a: Point3, b: Point3) -> (f64, Point3) {
    let d = b - a;
    let l = d.dot(d);
    let t = if l > 0.0 {
        ((p - a).dot(d) / l).clamp(0.0, 1.0)
    } else {
        0.0
    };
    (t, a + d * t)
}

/// Where two chords come nearest: their distance and each one's share and point.
struct Chords {
    distance: f64,
    shares: [f64; 2],
    points: [Point3; 2],
}

/// The nearest points of the chords of `x` and `y`. The least of the four ends' distances and, where
/// it lies inside both, of the lines' common perpendicular: so a rounded perpendicular of nearly
/// parallel chords never gives a distance above the ends'.
fn chords(x: &Piece, y: &Piece) -> Chords {
    let of_ends = |p: Point3, first: bool, share: f64| {
        let (a, b) = if first {
            (y.start, y.end)
        } else {
            (x.start, x.end)
        };
        let (t, q) = on_chord(p, a, b);
        let (shares, points) = if first {
            ([share, t], [p, q])
        } else {
            ([t, share], [q, p])
        };
        Chords {
            distance: p.distance(q),
            shares,
            points,
        }
    };
    let mut best = of_ends(x.start, true, 0.0);
    for other in [
        of_ends(x.end, true, 1.0),
        of_ends(y.start, false, 0.0),
        of_ends(y.end, false, 1.0),
    ] {
        if other.distance < best.distance {
            best = other;
        }
    }
    let (d1, d2, r) = (x.end - x.start, y.end - y.start, x.start - y.start);
    let (a, e, b, c, f) = (d1.dot(d1), d2.dot(d2), d1.dot(d2), d1.dot(r), d2.dot(r));
    let det = a * e - b * b;
    if det > 0.0 {
        let (s, t) = ((b * f - c * e) / det, (a * f - b * c) / det);
        if (0.0..=1.0).contains(&s) && (0.0..=1.0).contains(&t) {
            let points = [x.start + d1 * s, y.start + d2 * t];
            let distance = points[0].distance(points[1]);
            if distance < best.distance {
                best = Chords {
                    distance,
                    shares: [s, t],
                    points,
                };
            }
        }
    }
    best
}

/// Two pieces and the least distance they can have. The first out of the heap has the least bound,
/// the earliest one among equals, so the search runs the same each time.
struct Pair {
    bound: f64,
    order: usize,
    pieces: [usize; 2],
}

impl PartialEq for Pair {
    fn eq(&self, other: &Self) -> bool {
        self.cmp(other) == Ordering::Equal
    }
}
impl Eq for Pair {}
impl PartialOrd for Pair {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}
impl Ord for Pair {
    fn cmp(&self, other: &Self) -> Ordering {
        other
            .bound
            .total_cmp(&self.bound)
            .then(other.order.cmp(&self.order))
    }
}

/// The best real pair of points so far: its distance and, once the search has found one itself, its
/// parameters.
struct Best {
    distance: f64,
    parameters: Option<[f64; 2]>,
}

/// The pieces of `curve` over `interval`, added to `pieces` as a balanced tree of runs: its root.
/// `None` for a curve with no Bezier form, a weight that is not positive, or an interval that
/// reaches past the pieces.
fn pieces_of(
    k: &Kernel,
    curve: &Curve,
    interval: &Extent1d,
    pieces: &mut Vec<Piece>,
) -> Result<Option<usize>> {
    let nurb = match curve.kind() {
        CurveKind::BSpline(b) => b.gw_nurb(),
        CurveKind::Ellipse(e) => e.base().gw_nurb(),
        CurveKind::Line(l) => l.base().gw_nurb(),
        CurveKind::Hyperbola(h) => h.base().gw_nurb(),
        CurveKind::Parabola(p) => p.base().gw_nurb(),
        CurveKind::Hermite(_)
        | CurveKind::Conic(_)
        | CurveKind::Projected(_)
        | CurveKind::Iso(_)
        | CurveKind::Offset(_)
        | CurveKind::CrvInVolume(_)
        | CurveKind::CrvOnSurf(_)
        | CurveKind::TangentField(_)
        | CurveKind::Composite(_) => None,
    };
    let Some(nurb) = nurb else {
        return Ok(None);
    };
    let (from, to) = (interval.min(), interval.max());
    let slack = EFF_ZERO * max2(1.0, max2(from.abs(), to.abs()));
    let mut row = Vec::new();
    let mut reached = from;
    for segment in create_bezier_segment_block(k, Some(nurb), curve)? {
        let (Some(&lo), Some(&hi)) = (segment.knots().first(), segment.knots().last()) else {
            return Ok(None);
        };
        if hi <= from || lo >= to || hi <= lo {
            continue;
        }
        if lo > reached + slack {
            return Ok(None);
        }
        reached = hi;
        let mut points = Vec::new();
        for c in segment.cpts() {
            let w = if c.w == NOW { 1.0 } else { c.w };
            if w.is_nan() || w <= 0.0 {
                return Ok(None);
            }
            let z = if c.z == NOZ { 0.0 } else { c.z };
            points.push((Vec3::new(c.x, c.y, z) / w, w));
        }
        for (cut, keep_end) in [(from, true), (to, false)] {
            let range = if keep_end {
                [lo, hi]
            } else {
                [max2(lo, from), hi]
            };
            if cut > range[0] && cut < range[1] {
                points = cut_at(points, (cut - range[0]) / (range[1] - range[0]), keep_end);
            }
        }
        let Some(piece) = Piece::new(points, [max2(lo, from), min2(hi, to)], false) else {
            return Ok(None);
        };
        pieces.push(piece);
        row.push(pieces.len() - 1);
    }
    if reached < to - slack {
        return Ok(None);
    }
    while row.len() > 1 {
        let mut above = Vec::new();
        for pair in row.chunks(2) {
            let run = match *pair {
                [left, right] => match (pieces.get(left), pieces.get(right)) {
                    (Some(l), Some(r)) => {
                        let points = l.points.iter().chain(&r.points).copied().collect();
                        let run = Piece::new(points, [l.range[0], r.range[1]], true);
                        run.map(|run| Piece {
                            halves: Some([left, right]),
                            ..run
                        })
                    }
                    _ => None,
                },
                [single] => {
                    above.push(single);
                    continue;
                }
                _ => None,
            };
            let Some(run) = run else {
                return Ok(None);
            };
            pieces.push(run);
            above.push(pieces.len() - 1);
        }
        row = above;
    }
    Ok(row.first().copied())
}

/// The control points of the part of a segment after its parameter `t` in `(0, 1)`
/// (`keep_end`), or before it.
fn cut_at(points: Vec<(Point3, f64)>, t: f64, keep_end: bool) -> Vec<(Point3, f64)> {
    let mut row = points;
    let mut kept = Vec::new();
    while let (Some(&first), Some(&last)) = (row.first(), row.last()) {
        kept.push(if keep_end { last } else { first });
        row = row
            .iter()
            .zip(row.iter().skip(1))
            .map(|(a, b)| between(*a, *b, t))
            .collect();
    }
    if keep_end {
        kept.reverse();
    }
    kept
}

/// A distance no two points of two circles (or arcs) about one axis are nearer than: their planes'
/// distance and the difference of their radii. How far the second one's centre and axis are off the
/// first one's axis is taken off. 0, which bounds nothing, for other curves.
fn coaxial_bound(a: &Curve, b: &Curve) -> f64 {
    let (CurveKind::Ellipse(a), CurveKind::Ellipse(b)) = (a.kind(), b.kind()) else {
        return 0.0;
    };
    if !(a.is_circle() && b.is_circle()) {
        return 0.0;
    }
    let (ra, rb) = (a.radius(), b.radius());
    let (axis, other) = (a.position().z_axis(), b.position().z_axis());
    let apart = b.position().origin() - a.position().origin();
    let along = apart.dot(axis);
    let off = (apart - axis * along).length() + rb * axis.cross(other).length();
    let bound = Vec3::new(along, ra - rb, 0.0).length() - off;
    if off <= PROVED_WITHIN && bound > 0.0 {
        bound
    } else {
        0.0
    }
}

/// Looks at one pair of pieces: its bound, and the real points near their chords' nearest ones.
fn look(x: &Piece, y: &Piece, best: &mut Best) -> f64 {
    let near = chords(x, y);
    let mut bound = near.distance - x.height - y.height;
    if near.distance > 0.0 {
        let gap = (near.points[1] - near.points[0]) / near.distance;
        let reach = x
            .points
            .iter()
            .fold(f64::NEG_INFINITY, |m, p| max2(m, p.0.dot(gap)));
        let start = y
            .points
            .iter()
            .fold(f64::INFINITY, |m, p| min2(m, p.0.dot(gap)));
        bound = max2(bound, start - reach);
    }
    if bound < best.distance {
        let ((p, s), (q, t)) = (x.at(near.shares[0]), y.at(near.shares[1]));
        let distance = p.distance(q);
        if distance < best.distance {
            *best = Best {
                distance,
                parameters: Some([s, t]),
            };
        }
    }
    bound
}

/// Searches the pieces under `roots` for a nearer pair than `best`: a distance no pair of points is
/// below, `AIM` off the best one at most unless [`MAX_SPLITS`] stopped it.
fn search(
    k: &Kernel,
    pieces: &mut Vec<Piece>,
    roots: [usize; 2],
    floor: f64,
    best: &mut Best,
) -> Result<f64> {
    let mut heap = BinaryHeap::new();
    let mut order = 0;
    let mut splits = 0;
    if let (Some(x), Some(y)) = (pieces.get(roots[0]), pieces.get(roots[1])) {
        let bound = max2(look(x, y, best), floor);
        heap.push(Pair {
            bound,
            order,
            pieces: roots,
        });
    }
    while let Some(pair) = heap.pop() {
        if pair.bound >= best.distance - AIM || splits >= MAX_SPLITS {
            return Ok(pair.bound);
        }
        if splits & (CANCEL_POLL - 1) == 0 {
            k.check_real_cancelled(OP)?;
        }
        splits += 1;
        let [i, j] = pair.pieces;
        let (Some(x), Some(y)) = (pieces.get(i), pieces.get(j)) else {
            return Ok(pair.bound);
        };
        // the piece farther off its chord, whose halving raises the bound most; between two
        // straight ones the longer
        let first = if max2(x.height, y.height) > 0.25 * AIM {
            x.height >= y.height
        } else {
            x.start.distance(x.end) >= y.start.distance(y.end)
        };
        let (split, kept) = if first { (i, j) } else { (j, i) };
        let Some(piece) = pieces.get(split) else {
            return Ok(pair.bound);
        };
        let halves = if let Some(halves) = piece.halves {
            halves
        } else {
            // (a half that does not compute leaves the bound where it is)
            let Some([left, right]) = piece.halved() else {
                return Ok(pair.bound);
            };
            pieces.push(left);
            pieces.push(right);
            let halves = [pieces.len() - 2, pieces.len() - 1];
            if let Some(piece) = pieces.get_mut(split) {
                piece.halves = Some(halves);
            }
            halves
        };
        for half in halves {
            let next = if first { [half, kept] } else { [kept, half] };
            let (Some(x), Some(y)) = (pieces.get(next[0]), pieces.get(next[1])) else {
                return Ok(pair.bound);
            };
            let bound = max2(look(x, y, best), pair.bound);
            if bound < best.distance - AIM {
                order += 1;
                heap.push(Pair {
                    bound,
                    order,
                    pieces: next,
                });
            }
        }
    }
    Ok(best.distance)
}

/// Makes the answer `sols` of a minimum-distance solve of `curves` over `intervals` the least one
/// where a nearer pair of points exists, and notes in it how low the distance could still be where
/// that is not proved ([`SolutionArray::least_unproved`]). `spans` are the curves with their NURB
/// form made, `target` the distance an answer has to be below, if any, and `tolerance` how far above
/// the least one an answer is kept. An answer within [`PROVED_WITHIN`] of the least one stays as it
/// is.
///
/// # Errors
///
/// A cancelled kernel; those of the Bezier extraction and of evaluating the curves.
pub(super) fn improve<O: SolutionObject>(
    k: &Kernel,
    curves: [&Curve; 2],
    spans: [&Curve; 2],
    intervals: [&Extent1d; 2],
    handles: [Option<O>; 2],
    target: Option<f64>,
    tolerance: f64,
    sols: &mut SolutionArray<O>,
) -> Result<()> {
    let found = sols
        .as_slice()
        .first()
        .map_or(f64::INFINITY, |s| s.start.solution_value);
    let from = min2(found, target.unwrap_or(f64::INFINITY));
    // nothing is nearer than touching
    if from <= PROVED_WITHIN {
        return Ok(());
    }
    let mut pieces = Vec::new();
    let mut roots = [0; 2];
    for ((root, curve), interval) in roots.iter_mut().zip(spans).zip(intervals) {
        let Some(top) = pieces_of(k, curve, interval, &mut pieces)? else {
            sols.note_unproved(f64::NEG_INFINITY);
            return Ok(());
        };
        *root = top;
    }
    let mut best = Best {
        distance: from,
        parameters: None,
    };
    let bound = search(
        k,
        &mut pieces,
        roots,
        coaxial_bound(spans[0], spans[1]),
        &mut best,
    )?;
    if let Some([s, t]) = best.parameters {
        // the curves' own points, which the caller evaluates
        let distance = curves[0]
            .evaluate_point(k, s)?
            .distance(curves[1].evaluate_point(k, t)?);
        if distance < from - PROVED_WITHIN {
            let mut nearer: Solution<O> = Solution::new();
            nearer.solution_type = SolutionType::SingleValue;
            nearer.num_variables = 2;
            nearer.start.solution_value = distance;
            nearer.start.parameters[0] = s;
            nearer.start.parameters[1] = t;
            nearer.num_objects = 2;
            nearer.objects[0] = handles[0];
            nearer.objects[1] = handles[1];
            for index in (0..sols.len()).rev() {
                if sols.at(index)?.start.solution_value > distance + tolerance {
                    sols.remove_at(index, 1);
                }
            }
            sols.insert_at(0, &nearer, 1);
        }
    }
    if bound < best.distance - PROVED_WITHIN {
        sols.note_unproved(bound);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::curve::curve::p9::CurveSolveOptions;
    use crate::curve::ellipse::Ellipse;
    use crate::curve::projected_curve::{OwnsCurve, ProjectedCurve};
    use crate::geom::axis2_placement::Axis2Placement;
    use crate::geom::global_solver::{SolutionRequested, SolverOperation};
    use crate::geom::tol::ZONE_TOL_3D;
    use crate::math::det;
    use crate::nurbs::b_spline_curve::{BSplineCurve, ProjectionType};
    use crate::nurbs::math::CPoint;
    use crate::surface::surface::p4::NoObject;

    const X: Vec3 = Vec3::new(1.0, 0.0, 0.0);
    const Y: Vec3 = Vec3::new(0.0, 1.0, 0.0);

    fn flat(x: f64, y: f64) -> Vec3 {
        Vec3::new(x, y, 0.0)
    }

    fn spline(p: usize, points: &[Vec3], weights: &[f64], knots: &[f64]) -> Curve {
        let points: Vec<CPoint> = points
            .iter()
            .enumerate()
            .map(|(i, q)| match weights.get(i) {
                Some(w) => CPoint::new(q.x * w, q.y * w, q.z * w, *w),
                None => CPoint::new(q.x, q.y, q.z, NOW),
            })
            .collect();
        let (n, m) = (points.len() - 1, knots.len() - 1);
        Curve::from(BSplineCurve::from_data(3, n, m, p, &points, knots).unwrap())
    }

    /// A clamped cubic with evenly spaced knots.
    fn cubic(points: &[Vec3]) -> Curve {
        let last = (points.len() - 3) as f64;
        let mut knots = vec![0.0; 4];
        for i in 1..points.len() - 3 {
            knots.push(i as f64);
        }
        knots.extend([last; 4]);
        spline(3, points, &[], &knots)
    }

    fn conic(start: Vec3, apex: Vec3, end: Vec3, rho: f64) -> Curve {
        let weights = [1.0, rho / (1.0 - rho), 1.0];
        spline(
            2,
            &[start, apex, end],
            &weights,
            &[0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
        )
    }

    fn ellipse(center: Vec3, turn: f64, major: f64, minor: f64) -> Curve {
        let (s, c) = (det::sin(turn), det::cos(turn));
        let frame = Axis2Placement::new(center, X * c + Y * s, Y * c - X * s);
        let k = Kernel::default();
        Curve::from(Ellipse::create_canonical(&k, &frame, major, minor, None, None).unwrap())
    }

    /// The least distance the solve gives over `ia` and `ib`, checked to be the distance of the
    /// curves' own points at its parameters, and how low it could still be.
    fn solved(a: &Curve, ia: &Extent1d, b: &Curve, ib: &Extent1d) -> (f64, [Vec3; 2], Option<f64>) {
        let k = Kernel::default();
        let sols = a
            .global_curve_solve::<NoObject>(
                &k,
                ia,
                b,
                ib,
                SolverOperation::Minimize,
                ZONE_TOL_3D,
                &CurveSolveOptions::default(),
                SolutionRequested::Single,
            )
            .unwrap();
        let s = sols.as_slice().first().expect("a nearest pair").start;
        assert!(ia.contains_value(s.parameters[0], 0.0) && ib.contains_value(s.parameters[1], 0.0));
        let points = [
            a.evaluate_point(&k, s.parameters[0]).unwrap(),
            b.evaluate_point(&k, s.parameters[1]).unwrap(),
        ];
        let apart = points[0].distance(points[1]);
        assert!((apart - s.solution_value).abs() < 1e-9, "{apart} {s:?}");
        (s.solution_value, points, sols.least_unproved())
    }

    fn whole(a: &Curve, b: &Curve) -> (f64, [Vec3; 2], Option<f64>) {
        solved(a, &a.natural_interval(), b, &b.natural_interval())
    }

    /// The nearest of 121 by 121 points of the curves, refined about the best three: a real pair,
    /// so the least distance is no larger.
    fn sampled(a: &Curve, b: &Curve) -> f64 {
        const N: usize = 120;
        let k = Kernel::default();
        let (ia, ib) = (a.natural_interval(), b.natural_interval());
        let at = |c: &Curve, i: &Extent1d, s: f64| c.evaluate_point(&k, i.evaluate(s)).unwrap();
        let share = |i: usize| i as f64 / N as f64;
        let pa: Vec<Vec3> = (0..=N).map(|i| at(a, &ia, share(i))).collect();
        let pb: Vec<Vec3> = (0..=N).map(|i| at(b, &ib, share(i))).collect();
        let mut low = Vec::new();
        for i in 0..=N {
            for j in 0..=N {
                let v = pa[i].distance(pb[j]);
                let around = [
                    (i.max(1) - 1, j),
                    ((i + 1).min(N), j),
                    (i, j.max(1) - 1),
                    (i, (j + 1).min(N)),
                ];
                if around.iter().all(|&(x, y)| pa[x].distance(pb[y]) >= v) {
                    low.push((v, share(i), share(j)));
                }
            }
        }
        low.sort_by(|x, y| x.0.total_cmp(&y.0));
        let mut best = f64::INFINITY;
        for &(_, s, t) in low.iter().take(3) {
            let (mut s, mut t, mut step, mut v) = (s, t, 1.5 / N as f64, f64::INFINITY);
            while step > 1e-9 {
                let (s0, t0, before) = (s, t, v);
                let near =
                    |x: f64| (-5..=5).map(move |m| (x + step * f64::from(m) / 5.0).clamp(0.0, 1.0));
                for x in near(s0) {
                    let p = at(a, &ia, x);
                    for y in near(t0) {
                        let w = p.distance(at(b, &ib, y));
                        if w < v {
                            (v, s, t) = (w, x, y);
                        }
                    }
                }
                if before - v < 1e-12 || (s - s0).abs().max((t - t0).abs()) < 0.7 * step {
                    step *= 0.45;
                }
            }
            best = best.min(v);
        }
        best
    }

    /// The conic of solidcraft#42337 and its ellipse, moved up by `up` and turned by `turn`.
    fn issue(up: f64, turn: f64) -> (Curve, Curve) {
        let c = conic(
            flat(16.322, 12.948),
            flat(13.78, 10.685),
            flat(-18.414, 4.644),
            0.79,
        );
        let major = flat(
            13.905_362_695_537_775 - 1.165,
            -47.222_507_261_898_16 + 49.141,
        );
        let e = ellipse(
            flat(1.165, -49.141 + up),
            det::atan2(major.y, major.x) + turn,
            major.length(),
            5.784,
        );
        (c, e)
    }

    /// solidcraft#42337: the flat valley between this conic and ellipse was answered with
    /// 50.934968 where these two points are 50.677175 apart. Either curve may come first.
    #[test]
    fn the_nearest_points_of_a_lopsided_conic_and_an_ellipse_are_found() {
        let (c, e) = issue(0.0, 0.0);
        let (d, [p, q], open) = whole(&c, &e);
        assert!((d - 50.677_175_24).abs() < 1e-6, "{d}");
        assert!(p.distance(flat(-10.118, 6.203)) < 5e-3, "{p:?}");
        assert!(q.distance(flat(-0.734, -43.597)) < 5e-3, "{q:?}");
        assert_eq!(open, None);
        assert!((whole(&e, &c).0 - d).abs() < 1e-6);
    }

    /// The issue's set: that ellipse moved up to 20 and turned up to 17 degrees. Of these the solve
    /// gave 215 too large and none at all for 61.
    #[test]
    fn a_lopsided_conic_and_300_ellipses_give_the_least_distance() {
        let k = Kernel::default();
        let mut rng = k.seeded_rng();
        for i in 0..300 {
            let (up, turn) = (20.0 * rng.next_f64(), 0.6 * rng.next_f64() - 0.3);
            let (c, e) = issue(up, turn);
            let (d, _, open) = whole(&c, &e);
            let best = sampled(&c, &e);
            assert!(
                d <= best + 1e-6,
                "{i}: up {up} turn {turn}: {d} against {best}"
            );
            assert_eq!(open, None, "{i}");
        }
    }

    /// Random conics with their apex near an end, uneven and weighted splines, circles and
    /// ellipses, and splines that follow the other curve at a nearly even distance.
    #[test]
    fn random_and_nearly_parallel_curves_give_the_least_distance() {
        let k = Kernel::default();
        let mut rng = k.seeded_rng();
        for i in 0..400 {
            let mut u = |a: f64, b: f64| a + (b - a) * rng.next_f64();
            let mut made = Vec::new();
            for side in 0..2 {
                let o = Vec3::new(
                    u(-60.0, 60.0),
                    u(-60.0, 60.0),
                    if i % 2 == 0 { 0.0 } else { u(-40.0, 40.0) },
                );
                let a = u(0.0, std::f64::consts::TAU);
                let (x, y) = (
                    flat(det::cos(a), det::sin(a)),
                    flat(-det::sin(a), det::cos(a)),
                );
                let y = if i % 2 == 0 {
                    y
                } else {
                    y * 0.8 + Vec3::new(0.0, 0.0, 0.6)
                };
                let l = u(10.0, 60.0);
                made.push(match (i / 2 + side) % 4 {
                    0 => conic(
                        o,
                        o + x * (l * u(-0.1, 0.12)) + y * (l * u(0.03, 0.3)),
                        o + x * l,
                        u(0.6, 0.97),
                    ),
                    1 => ellipse(o, a, 0.5 * l, 0.5 * l * u(0.1, 1.0)),
                    2 => {
                        let points: Vec<Vec3> = (0..8)
                            .map(|j| o + x * (f64::from(j) * 0.2 * l) + y * (l * u(-0.2, 0.2)))
                            .collect();
                        let (p, q, r) = (u(0.001, 1.0), u(1.0, 1.01), u(1.1, 2.0));
                        spline(
                            3,
                            &points,
                            &[],
                            &[0.0, 0.0, 0.0, 0.0, p, q, r, r + 0.01, 3.0, 3.0, 3.0, 3.0],
                        )
                    }
                    _ => {
                        let points: Vec<Vec3> = (0..4)
                            .map(|j| o + x * (f64::from(j) * 0.4 * l) + y * (l * u(-0.3, 0.3)))
                            .collect();
                        let weights: Vec<f64> = (0..4).map(|_| u(0.2, 6.0)).collect();
                        spline(
                            3,
                            &points,
                            &weights,
                            &[0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0],
                        )
                    }
                });
            }
            let (Some(b), Some(a)) = (made.pop(), made.pop()) else {
                panic!("two curves");
            };
            let along = {
                let (iv, d) = (a.natural_interval(), u(2.0, 60.0));
                let points: Vec<Vec3> = (0..9)
                    .map(|j| {
                        let p = a
                            .evaluate_point(&k, iv.evaluate(f64::from(j) / 8.0))
                            .unwrap();
                        p + Vec3::new(0.3, 0.2, 0.93) * (d * u(0.99, 1.01))
                    })
                    .collect();
                cubic(&points)
            };
            for (name, b) in [("random", b), ("along", along)] {
                let (d, _, open) = whole(&a, &b);
                let best = sampled(&a, &b);
                assert!(d <= best + 1e-6, "{i} {name}: {d} against {best}");
                assert_eq!(open, None, "{i} {name}");
            }
        }
    }

    /// Curves at one distance all along: two circles on one axis and the two rims of a prism are
    /// proved, a spline and one that runs beside it in its plane says how much nearer it could be.
    #[test]
    fn curves_at_one_distance_are_proved_or_say_how_far() {
        for (z, r, want) in [(0.0, 9.0, 1.0), (3.0, 6.0, 5.0), (7.0, 10.0, 7.0)] {
            let (a, b) = (
                ellipse(flat(0.0, 0.0), 0.0, 10.0, 10.0),
                ellipse(Vec3::new(0.0, 0.0, z), 1.0, r, r),
            );
            let (d, _, open) = whole(&a, &b);
            assert!(
                (d - want).abs() < 1e-9 && open.is_none(),
                "{d} {want} {open:?}"
            );
        }
        let rim = |z: f64| {
            cubic(
                &[
                    (0.0, 0.0),
                    (9.0, 7.0),
                    (18.0, -5.0),
                    (29.0, 8.0),
                    (40.0, 0.0),
                    (47.0, 3.0),
                ]
                .map(|(x, y)| Vec3::new(x, y, z)),
            )
        };
        let (d, _, open) = whole(&rim(0.0), &rim(12.0));
        assert!((d - 12.0).abs() < 1e-9 && open.is_none(), "{d} {open:?}");

        // the circle of radius 9 as a spline has no axis: 1 away from it everywhere
        let half = det::cos(std::f64::consts::FRAC_PI_4);
        let quarters =
            [(9.0, 0.0), (9.0, 9.0), (0.0, 9.0), (-9.0, 9.0), (-9.0, 0.0)].map(|(x, y)| flat(x, y));
        let arc = spline(
            2,
            &quarters,
            &[1.0, half, 1.0, half, 1.0],
            &[0.0, 0.0, 0.0, 1.0, 1.0, 2.0, 2.0, 2.0],
        );
        let (d, _, open) = whole(&arc, &ellipse(flat(0.0, 0.0), 0.0, 10.0, 10.0));
        let low = open.expect("not proved");
        assert!(
            (d - 1.0).abs() < 1e-9 && low < d && low > d - 1e-3,
            "{d} {low}"
        );
    }

    /// Only the parts inside the intervals count, on whole segments and inside one.
    #[test]
    fn the_nearest_points_stay_inside_the_intervals() {
        let (c, e) = issue(0.0, 0.0);
        let k = Kernel::default();
        for (ic, ie) in [
            ([0.0, 0.9], [0.0, 1.0]),
            ([0.2, 0.6], [0.3, 0.8]),
            ([0.0, 1.0], [0.27, 0.9]),
        ] {
            let (ic, ie) = (
                Extent1d::from_min_max(ic[0], ic[1]),
                Extent1d::from_min_max(ie[0], ie[1]),
            );
            let (d, _, open) = solved(&c, &ic, &e, &ie);
            let mut best = f64::INFINITY;
            for i in 0..=400 {
                let p = c
                    .evaluate_point(&k, ic.evaluate(f64::from(i) / 400.0))
                    .unwrap();
                for j in 0..=400 {
                    let q = e
                        .evaluate_point(&k, ie.evaluate(f64::from(j) / 400.0))
                        .unwrap();
                    best = best.min(p.distance(q));
                }
            }
            assert!(d <= best + 1e-6 && d > best - 1e-2, "{d} against {best}");
            assert_eq!(open, None);
        }
    }

    /// A curve with no Bezier form is answered as before, and nothing is said to be proved.
    #[test]
    fn a_curve_without_pieces_is_left_unproved() {
        let (c, e) = issue(0.0, 0.0);
        let up = Vec3::new(0.0, 0.0, 1.0);
        let down = ProjectedCurve::new(
            c,
            Some(flat(0.0, 0.0)),
            Some(up),
            Some(flat(0.0, 0.0)),
            ProjectionType::Parallel,
            OwnsCurve::No,
        );
        let (d, _, open) = whole(&Curve::from(down.unwrap()), &e);
        assert!(d > 50.677 && d < 52.0, "{d}");
        assert_eq!(open, Some(f64::NEG_INFINITY));
    }
}
