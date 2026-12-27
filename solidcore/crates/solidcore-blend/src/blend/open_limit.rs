//! Whether equal blends take a polygon face whole at its limit though some of its sides stay sharp.
//!
//! Not upstream (tangency-labs/solidcraft#41982). The two long top edges of a rib and the edge at
//! its free end, chamfered at half the rib's width: the top shrinks to a segment, the ridge, that
//! ends in a hip at the free end and runs out through the side left sharp at the other. A face with
//! every side blended has its limit from the executive's own sizing
//! ([`super::fillet_executive::session::fit_size::polygon_fit`]), which refuses the blends there; one
//! with a side left sharp is not sized by it, and the traced build fails on rails of no length.
//! [`open_limit`] sizes such a face from its plane alone, for the application to build each blend
//! by itself and intersect the bodies, as at the limit of a face blended all round.
//!
//! A blend of size `s` keeps of a face what lies at least `c s` from the blended edge, `c` its
//! reach over the face at size 1 (a chamfer's distance is along the face, so 1; a ball in the
//! wedge of two planes whose normals turn by `t` touches them `tan(t / 2)` from their edge). What
//! all of them keep of a convex polygon is again one, the polygon cut by one line for each blend,
//! which shrinks as `s` grows. Its limit is the size at which nothing is left of it. A tongue that
//! stands out of a larger face, blended all round but for its mouth, has its limit the same way.

use crate::blend::chamfer_side::outward;
use crate::blend::fillet_solver::p5::is_concave_edge;
use crate::error::Result;
use crate::math::{Point3, Vec3, EFF_ZERO};
use crate::topology::edgeuse::p1 as eu1;
use crate::topology::face::p4 as face_p4;
use crate::topology::{edge, vertex, EdgeId, FaceId, VertexId};
use crate::{Brep, Kernel};

/// How a size stands to the limit of the faces it takes ([`open_limit`]).
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum OpenLimit {
    /// At it, within the blended edges' tolerance either way: the limit.
    At(f64),
    /// Short of it, by no more than the margin the executive's own fit keeps, a thousand of the
    /// edges' tolerances.
    Near,
}

/// The margin of a fit, in the blended edge's tolerances (the executive's `FitMargin`).
const FIT_MARGIN: f64 = 1000.0;

/// A side of a polygon face in its plane: `x`, `y` the unit normal toward the face, `d` its
/// distance from the plane's own point, and how far a blend of the side of size 1 reaches over the
/// face, `None` where the side stays sharp.
struct Side {
    x: f64,
    y: f64,
    d: f64,
    reach: Option<f64>,
}

/// How blends of the convex edges `picked`, all of `size`, stand to the limit of the plane faces
/// they take whole that have a side left sharp. `chamfer`: a chamfer at equal distances, else a
/// ball's round. The least limit, where they take several. `None` where they take none within the
/// margin, where the size is past a face's limit by more than the edges' tolerance, or where a
/// blended edge or a face beside one can't be read: an edge that is concave or not straight, or
/// faces beside it that are not both planes, or where a blend ends past the side next to it. Which polygons a face has is [`polygons_of`]'s to say.
///
/// # Errors
/// Those of the topology lookups and the evaluators.
pub fn open_limit(
    k: &Kernel,
    b: &mut Brep,
    picked: &[EdgeId],
    size: f64,
    chamfer: bool,
) -> Result<Option<OpenLimit>> {
    if picked.len() < 2 || !(size.is_finite() && size > 0.0) {
        return Ok(None);
    }
    let mut reach: Vec<(EdgeId, f64)> = Vec::new();
    let mut faces: Vec<FaceId> = Vec::new();
    let mut tolerance = f64::INFINITY;
    let mut wedges = Vec::new();
    for &e in picked {
        let straight = straight(k, b, e)?;
        if !straight || is_concave_edge(k, b, e)? {
            return Ok(None);
        }
        tolerance = tolerance.min(edge::tolerance(b, e)?);
        let Some(wedge) = Wedge::of(k, b, e)? else {
            return Ok(None);
        };
        let over = if chamfer { 1.0 } else { wedge.half_turn };
        reach.push((e, over));
        for f in [wedge.sides[0].0, wedge.sides[1].0] {
            if !faces.contains(&f) {
                faces.push(f);
            }
        }
        wedges.push((e, wedge, over));
    }
    for (e, wedge, over) in &wedges {
        if !wedge.ends_clear(k, b, *e, over * size, tolerance)? {
            return Ok(None);
        }
    }
    let mut found: Option<OpenLimit> = None;
    let mut polygons = Vec::new();
    for f in faces {
        polygons.append(&mut polygons_of(k, b, f, &reach)?);
    }
    for (sides, far) in polygons {
        if left(&sides, far, size + FIT_MARGIN * tolerance) {
            continue;
        }
        if !left(&sides, far, size - tolerance) {
            return Ok(None);
        }
        // halved down to the last bit
        let (mut some, mut none) = (size - tolerance, size + FIT_MARGIN * tolerance);
        loop {
            let half = some + (none - some) * 0.5;
            if !(half > some && half < none) {
                break;
            }
            if left(&sides, far, half) {
                some = half;
            } else {
                none = half;
            }
        }
        // a side sharp: the others are the executive's own
        if sides.iter().all(|s| s.reach.is_some()) {
            continue;
        }
        let here = if (some - size).abs() <= tolerance {
            OpenLimit::At(some)
        } else {
            OpenLimit::Near
        };
        found = Some(match (found, here) {
            (Some(OpenLimit::At(a)), OpenLimit::At(b)) => OpenLimit::At(a.min(b)),
            (Some(OpenLimit::At(a)), OpenLimit::Near) => OpenLimit::At(a),
            (_, here) => here,
        });
    }
    Ok(found)
}

/// Whether `e` is a straight line within its tolerance, whatever curve it is kept as.
fn straight(k: &Kernel, b: &Brep, e: EdgeId) -> Result<bool> {
    let tolerance = edge::tolerance(b, e)?;
    match edge::curve(b, e)? {
        Some(curve) => Ok(curve.is_linear(k, tolerance, false)?.linear),
        None => Ok(false),
    }
}

/// The plane `f` lies on: a point and its unit normal, either way.
fn plane_of(k: &Kernel, b: &Brep, f: FaceId) -> Result<Option<(Point3, Vec3)>> {
    let Some(surface) = crate::topology::face::p2::surface(b, f)? else {
        return Ok(None);
    };
    let planar = surface.is_planar(k, EFF_ZERO)?;
    if !planar.is_planar {
        return Ok(None);
    }
    Ok(Some((planar.point, planar.normal.unitize()?)))
}

/// The two plane faces beside a convex edge.
struct Wedge {
    /// Each face, with the unit direction in it from the edge, square to it.
    sides: [(FaceId, Vec3); 2],
    /// The tangent of half the angle their outward normals turn by across the edge.
    half_turn: f64,
}

impl Wedge {
    /// The wedge at the convex edge `e`. `None` where `e` is not between two plane faces, or they do
    /// not turn, or fold back.
    fn of(k: &Kernel, b: &mut Brep, e: EdgeId) -> Result<Option<Self>> {
        let Some(first) = edge::blend_edgeuse(k, b, e)? else {
            return Ok(None);
        };
        let Some(second) = eu1::radial(b, first)? else {
            return Ok(None);
        };
        let t = edge::interval(b, e)?.evaluate(0.5);
        let ((f, n), (g, m)) = (outward(k, b, first, t)?, outward(k, b, second, t)?);
        if plane_of(k, b, f)?.is_none() || plane_of(k, b, g)?.is_none() {
            return Ok(None);
        }
        let (sin, cos) = (n.cross(m).length(), n.dot(m));
        if !(sin > EFF_ZERO && 1.0 + cos > EFF_ZERO) {
            return Ok(None);
        }
        // over a convex edge the other face's normal leads off this one
        Ok(Some(Self {
            sides: [
                (f, (n * cos - m) * (1.0 / sin)),
                (g, (m * cos - n) * (1.0 / sin)),
            ],
            half_turn: sin / (1.0 + cos),
        }))
    }

    /// Whether a blend of `e` alone that reaches `over` across both faces runs out at each end
    /// through the side next to it there, or against it: the side reaches at least as far across the
    /// face, or turns away from it (a wall the blend runs into). Past the far end of a shorter side
    /// (a corner cut off beside the edge) a blend built alone may stop, where its surface runs on.
    /// The ends other picked edges meet count too, as each blend is built alone.
    fn ends_clear(
        &self,
        k: &Kernel,
        b: &Brep,
        e: EdgeId,
        over: f64,
        tolerance: f64,
    ) -> Result<bool> {
        let (Some(start), Some(end)) = edge::start_end_vertices(b, e)? else {
            return Ok(false);
        };
        for v in [start, end] {
            let from = vertex::point(b, v)?;
            let at = vertex::edges(b, v, None)?;
            for (f, into) in self.sides {
                let mut next = None;
                for x in face_p4::edges(b, f, None, false, None)? {
                    if x != e && at.contains(&x) {
                        next = Some(x);
                    }
                }
                let Some(next) = next else {
                    return Ok(false);
                };
                let ends = edge::start_end_vertices(b, next)?;
                let far = match ends {
                    (Some(p), Some(q)) if p == v && q != v => q,
                    (Some(p), Some(q)) if q == v && p != v => p,
                    _ => return Ok(false),
                };
                let across = (vertex::point(b, far)? - from).dot(into);
                let away = across < -tolerance;
                if !away && (across < over - tolerance || !straight(k, b, next)?) {
                    return Ok(false);
                }
            }
        }
        Ok(true)
    }
}

/// The polygons of `f`, a plane face, that blends of its sides may take whole: the face, where it is
/// bounded by one convex ring of straight edges; else what each run of three or more blended sides,
/// one after another, closes off with the line between its two ends (a tongue that stands out of a
/// larger face, its mouth the line), where that is convex.
fn polygons_of(
    k: &Kernel,
    b: &Brep,
    f: FaceId,
    reach: &[(EdgeId, f64)],
) -> Result<Vec<(Vec<Side>, f64)>> {
    let Some((at, normal)) = plane_of(k, b, f)? else {
        return Ok(Vec::new());
    };
    let x = if normal.x.abs() < 0.9 {
        Vec3::new(1.0, 0.0, 0.0).cross(normal)
    } else {
        Vec3::new(0.0, 1.0, 0.0).cross(normal)
    };
    let x = x.unitize()?;
    let y = normal.cross(x);
    let point = |v: VertexId| -> Result<[f64; 2]> {
        let from = vertex::point(b, v)? - at;
        Ok([from.dot(x), from.dot(y)])
    };
    let mut lines = Vec::new();
    let mut blended = Vec::new();
    let mut whole = true;
    for e in face_p4::edges(b, f, None, false, None)? {
        let reach = reach.iter().find(|(r, _)| *r == e).map(|r| r.1);
        let (Some(v), Some(w)) = edge::start_end_vertices(b, e)? else {
            whole = false;
            continue;
        };
        let line = Line {
            ends: [point(v)?, point(w)?],
            tolerance: edge::tolerance(b, e)?,
            reach,
        };
        if reach.is_some() {
            blended.push(([v, w], line));
        }
        // (a picked edge is known to be straight)
        whole = whole && (reach.is_some() || straight(k, b, e)?);
        lines.push(line);
    }
    if whole {
        if let Some(polygon) = convex(&lines)? {
            return Ok(vec![polygon]);
        }
    }
    let mut out = Vec::new();
    while let Some(first) = blended.pop() {
        let ([mut start, mut end], line) = first;
        let mut run = vec![line];
        while let Some(next) = blended
            .iter()
            .position(|(ends, _)| start != end && (ends.contains(&start) || ends.contains(&end)))
        {
            let ([v, w], line) = blended.swap_remove(next);
            run.push(line);
            match (v == start, w == start, v == end) {
                (true, _, _) => start = w,
                (_, true, _) => start = v,
                (_, _, true) => end = w,
                _ => end = v,
            }
        }
        if run.len() < 3 || start == end {
            continue;
        }
        run.push(Line {
            ends: [point(start)?, point(end)?],
            tolerance: vertex::tolerance(b, start)?.max(vertex::tolerance(b, end)?),
            reach: None,
        });
        out.extend(convex(&run)?);
    }
    Ok(out)
}

/// A straight side of a face in the face's plane: its ends, its edge's tolerance, and the reach of
/// its blend ([`Side`]).
#[derive(Clone, Copy)]
struct Line {
    ends: [[f64; 2]; 2],
    tolerance: f64,
    reach: Option<f64>,
}

/// The sides of the convex polygon that `lines` bound, and how far from the origin it reaches.
/// `None` where an end of one lies outside another by more than its tolerance.
fn convex(lines: &[Line]) -> Result<Option<(Vec<Side>, f64)>> {
    if lines.len() < 3 {
        return Ok(None);
    }
    let (mut middle, mut far) = ([0.0; 2], 0.0_f64);
    for p in lines.iter().flat_map(|l| l.ends) {
        for (m, p) in middle.iter_mut().zip(p) {
            *m += p / (2.0 * lines.len() as f64);
            far = far.max(p.abs());
        }
    }
    let mut sides = Vec::new();
    for line in lines {
        let [p, q] = line.ends;
        let along = Vec3::new(q[0] - p[0], q[1] - p[1], 0.0);
        if along.length().is_nan() || along.length() <= EFF_ZERO {
            return Ok(None);
        }
        let along = along.unitize()?;
        let mut side = Side {
            x: -along.y,
            y: along.x,
            d: along.x * p[1] - along.y * p[0],
            reach: line.reach,
        };
        if side.off(middle) < 0.0 {
            (side.x, side.y, side.d) = (-side.x, -side.y, -side.d);
        }
        let outside = |l: &Line| l.ends.iter().any(|&p| side.off(p) < -line.tolerance);
        if lines.iter().any(outside) {
            return Ok(None);
        }
        sides.push(side);
    }
    Ok(Some((sides, far)))
}

impl Side {
    /// How far inside the side's line `p` lies.
    fn off(&self, p: [f64; 2]) -> f64 {
        self.x * p[0] + self.y * p[1] - self.d
    }
}

/// Whether blends of `size` leave anything of the polygon of `sides`: the square that reaches
/// `far` holds all of it, and is cut by the line of each side, moved in by its blend's reach.
fn left(sides: &[Side], far: f64, size: f64) -> bool {
    let mut ring = vec![[-far, -far], [far, -far], [far, far], [-far, far]];
    for side in sides {
        let inset = side.reach.map_or(0.0, |r| r * size);
        let mut cut = Vec::new();
        for (i, &p) in ring.iter().enumerate() {
            let Some(&q) = ring.get(if i + 1 == ring.len() { 0 } else { i + 1 }) else {
                continue;
            };
            let (a, c) = (side.off(p) - inset, side.off(q) - inset);
            if a >= 0.0 {
                cut.push(p);
            }
            if (a >= 0.0) != (c >= 0.0) {
                let t = a / (a - c);
                cut.push([p[0] + (q[0] - p[0]) * t, p[1] + (q[1] - p[1]) * t]);
            }
        }
        ring = cut;
    }
    !ring.is_empty()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::math::Point3;
    use crate::primitive::api_primitives::create_box;

    /// A box 15 x 2 x 10 and those of its top edges whose midpoints are `at`.
    fn rib(k: &mut Kernel, at: &[[f64; 3]]) -> (Brep, Vec<EdgeId>) {
        let b = create_box(k, Point3::new(0.0, 0.0, 0.0), 15.0, 2.0, 10.0).unwrap();
        let near = |p: &[f64; 3]| {
            let p = Point3::new(p[0], p[1], p[2]);
            let mid = |e: EdgeId| {
                let (Some(v), Some(w)) = edge::start_end_vertices(&b, e).unwrap() else {
                    panic!("a ring")
                };
                (vertex::point(&b, v).unwrap() + vertex::point(&b, w).unwrap()) * 0.5
            };
            let found = b
                .edge_list()
                .iter()
                .find(|e| (mid(**e) - p).length() < 1e-9);
            *found.unwrap()
        };
        let picked = at.iter().map(near).collect();
        (b, picked)
    }

    /// The top of the rib, 2 wide, with three of its edges blended: its limit is half its width, for
    /// a chamfer and for a round, `Near` up to a thousand tolerances under it and nothing past it.
    /// With one edge, or all four (the executive's own case), there is none to give.
    #[test]
    fn three_edges_of_a_rib_have_half_its_width_as_their_limit() {
        let mut k = Kernel::default();
        let (long, other, end) = ([7.5, 0.0, 10.0], [7.5, 2.0, 10.0], [15.0, 1.0, 10.0]);
        let (mut b, picked) = rib(&mut k, &[long, other, end]);
        let tolerance = edge::tolerance(&b, picked[0]).unwrap();
        for chamfer in [true, false] {
            let mut at = |size: f64| open_limit(&k, &mut b, &picked, size, chamfer).unwrap();
            for size in [1.0, 1.0 - 0.5 * tolerance, 1.0 + 0.5 * tolerance] {
                let Some(OpenLimit::At(limit)) = at(size) else {
                    panic!("{size}: {:?}", at(size))
                };
                assert!((limit - 1.0).abs() < 1e-12, "{size}: {limit}");
            }
            for off in [2.0, 900.0] {
                assert_eq!(at(1.0 - off * tolerance), Some(OpenLimit::Near), "{off}");
            }
            for size in [
                0.5,
                1.0 - 1100.0 * tolerance,
                1.0 + 2.0 * tolerance,
                f64::NAN,
            ] {
                assert_eq!(at(size), None, "{size}");
            }
        }
        for picks in [vec![long], vec![long, other, end, [0.0, 1.0, 10.0]]] {
            let (mut b, picked) = rib(&mut k, &picks);
            assert_eq!(open_limit(&k, &mut b, &picked, 1.0, true).unwrap(), None);
        }
    }
}
