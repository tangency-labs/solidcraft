//! The flat region a closed loop of 3D sketch curves bounds ([`flat_space_region`]), for a solid
//! loft's section drawn in a 3D sketch (main's #32026 and #33026): the loop's own plane and its
//! exact curves in it.

use solidcraft_geom::bspline::HPoint;
use solidcraft_geom::prelude::*;
use solidcraft_math::det::DetMath as _;
use solidcraft_values::{Loop2, Plane, Region2, Seg2, Vec2, Vec3};

use crate::point_path::{PathPiece, PointPath, SpaceBezier};
use crate::{KernelError, PathSeg, Result};

/// How far (mm) a control point of a 3D sketch loop may lie off its plane for the loop to be
/// flat: the tolerance a sketch's planar 3D loops are found to (`profiles_3d`).
const FLAT_LOOP: f64 = 1e-5;

/// How far apart (mm) the ends of two curves of a 3D sketch loop may be and still meet: two ends
/// each within the 1e-5 a sketch's planar 3D loops merge ends to of the point they meet at.
const LOOP_JOINT: f64 = 2e-5;

/// The widest gap left open between two arcs, whose ends no control point moves: the gap a
/// section's curves may have between them.
const ARC_JOINT: f64 = 1e-6;

/// The shortest curve a section keeps: a sketch chain's join tolerance.
const SHORTEST: f64 = 1e-6;

/// The most curves one loop takes, as a loft section's.
const MAX_PIECES: usize = 4096;

/// The area below which, against the square of its size, a loop encloses none: rounding of its
/// curves' points.
const AREA: f64 = 1e-12;

fn invalid(what: impl Into<String>) -> KernelError {
    KernelError::Invalid(what.into())
}

fn rational() -> KernelError {
    KernelError::Failed("not supported yet: a rational curve of degree 3 or more in a 3D sketch loop of a loft section".into())
}

/// The flat region a closed 3D sketch loop `outer` and the loops `holes` inside it bound: their
/// plane (the outer loop's own), the region there with its outline counter-clockwise and its holes
/// clockwise, each segment the loop's exact curve in that plane, joints no wider than 2e-5 mm
/// closed; which segments run on from the one before as one curve, outline then holes, round each
/// loop's seam too; and for each loop the path piece (drawn curve) each of its segments comes from.
///
/// # Errors
/// [`KernelError::Invalid`] for a loop that is not closed, has a gap between two curves wider than
/// 2e-5 mm, encloses no area (a hole too), does not evaluate, has a curve shorter than 1e-6 mm, or
/// lies off the outline's plane by more than 1e-5 mm; [`KernelError::Failed`] ("not supported yet")
/// for a rational curve of degree 3 or more and for a helix; [`KernelError::TooLarge`] past 4096
/// curves.
#[allow(clippy::type_complexity)]
pub fn flat_space_region(outer: &PointPath, holes: &[PointPath]) -> Result<(Plane, Region2, Vec<bool>, Vec<Vec<usize>>)> {
    let paths: Vec<&PointPath> = std::iter::once(outer).chain(holes).collect();
    let loops = paths.iter().map(|p| p.segs_by_piece()).collect::<Result<Vec<_>>>()?;
    let gap = || invalid("a 3D sketch loop of a loft section has a gap: its curves must run end to end");
    for (l, path) in loops.iter().zip(&paths) {
        if l.len() > MAX_PIECES {
            return Err(KernelError::TooLarge(format!("a loft section takes at most {MAX_PIECES} pieces, this one has {}", l.len()).into()));
        }
        // The path starts each piece it holds as points where the piece before it ends, however far
        // apart they are: such a joint is taken only as wide as the joints between exact curves.
        for (k, piece) in path.pieces.iter().enumerate().skip(1) {
            if piece.spans()?.is_some() {
                continue;
            }
            let before = l.iter().rev().find(|(_, c)| *c < k).map(|(s, _)| s.end());
            if let (Some(end), Some(first)) = (before, piece.points().first())
                && !(end.dist(*first) <= LOOP_JOINT)
            {
                return Err(gap());
            }
        }
        if !l.first().zip(l.last()).is_some_and(|(a, b)| a.0.start().dist(b.0.end()) <= LOOP_JOINT) {
            return Err(invalid("a 3D sketch loop of a loft section is not closed"));
        }
    }
    let first = loops.first().map_or(&[][..], Vec::as_slice);
    let plane = plane_of(first)?.ok_or_else(|| invalid("a 3D sketch loop of a loft section encloses no area"))?;
    let mut out = Vec::with_capacity(loops.len());
    let mut joins = Vec::new();
    let mut pieces = Vec::with_capacity(loops.len());
    for (k, (l, path)) in loops.iter().zip(&paths).enumerate() {
        if k > 0 && plane_of(l)?.is_none() {
            return Err(invalid("a hole of a 3D sketch loop of a loft section encloses no area"));
        }
        let mut segs = Vec::with_capacity(l.len());
        let mut of = Vec::with_capacity(l.len());
        for (s, c) in l {
            let off = farthest_off(s, &plane)?;
            if off > FLAT_LOOP {
                return Err(invalid(format!(
                    "a 3D sketch loop of a loft section is not flat: it lies up to {off:.2e} mm off its plane, and a solid loft takes flat ones"
                )));
            }
            segs.push(in_plane(s, &plane)?);
            of.push(*c);
        }
        let short = |segs: &[Seg2]| match segs.iter().position(|s| !(s.length() > SHORTEST)) {
            None => Ok(()),
            Some(i) => {
                let curve = of.get(i).copied().unwrap_or(i);
                Err(invalid(format!("curve {} of a 3D sketch loop of a loft section is shorter than 1e-6 mm", curve + 1)))
            }
        };
        short(&segs)?;
        if !close_joints(&mut segs) {
            return Err(gap());
        }
        // A joint closed by moving a short curve's end can leave it no length, and a thin loop
        // no area.
        short(&segs)?;
        let mut lp = Loop2 { segs };
        let area = lp.signed_area();
        let size = lp.segs.iter().map(|s| s.start().dist(Vec2::ZERO)).fold(0.0, f64::max);
        if !(area.abs() > AREA * (1.0 + size * size)) {
            let which = if k == 0 { "a 3D sketch loop" } else { "a hole of a 3D sketch loop" };
            return Err(invalid(format!("{which} of a loft section encloses no area once its joints are closed")));
        }
        // The outline counter-clockwise, the holes clockwise, as a sketch profile's.
        if (area > 0.0) != (k == 0) {
            lp = lp.reversed();
            of.reverse();
        }
        joins.extend(drawn_runs(&of, path));
        out.push(lp);
        pieces.push(of);
    }
    let mut out = out.into_iter();
    let outer = out.next().ok_or_else(|| invalid("a loft section has no curves"))?;
    Ok((plane, Region2 { outer, holes: out.collect() }, joins, pieces))
}

/// For each segment of a closed loop through `path`, `of` giving the path piece (drawn curve) each
/// comes from: whether it runs on from the segment before it (the last, before the first) as one
/// curve. It does when both are parts of one drawn curve that is not a polyline: a spline's spans,
/// an arc's pieces. A polyline's corners stay corners, as a planar section's lines do. A lone
/// segment runs on from nothing.
fn drawn_runs(of: &[usize], path: &PointPath) -> Vec<bool> {
    let n = of.len();
    let curve = |k: usize| path.pieces.get(k).is_some_and(|p| !matches!(p, PathPiece::Polyline(_)));
    (0..n).map(|i| n > 1 && of.get(i).is_some_and(|c| of.get((i + n - 1) % n) == Some(c) && curve(*c))).collect()
}

/// The plane of the closed loop `l`: square to the area it encloses, so the loop runs
/// counter-clockwise in it, through the middle of its points, its x towards where the loop starts.
/// Every point of a flat loop lies in the plane, so a polygon through points of it is square to
/// the same normal exactly. `None` for a loop that encloses no area.
pub(crate) fn plane_of(l: &[(PathSeg, usize)]) -> Result<Option<Plane>> {
    let bad = || invalid("a 3D sketch loop of a loft section does not evaluate");
    let start = l.first().ok_or_else(|| invalid("a loft section has no curves"))?.0.start();
    let mut points = Vec::new();
    // The same with each curve's start, for the area: where it misses the end before it, the gap is
    // part of the loop until its joints are closed. A start on that end adds nothing.
    let mut round = Vec::new();
    for (s, _) in l {
        // Close enough together to tell which way a curve bulges, whatever its size.
        let reach = s.points_after_start(1e-2).iter().map(|p| p.dist(s.start())).fold(0.0, f64::max);
        let along = s.points_after_start((reach * 1e-3).clamp(1e-7, 1e-2));
        round.push(s.start());
        round.extend(along.iter().copied());
        points.extend(along);
    }
    if points.is_empty() || !points.iter().all(|p| p.is_finite()) {
        return Err(bad());
    }
    let origin = points.iter().fold(Vec3::ZERO, |a, p| a + *p) * (1.0 / points.len() as f64);
    let mut area = Vec3::ZERO;
    for (p, q) in round.iter().zip(round.iter().cycle().skip(1)) {
        area += (*p - origin).cross(*q - origin) * 0.5;
    }
    let size = points.iter().map(|p| p.dist(origin)).fold(0.0, f64::max);
    if !(area.len() > AREA * (1.0 + size * size)) {
        return Ok(None);
    }
    let Some(normal) = area.normalized() else { return Ok(None) };
    let toward = start - origin;
    let x = toward - normal * toward.dot(normal);
    let x = if x.len() > 1e-9 * (1.0 + toward.len()) { x } else { normal.any_perp() };
    Ok(Plane::new(origin, x, normal.cross(x)))
}

/// How far `s` may lie off `plane` (mm): the farthest of its control points, whose hull holds it;
/// an arc's by its centre and how much its circle leans.
pub(crate) fn farthest_off(s: &PathSeg, plane: &Plane) -> Result<f64> {
    let normal = plane.normal();
    let off = |p: Vec3| (p - plane.origin).dot(normal).abs();
    let most = |points: &[Vec3]| points.iter().map(|p| off(*p)).fold(0.0, f64::max);
    let circle = |center: Vec3, axis: Vec3, radius: f64| {
        let lean = axis.normalized().map_or(f64::INFINITY, |a| a.cross(normal).len());
        off(center) + radius * lean
    };
    let far = match s {
        PathSeg::Line { a, b } => most(&[*a, *b]),
        PathSeg::Arc { a, center, axis, .. } => circle(*center, *axis, a.dist(*center)).max(off(*a)),
        PathSeg::Curve { plane: own, seg } => match *seg {
            Seg2::Line { a, b } => most(&[own.to_world(a), own.to_world(b)]),
            Seg2::Arc { center, radius, .. } => circle(own.to_world(center), own.normal(), radius.abs()),
            Seg2::Cubic { p0, p1, p2, p3 } => most(&[p0, p1, p2, p3].map(|p| own.to_world(p))),
            Seg2::Conic { a, apex, b, .. } => most(&[a, apex, b].map(|p| own.to_world(p))),
            Seg2::Bezier { n, p } => most(&p.iter().take(usize::from(n) + 1).map(|p| own.to_world(*p)).collect::<Vec<_>>()),
        },
        PathSeg::Bezier(b) => most(&controls(b)?),
        PathSeg::Helix { .. } => return Err(KernelError::Failed("not supported yet: a helix in a 3D sketch loop of a loft section".into())),
    };
    if far.is_finite() { Ok(far) } else { Err(invalid("a 3D sketch loop of a loft section does not evaluate")) }
}

/// The control points of `b` in space.
fn controls(b: &SpaceBezier) -> Result<Vec<Vec3>> {
    b.ctrl().iter().map(|q| q.project()).collect::<Option<_>>().ok_or_else(|| invalid("a 3D sketch loop of a loft section does not evaluate"))
}

/// The curve `s`, which lies in `plane` ([`farthest_off`]), as the sketch segment there.
pub(crate) fn in_plane(s: &PathSeg, plane: &Plane) -> Result<Seg2> {
    let at = |p: Vec3| plane.to_local(p);
    let arc = |from: Vec3, center: Vec3, axis: Vec3, angle: f64| {
        let (c, p) = (at(center), at(from));
        let sweep = if axis.dot(plane.normal()) < 0.0 { -angle } else { angle };
        Seg2::Arc { center: c, radius: p.dist(c), start: (p.y - c.y).det_atan2(p.x - c.x), sweep }
    };
    Ok(match s {
        PathSeg::Line { a, b } => Seg2::Line { a: at(*a), b: at(*b) },
        PathSeg::Arc { a, center, axis, angle } => arc(*a, *center, *axis, *angle),
        PathSeg::Curve { plane: own, seg } => {
            let to = |p: Vec2| at(own.to_world(p));
            match *seg {
                Seg2::Line { a, b } => Seg2::Line { a: to(a), b: to(b) },
                Seg2::Arc { center, sweep, .. } => arc(own.to_world(seg.start()), own.to_world(center), own.normal(), sweep),
                Seg2::Cubic { p0, p1, p2, p3 } => Seg2::Cubic { p0: to(p0), p1: to(p1), p2: to(p2), p3: to(p3) },
                Seg2::Conic { a, apex, b, w } => Seg2::Conic { a: to(a), apex: to(apex), b: to(b), w },
                Seg2::Bezier { n, mut p } => {
                    for q in p.iter_mut().take(usize::from(n) + 1) {
                        *q = to(*q);
                    }
                    Seg2::Bezier { n, p }
                }
            }
        }
        PathSeg::Bezier(b) => {
            let points = controls(b)?;
            let (Some(first), Some(last)) = (points.first(), points.last()) else { return Err(rational()) };
            // The span on the plane itself, which its controls lie a little off at most.
            let onto = |p: Vec3| plane.to_world(at(p));
            let flat: Vec<HPoint> = points.iter().zip(b.ctrl()).map(|(p, q)| HPoint::weighted(onto(*p), q.w)).collect();
            match SpaceBezier::new(&flat).and_then(|b| PathSeg::Bezier(b).flat()) {
                Some(flat) => return in_plane(&flat, plane),
                // One straight stretch from end to end, its controls in order along it.
                None => {
                    let way = (*last - *first).normalized().ok_or_else(rational)?;
                    let along: Vec<f64> = points.iter().map(|p| (*p - *first).dot(way)).collect();
                    let straight = points.iter().zip(&along).all(|(p, t)| p.dist(*first + way * *t) <= 1e-9);
                    if !straight || along.windows(2).any(|w| matches!(w, [s, t] if t < s)) {
                        return Err(rational());
                    }
                    Seg2::Line { a: at(*first), b: at(*last) }
                }
            }
        }
        PathSeg::Helix { .. } => return Err(KernelError::Failed("not supported yet: a helix in a 3D sketch loop of a loft section".into())),
    })
}

/// Closes each joint of the closed loop `segs` (the last segment's end to the first's start too)
/// where the two ends are apart by no more than [`LOOP_JOINT`]: the segment after it moved to start
/// where the one before ends, by its first control point (an arc, which has none, the one before
/// moved to end there instead; between two arcs a gap of rounding, no wider than [`ARC_JOINT`], is
/// left as it is). `false` when a joint is left open.
fn close_joints(segs: &mut [Seg2]) -> bool {
    let n = segs.len();
    for i in 0..n {
        let before = (i + n - 1) % n;
        let (Some(end), Some(start)) = (segs.get(before).map(Seg2::end), segs.get(i).map(Seg2::start)) else { return false };
        let gap = end.dist(start);
        if gap == 0.0 {
            continue;
        }
        if !(gap <= LOOP_JOINT) {
            return false;
        }
        let after = segs.get(i).and_then(|s| with_end(s, end, true)).map(|m| (i, m));
        let moved = after.or_else(|| segs.get(before).and_then(|s| with_end(s, start, false)).map(|m| (before, m)));
        match moved {
            Some((k, m)) => {
                if let Some(slot) = segs.get_mut(k) {
                    *slot = m;
                }
            }
            None if gap <= ARC_JOINT => {}
            None => return false,
        }
    }
    true
}

/// `seg` with its start (`first`) or its end moved to `p`, by the control point there; `None` for
/// an arc.
fn with_end(seg: &Seg2, p: Vec2, first: bool) -> Option<Seg2> {
    let mut s = *seg;
    match &mut s {
        Seg2::Line { a, b } | Seg2::Conic { a, b, .. } => *(if first { a } else { b }) = p,
        Seg2::Cubic { p0, p3, .. } => *(if first { p0 } else { p3 }) = p,
        Seg2::Bezier { n, p: points } => {
            let k = if first { 0 } else { usize::from(*n) };
            *points.get_mut(k)? = p;
        }
        Seg2::Arc { .. } => return None,
    }
    Some(s)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::f64::consts::{PI, TAU};

    /// A plane that leans and lies away from the origin.
    fn leaning() -> Plane {
        Plane::new(Vec3::new(5.0, -3.0, 8.0), Vec3::new(1.0, 2.0, 2.0), Vec3::new(-2.0, -1.0, 2.0)).unwrap()
    }

    fn segs(plane: &Plane, segs: &[Seg2]) -> PathPiece {
        PathPiece::Segs(segs.iter().map(|s| PathSeg::of_sketch(plane, s)).collect())
    }

    /// A 20 x 10 rectangle drawn as one polyline on a leaning plane, a circle of radius 2 inside it
    /// in two halves: the region is 200 - 4 pi, its outline counter-clockwise and its hole
    /// clockwise, each point where it was drawn; the polyline's corners stay corners and the
    /// circle's halves, one drawn curve, run on into each other.
    #[test]
    fn a_leaning_rectangle_with_a_round_hole_is_its_region() {
        let plane = leaning();
        let at = |x: f64, y: f64| plane.to_world(Vec2::new(x, y));
        let outer = PointPath::polyline(vec![at(0.0, 0.0), at(0.0, 10.0), at(20.0, 10.0), at(20.0, 0.0), at(0.0, 0.0)]);
        let half = |start: f64| Seg2::Arc { center: Vec2::new(8.0, 5.0), radius: 2.0, start, sweep: PI };
        let hole = PointPath { pieces: vec![segs(&plane, &[half(0.0), half(PI)])] };
        let (found, region, joins, pieces) = flat_space_region(&outer, &[hole]).unwrap();
        assert!(found.normal().cross(plane.normal()).len() < 1e-12);
        assert!((region.area() - (200.0 - 4.0 * PI)).abs() < 1e-9, "{}", region.area());
        assert!(region.outer.signed_area() > 0.0 && region.holes[0].signed_area() < 0.0);
        assert_eq!(joins, [false, false, false, false, true, true]);
        assert_eq!(pieces, [vec![0; 4], vec![0; 2]]);
        let corners = [at(0.0, 0.0), at(0.0, 10.0), at(20.0, 10.0), at(20.0, 0.0)];
        for s in &region.outer.segs {
            let p = found.to_world(s.start());
            assert!(corners.iter().any(|c| c.dist(p) < 1e-9), "{p:?}");
        }
    }

    /// A loop that is open, one that leaves its plane by 0.1 mm, and one there and back along a
    /// line are each refused by name.
    #[test]
    fn a_loop_that_is_open_not_flat_or_without_area_is_refused() {
        let p = Vec3::new;
        let refused = |points: Vec<Vec3>| flat_space_region(&PointPath::polyline(points), &[]).unwrap_err().to_string();
        let open = refused(vec![p(0.0, 0.0, 0.0), p(10.0, 0.0, 0.0), p(10.0, 10.0, 0.0)]);
        assert!(open.contains("not closed"), "{open}");
        let bent = refused(vec![p(0.0, 0.0, 0.0), p(10.0, 0.0, 0.0), p(10.0, 10.0, 0.1), p(0.0, 10.0, 0.0), p(0.0, 0.0, 0.0)]);
        assert!(bent.contains("not flat"), "{bent}");
        let line = refused(vec![p(0.0, 0.0, 0.0), p(10.0, 0.0, 0.0), p(0.0, 0.0, 0.0)]);
        assert!(line.contains("no area"), "{line}");
    }

    /// A whole circle given as one arc in space, turning clockwise as seen along its plane's
    /// normal or not, is the disc.
    #[test]
    fn a_whole_circle_is_its_disc() {
        for angle in [TAU, -TAU] {
            let arc = PathSeg::Arc { a: Vec3::new(3.0, 0.0, 4.0), center: Vec3::new(0.0, 0.0, 4.0), axis: Vec3::Z, angle };
            let (_, region, joins, _) = flat_space_region(&PointPath { pieces: vec![PathPiece::Segs(vec![arc])] }, &[]).unwrap();
            assert!((region.area() - 9.0 * PI).abs() < 1e-9, "{}", region.area());
            assert_eq!(joins, [false]);
        }
    }
}
