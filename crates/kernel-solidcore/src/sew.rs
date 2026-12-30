//! Sewing a solid from face descriptions: each face is its boundary loops (lines, circular
//! arcs, Bézier chains and rational Bézier pieces, counter-clockwise about the outward normal;
//! holes clockwise) and its surface (planar, revolved from a line, extruded from an arc, ruled
//! between two Bézier chains, or a rational Bézier patch). Vertices and edges at the same places
//! are shared, so the faces close into one shell without booleans — for solids whose faces are
//! known exactly, such as folded sheet metal.
//!
//! The faces are assembled into a schema 4 record with exactly the topology the descriptions
//! give ([`assemble`]: shared edges, shells, regions, canonical order), which SMLib builds the
//! body from. No tolerance stitching is involved: two sheets of material meeting along one
//! geometric edge keep an edge each.

use cad_geom::bezier::{HPoint, SpaceBezier};
use cad_geom::det::DetMath;
use solidcraft_geom::prelude::*;
use std::cmp::Reverse;
use std::collections::hash_map::Entry;
use std::collections::{BinaryHeap, HashMap};
use std::sync::Arc;

use crate::face_flux::face_flux;
use solidcore_ops::eval_surface::ExactSurface;
use solidcore_ops::pcurve;
use solidcore_record::Vec3;
use solidcore_record::brep::{self as b, Curve2};
use solidcraft_geom::Ring;

use crate::body::Body;
use crate::{KernelError, Result, guard};

/// A boundary edge, a face's surface and a face to sew, and the limits of a Bézier chain edge:
/// the interface's.
pub use solidcraft_kernel_api::op_values::{EdgeSpec, FaceSpec, MAX_CHAIN_DEGREE, MAX_CHAIN_POINTS, SurfSpec};

/// What sewing reads of an edge, beside kernel-api's value.
trait EdgeReads {
    fn ends(&self) -> (Vec3, Vec3);
    fn start_dir(&self) -> Option<Vec3>;
    fn mid_key(&self) -> Option<Key>;
    fn valid(&self) -> bool;
}

impl EdgeReads for EdgeSpec {
    fn ends(&self) -> (Vec3, Vec3) {
        match self {
            EdgeSpec::Line { a, b } | EdgeSpec::Arc { a, b, .. } => (*a, *b),
            EdgeSpec::Chain { ctrl, .. } => (ctrl.first().copied().unwrap_or(Vec3::ZERO), ctrl.last().copied().unwrap_or(Vec3::ZERO)),
            EdgeSpec::Rational(s) => (s.start(), s.end()),
        }
    }

    /// The way the edge leaves its start (`None` when that cannot be told).
    fn start_dir(&self) -> Option<Vec3> {
        let d = match self {
            EdgeSpec::Line { a, b } => *b - *a,
            // The circle through a, mid and b, inverted about a, is the line through the images
            // of mid and b, which runs along the circle's tangent at a.
            EdgeSpec::Arc { a, b, mid } => {
                let (m, e) = (*mid - *a, *b - *a);
                m * (1.0 / m.len2()) - e * (1.0 / e.len2())
            }
            EdgeSpec::Chain { ctrl, .. } => {
                let first = *ctrl.first()?;
                ctrl.iter().skip(1).map(|p| *p - first).find(|d| d.len() > 1e-12)?
            }
            EdgeSpec::Rational(s) => s.ctrl().iter().filter_map(|q| q.project()).map(|p| p - s.start()).find(|d| d.len() > 1e-12)?,
        };
        d.normalized()
    }

    /// A point telling apart edges with the same ends, whichever way they run.
    fn mid_key(&self) -> Option<Key> {
        match self {
            EdgeSpec::Line { .. } => None,
            EdgeSpec::Arc { mid, .. } => Some(key(*mid)),
            EdgeSpec::Chain { ctrl, .. } => {
                // Summed in pairs from both ends, so that the chain run either way gives the very
                // same point: a font's control points are simple fractions, whose mean can fall
                // exactly halfway between two steps of the key, where summing in another order
                // would round it to the other one.
                let n = ctrl.len();
                let sum = (0..n.div_ceil(2)).fold(Vec3::ZERO, |s, i| match (ctrl.get(i), ctrl.get(n - 1 - i)) {
                    (Some(p), Some(q)) if i != n - 1 - i => s + (*p + *q),
                    (Some(p), _) => s + *p,
                    _ => s,
                });
                Some(key(sum * (1.0 / n.max(1) as f64)))
            }
            // Its middle: halving adds each pair either way round to the same bits, so the piece
            // run either way gives the very same point, as a chain's sum in pairs does.
            EdgeSpec::Rational(s) => s.point(0.5).map(key),
        }
    }

    fn valid(&self) -> bool {
        match self {
            EdgeSpec::Line { a, b } => a.is_finite() && b.is_finite(),
            EdgeSpec::Arc { a, b, mid } => a.is_finite() && b.is_finite() && mid.is_finite(),
            EdgeSpec::Chain { degree, ctrl } => {
                (1..=MAX_CHAIN_DEGREE).contains(degree)
                    && ctrl.len() > *degree
                    && ctrl.len() <= MAX_CHAIN_POINTS
                    && (ctrl.len() - 1) % degree == 0
                    && ctrl.iter().all(|p| p.is_finite())
            }
            // (its degree, and that its weights are positive, `SpaceBezier::new` saw to)
            EdgeSpec::Rational(s) => s.weighted_points().is_some(),
        }
    }
}

/// The control points of the piece `s` run from `a` to `b`, the vertices its ends are at.
fn between(s: &SpaceBezier, a: Vec3, b: Vec3) -> Vec<HPoint> {
    let mut ctrl = s.ctrl().to_vec();
    if let Some(q) = ctrl.first_mut() {
        *q = HPoint::weighted(a, q.w);
    }
    if let Some(q) = ctrl.last_mut() {
        *q = HPoint::weighted(b, q.w);
    }
    ctrl
}

/// Points along the piece `s`, its ends included: they tell which way a boundary turns. Its control
/// points do not: those of an arc into a corner can all lie on the corner's own two lines.
fn along(s: &SpaceBezier) -> Vec<Vec3> {
    let n = s.degree() + 1;
    (0..=n).filter_map(|k| s.point(k as f64 / n as f64)).collect()
}

/// The knots of one Bézier piece of `n` control points.
fn one_piece(n: usize) -> Vec<f64> {
    (0..2 * n).map(|i| if i < n { 0.0 } else { 1.0 }).collect()
}

type Key = (i64, i64, i64);

fn key(p: Vec3) -> Key {
    let q = |x: f64| (x * 1e6).round() as i64;
    (q(p.x), q(p.y), q(p.z))
}

/// How near (mm) two edge ends weld into one vertex wherever they fall on the grid of [`key`].
/// The grid alone joins the ends in one of its cells, but not two ends a hair apart on either
/// side of a cell's border: a corner at x = 84.0764335 lies on a border, and the same corner
/// worked out again through a bend can land 1e-14 mm to the other side, leaving its face's loop
/// open. The planar booleans close loops over gaps up to 1e-6 mm, so the weld reaches as far.
const WELD: f64 = 1e-6;

/// The faces with every edge end within [`WELD`] of an end met earlier in a neighbouring cell of
/// the grid moved onto that end, so that [`key`] finds one vertex for both; `None` when no end
/// moves. Ends in one cell stay as they are (the grid already joins them).
fn welded(faces: &[FaceSpec]) -> Option<Vec<FaceSpec>> {
    // The end each cell's ends weld to: the first met in it, or a nearer one in a neighbour.
    let mut at: HashMap<Key, Vec3> = HashMap::new();
    let mut moves = false;
    for f in faces {
        // A ruled surface's chains end on the vertices of its boundary.
        let ruled: Vec<&EdgeSpec> = match &f.surface {
            SurfSpec::Ruled { a, b } => vec![a, b],
            _ => Vec::new(),
        };
        for e in f.loops.iter().flatten().chain(ruled) {
            let (a, b) = e.ends();
            for p in [a, b] {
                let k = key(p);
                if !p.is_finite() || at.contains_key(&k) {
                    continue;
                }
                let mut near = None;
                for (dx, dy, dz) in (-1i64..=1).flat_map(|x| (-1i64..=1).flat_map(move |y| (-1i64..=1).map(move |z| (x, y, z)))) {
                    let n = (k.0.saturating_add(dx), k.1.saturating_add(dy), k.2.saturating_add(dz));
                    if n != k
                        && let Some(q) = at.get(&n).filter(|q| q.dist(p) < WELD)
                    {
                        near = Some(*q);
                        break;
                    }
                }
                moves |= near.is_some();
                at.insert(k, near.unwrap_or(p));
            }
        }
    }
    if !moves {
        return None;
    }
    let weld = |p: Vec3| if p.is_finite() { at.get(&key(p)).copied().filter(|q| key(*q) != key(p)).unwrap_or(p) } else { p };
    let edge = |e: &EdgeSpec| match e {
        EdgeSpec::Line { a, b } => EdgeSpec::Line { a: weld(*a), b: weld(*b) },
        EdgeSpec::Arc { a, b, mid } => EdgeSpec::Arc { a: weld(*a), b: weld(*b), mid: *mid },
        EdgeSpec::Chain { degree, ctrl } => {
            let mut ctrl = ctrl.to_vec();
            let n = ctrl.len();
            for i in [0, n.saturating_sub(1)] {
                if let Some(p) = ctrl.get_mut(i) {
                    *p = weld(*p);
                }
            }
            EdgeSpec::Chain { degree: *degree, ctrl: ctrl.into() }
        }
        EdgeSpec::Rational(s) => {
            SpaceBezier::new(&between(s, weld(s.start()), weld(s.end()))).map_or_else(|| e.clone(), |s| EdgeSpec::Rational(Box::new(s)))
        }
    };
    Some(
        faces
            .iter()
            .map(|f| FaceSpec {
                loops: f.loops.iter().map(|l| l.iter().map(edge).collect()).collect(),
                surface: match &f.surface {
                    SurfSpec::Ruled { a, b } => SurfSpec::Ruled { a: edge(a), b: edge(b) },
                    s => s.clone(),
                },
                probe: f.probe,
            })
            .collect(),
    )
}

fn arr(p: Vec3) -> [f64; 3] {
    [p.x, p.y, p.z]
}

fn v3(p: [f64; 3]) -> Vec3 {
    Vec3::new(p[0], p[1], p[2])
}

/// The vertices and edges of the faces being sewn, shared by key.
#[derive(Default)]
struct Builder {
    vertices: Vec<[f64; 3]>,
    /// Vertices by point and fan (see [`corner_fans`]).
    verts: HashMap<(Key, usize), u32>,
    edges: Vec<PartEdge>,
    by_key: HashMap<(Key, usize, Key, usize, Option<Key>, usize), u32>,
}

impl Builder {
    fn vertex(&mut self, p: Vec3, fan: usize) -> Result<u32> {
        if let Some(v) = self.verts.get(&(key(p), fan)) {
            return Ok(*v);
        }
        let v = u32::try_from(self.vertices.len()).map_err(|_| KernelError::Invalid("sew: vertex budget exceeded".into()))?;
        self.vertices.push(arr(p));
        self.verts.insert((key(p), fan), v);
        Ok(v)
    }

    fn point(&self, v: u32) -> Vec3 {
        self.vertices.get(v as usize).copied().map_or(Vec3::ZERO, v3)
    }

    /// Where the vertex at `p` is (the first point met in its cell), `p` itself before any.
    fn at(&self, p: Vec3) -> Vec3 {
        self.verts.get(&(key(p), 0)).map_or(p, |v| self.point(*v))
    }

    /// The edge `e` on boundary sheet `sheet`, between the vertices of fans `fans` at its ends,
    /// and whether `e` runs along it.
    fn edge(&mut self, e: &EdgeSpec, sheet: usize, (fa, fb): (usize, usize)) -> Result<(u32, bool)> {
        let (a, b) = e.ends();
        let mid = e.mid_key();
        let (ka, kb) = (key(a), key(b));
        if let Some(found) = self.by_key.get(&(ka, fa, kb, fb, mid, sheet)) {
            return Ok((*found, true));
        }
        if let Some(found) = self.by_key.get(&(kb, fb, ka, fa, mid, sheet)) {
            return Ok((*found, false));
        }
        let (va, vb) = (self.vertex(a, fa)?, self.vertex(b, fb)?);
        let (pa, pb) = (self.point(va), self.point(vb));
        let (curve, interval) = match e {
            EdgeSpec::Line { .. } => (b::Curve::Line { start: arr(pa), end: arr(pb) }, [0.0, 1.0]),
            EdgeSpec::Arc { mid, .. } => arc_curve(pa, pb, *mid)?,
            EdgeSpec::Chain { .. } => {
                let (knots, points) = chain(e, pa, pb)?;
                let n = knots.last().copied().unwrap_or(1.0);
                (b::Curve::Spline { knots, points }, [0.0, n])
            }
            EdgeSpec::Rational(s) => {
                let homogeneous: Vec<[f64; 4]> = between(s, pa, pb).iter().map(|q| [q.x, q.y, q.z, q.w]).collect();
                (b::Curve::RationalSpline { knots: one_piece(homogeneous.len()), homogeneous }, [0.0, 1.0])
            }
        };
        let id = u32::try_from(self.edges.len()).map_err(|_| KernelError::Invalid("sew: edge budget exceeded".into()))?;
        self.edges.push(PartEdge { nurbs: None, curve, interval, vertices: [va, vb] });
        self.by_key.insert((ka, fa, kb, fb, mid, sheet), id);
        Ok((id, true))
    }

    /// The surface of face `fi` and whether its natural normal points outward; on a ruled face and
    /// on a patch, each use's exact pcurve is filled in.
    fn surface(&self, fi: usize, f: &FaceSpec, loops: &mut [Vec<PartUse>], tol: f64) -> Result<(b::Surface, bool)> {
        let fail = |m: &str| KernelError::Invalid(format!("sew: face {fi}: {m}"));
        match &f.surface {
            SurfSpec::Plane => plane_of(f).map(|s| (s, true)).ok_or_else(|| fail("cannot attach a plane to a wire that is not on one plane")),
            SurfSpec::Revolved { a, b, axis_origin, axis, angle: _ } => {
                let s = revolved(*a, *b, *axis_origin, *axis).map_err(|m| fail(&m))?;
                Ok((s.clone(), outward(&s, f.probe)))
            }
            SurfSpec::Extruded { a, b, mid, dir } => {
                let c = circumcentre(*a, *mid, *b).ok_or_else(|| fail("an arc through points in line"))?;
                let n = (*mid - *a).cross(*b - *mid).normalized().ok_or_else(|| fail("an arc through points in line"))?;
                let z = dir.normalized().ok_or_else(|| fail("an extrusion of no length"))?;
                if n.cross(z).len() > 1e-9 {
                    return Err(fail("not supported yet: an arc wall extruded askew to its arc's axis"));
                }
                let x = (*a - c).normalized().ok_or_else(|| fail("an arc of no radius"))?;
                let y = z.cross(x).normalized().ok_or_else(|| fail("an arc of no radius"))?;
                let frame = b::Frame { origin: arr(c), x_axis: arr(x), y_axis: arr(y) };
                let s = b::Surface::Cylinder { frame, radius: a.dist(c) };
                Ok((s.clone(), outward(&s, f.probe)))
            }
            SurfSpec::Ruled { a, b } => {
                let (ka, pa) = chain(a, self.at(a.ends().0), self.at(a.ends().1))?;
                let (kb, pb) = chain(b, self.at(b.ends().0), self.at(b.ends().1))?;
                let (EdgeSpec::Chain { degree: da, .. }, EdgeSpec::Chain { degree: db, .. }) = (a, b) else {
                    return Err(KernelError::Invalid("sew: not a Bézier chain".into()));
                };
                if da != db || pa.len() != pb.len() || ka != kb {
                    return Err(KernelError::Invalid("sew: ruled chains differ in pieces".into()));
                }
                let points = pa.iter().zip(&pb).map(|(p, q)| vec![*p, *q]).collect();
                let s = b::Surface::Spline { u_knots: ka.clone(), v_knots: vec![0.0, 0.0, 1.0, 1.0], points };
                for u in loops.iter_mut().flatten() {
                    let e = self.edges.get(u.edge as usize).ok_or_else(|| fail("edge"))?;
                    u.given = Some(ruled_pcurve(e, *da, &ka, [&pa, &pb], tol).ok_or_else(|| fail("not supported yet: an edge across a ruled face"))?);
                }
                Ok((s.clone(), outward(&s, f.probe)))
            }
            SurfSpec::Patch { rows } => self.patch(rows, loops).map_err(fail),
        }
    }

    /// The rational Bézier patch of the control rows `rows`, and whether its natural normal points
    /// outward: it does where the loop runs counter-clockwise round the patch in (u, v). The loop is
    /// the patch's own sides, one that is a single point left out; each use's exact pcurve is the
    /// straight line along its side.
    fn patch(&self, rows: &[SpaceBezier], loops: &mut [Vec<PartUse>]) -> std::result::Result<(b::Surface, bool), &'static str> {
        let one_point = |side: &[HPoint]| {
            let points: Vec<Vec3> = side.iter().filter_map(|q| q.project()).collect();
            points.first().is_some_and(|p| points.iter().all(|q| p.dist(*q) <= WELD))
        };
        let across = |net: &[Vec<HPoint>], j: usize| -> Vec<HPoint> { net.iter().filter_map(|r| r.get(j).copied()).collect() };
        let mut net: Vec<Vec<HPoint>> = rows.iter().map(|r| r.ctrl().to_vec()).collect();
        let mut wide = net.first().map_or(0, Vec::len);
        if !(2..=MAX_CHAIN_DEGREE + 1).contains(&net.len()) || net.iter().any(|r| r.len() != wide) {
            return Err("a patch needs 2 to 10 control rows, all of one degree");
        }
        if rows.iter().any(|r| r.weighted_points().is_none()) {
            return Err("a patch's control point is not finite");
        }
        // A side that is one point is made a row. u stands still along a row, so that the face's
        // flux ([`face_flux`]) has nothing to read there, where the loop has no edge.
        if one_point(&across(&net, 0)) || one_point(&across(&net, wide - 1)) {
            net = (0..wide).map(|j| across(&net, j)).collect();
            wide = rows.len();
        }
        // Its corners, and such a side whole, on the vertices there.
        let last = net.len() - 1;
        for i in [0, last] {
            let Some(row) = net.get_mut(i) else { continue };
            let (whole, first) = (one_point(row), row.first().and_then(|q| q.project()));
            for (j, q) in row.iter_mut().enumerate() {
                let p = if whole { first } else { q.project().filter(|_| j == 0 || j + 1 == wide) };
                if let Some(p) = p {
                    *q = HPoint::weighted(self.at(p), q.w);
                }
            }
        }
        // The sides counter-clockwise, each with its ends in (u, v).
        let backwards = |mut side: Vec<HPoint>| {
            side.reverse();
            side
        };
        let row = |i: usize| net.get(i).cloned().unwrap_or_default();
        let mut sides = [
            (across(&net, 0), [0.0, 0.0], [1.0, 0.0]),
            (row(last), [1.0, 0.0], [1.0, 1.0]),
            (backwards(across(&net, wide - 1)), [1.0, 1.0], [0.0, 1.0]),
            (backwards(row(0)), [0.0, 1.0], [0.0, 0.0]),
        ]
        .map(|(side, from, to)| ((!one_point(&side)).then_some(side), from, to));
        if sides.iter().filter(|s| s.0.is_none()).count() > 1 {
            return Err("not supported yet: a patch with more than one side that is a single point");
        }
        let mut turns: Option<bool> = None;
        for u in loops.iter_mut().flatten() {
            let e = self.edges.get(u.edge as usize).ok_or("edge")?;
            let (ahead, from, to) = sides
                .iter_mut()
                .find_map(|(side, from, to)| {
                    let ahead = runs_along(e, side.as_deref()?)?;
                    *side = None;
                    Some((ahead, *from, *to))
                })
                .ok_or("not supported yet: an edge that is not one of the patch's own sides")?;
            u.given = Some(Curve2::Spline { knots: one_piece(2), points: if ahead { vec![from, to] } else { vec![to, from] } });
            let ccw = ahead == u.forward;
            if *turns.get_or_insert(ccw) != ccw {
                return Err("the loop does not run round the patch");
            }
        }
        let (Some(forward), true) = (turns, sides.iter().all(|s| s.0.is_none())) else {
            return Err("a side of the patch has no edge");
        };
        let homogeneous = net.iter().map(|r| r.iter().map(|q| [q.x, q.y, q.z, q.w]).collect()).collect();
        Ok((b::Surface::RationalSpline { u_knots: one_piece(net.len()), v_knots: one_piece(wide), homogeneous }, forward))
    }
}

/// Two weights this near (a share of them) are one weight, but for the rounding of a few products.
const SAME_WEIGHT: f64 = 1e-12;

/// Whether the edge `e` runs along the patch side of control points `side` from its start (or, `false`,
/// from its end), at the side's own pace: the same control points, and the same weights to a common
/// factor. `None` for any other edge.
fn runs_along(e: &PartEdge, side: &[HPoint]) -> Option<bool> {
    let ctrl: Vec<HPoint> = match &e.curve {
        b::Curve::RationalSpline { homogeneous, .. } => homogeneous.iter().map(|&[x, y, z, w]| HPoint { x, y, z, w }).collect(),
        b::Curve::Line { start, end } => vec![HPoint::weighted(v3(*start), 1.0), HPoint::weighted(v3(*end), 1.0)],
        _ => return None,
    };
    let same = |side: Vec<HPoint>| {
        let (Some(s), Some(c)) = (side.first(), ctrl.first()) else { return false };
        let share = s.w / c.w;
        side.len() == ctrl.len()
            && side.iter().zip(&ctrl).all(|(s, c)| {
                (s.w - share * c.w).abs() <= SAME_WEIGHT * s.w && matches!((s.project(), c.project()), (Some(p), Some(q)) if p.dist(q) <= WELD)
            })
    };
    if same(side.to_vec()) { Some(true) } else { same(side.iter().rev().copied().collect()).then_some(false) }
}

/// A Bézier chain as a B-spline of its degree (inner knots as many times as the degree) ending on
/// `a` and `b` (its vertices).
fn chain(e: &EdgeSpec, a: Vec3, b: Vec3) -> Result<(Vec<f64>, Vec<[f64; 3]>)> {
    let EdgeSpec::Chain { degree, ctrl } = e else { return Err(KernelError::Invalid("sew: not a Bézier chain".into())) };
    if !e.valid() {
        return Err(KernelError::Invalid("sew: a Bézier chain needs degree·n + 1 finite control points".into()));
    }
    let d = *degree;
    let n = (ctrl.len() - 1) / d;
    let mut knots = vec![0.0; d + 1];
    for i in 1..n {
        knots.extend(std::iter::repeat_n(i as f64, d));
    }
    knots.extend(std::iter::repeat_n(n as f64, d + 1));
    let mut pts: Vec<[f64; 3]> = ctrl.iter().map(|p| arr(*p)).collect();
    if let Some(first) = pts.first_mut() {
        *first = arr(a);
    }
    if let Some(last) = pts.last_mut() {
        *last = arr(b);
    }
    Ok((knots, pts))
}

/// The exact pcurve of an edge of a ruled face `(1 − v)·A(u) + v·B(u)` (`rows` its chains A and
/// B, of `degree` on `knots`): a chain lying on A or B either way round is `(u(t), 0 or 1)` with
/// `u` affine in its parameter, and a line from a corner of A to the corner of B at the same `u`
/// is a ruling, `(u, t)`. `None` for any other edge.
fn ruled_pcurve(e: &PartEdge, degree: usize, knots: &[f64], rows: [&[[f64; 3]]; 2], tol: f64) -> Option<Curve2> {
    let near = |p: &[f64; 3], q: &[f64; 3]| v3(*p).dist(v3(*q)) <= tol;
    let n = *knots.last()?;
    match &e.curve {
        b::Curve::Spline { knots: ek, points } if ek.as_slice() == knots => {
            for (v, row) in [0.0, 1.0].into_iter().zip(rows) {
                if row.len() != points.len() {
                    continue;
                }
                let forward = points.iter().zip(row).all(|(p, q)| near(p, q));
                let backward = points.iter().zip(row.iter().rev()).all(|(p, q)| near(p, q));
                if forward || backward {
                    // Control points at the Greville abscissae give the affine u(t) exactly.
                    let points = (0..points.len())
                        .map(|i| {
                            let xi = (1..=degree).map(|r| knots.get(i + r).copied().unwrap_or(0.0)).sum::<f64>() / degree as f64;
                            [if forward { xi } else { n - xi }, v]
                        })
                        .collect();
                    return Some(Curve2::Spline { knots: knots.to_vec(), points });
                }
            }
            None
        }
        b::Curve::Line { start, end } => {
            // The nearest corner within the tolerance, not the first: a row shorter than the
            // tolerance (a bend's side face at a tiny angle) has both its corners near each end
            // of it, and a ruling then seemed to run along the face, not across it (#29826).
            let corner = |p: &[f64; 3]| -> Option<[f64; 2]> {
                let mut best: Option<(f64, [f64; 2])> = None;
                for (v, row) in [0.0, 1.0].into_iter().zip(rows) {
                    for (u, q) in [(0.0, row.first()), (n, row.last())] {
                        let Some(q) = q.filter(|q| near(p, q)) else { continue };
                        let d = v3(*p).dist(v3(*q));
                        if best.is_none_or(|(b, _)| d < b) {
                            best = Some((d, [u, v]));
                        }
                    }
                }
                best.map(|(_, c)| c)
            };
            let (s, z) = (corner(start)?, corner(end)?);
            (s[0] == z[0] && s[1] != z[1]).then(|| Curve2::Spline { knots: vec![0.0, 0.0, 1.0, 1.0], points: vec![s, z] })
        }
        _ => None,
    }
}

/// The plane of a face's boundary: through the mean of its control points (arcs' midpoints and
/// chains' control points included), its normal the one the outer loop runs counter-clockwise
/// about (a rational piece read at points [`along`] it), summed about that mean (about a far origin the rounding of the sum grows with the
/// square of the distance, and turns a thin face's short normal). None when the boundary has no
/// area or leaves the plane by more than 10⁻⁶ mm.
fn plane_of(f: &FaceSpec) -> Option<b::Surface> {
    let points = |e: &EdgeSpec| -> Vec<Vec3> {
        match e {
            EdgeSpec::Line { a, b } => vec![*a, *b],
            EdgeSpec::Arc { a, b, mid } => vec![*a, *mid, *b],
            EdgeSpec::Chain { ctrl, .. } => ctrl.to_vec(),
            EdgeSpec::Rational(s) => along(s),
        }
    };
    let held = |e: &EdgeSpec| -> Vec<Vec3> {
        match e {
            EdgeSpec::Rational(s) => s.ctrl().iter().filter_map(|q| q.project()).collect(),
            _ => points(e),
        }
    };
    let all: Vec<Vec3> = f.loops.iter().flatten().flat_map(held).collect();
    let mean = all.iter().fold(Vec3::ZERO, |s, p| s + *p) * (1.0 / all.len().max(1) as f64);
    let n = f.loops.first()?.iter().fold(Vec3::ZERO, |n, e| {
        let p = points(e);
        p.iter().zip(p.iter().skip(1)).fold(n, |n, (a, b)| n + (*a - mean).cross(*b - mean))
    });
    let n = n.normalized()?;
    if !mean.is_finite() || all.iter().any(|p| ((*p - mean).dot(n)).abs() > 1e-6) {
        return None;
    }
    let t = if n.x.abs() < 0.9 { Vec3::X } else { Vec3::Y };
    let u = (t - n * t.dot(n)).normalized()?;
    let v = n.cross(u).normalized()?;
    Some(b::Surface::Plane { origin: arr(mean), u_axis: arr(u), v_axis: arr(v) })
}

/// The surface the line `a`→`b` sweeps turning about the axis: a cylinder (the line along the
/// axis), a plane (square to it) or a cone (in a plane through it). A line skew to the axis
/// sweeps a hyperboloid, which has no exact form here.
fn revolved(a: Vec3, b: Vec3, origin: Vec3, axis: Vec3) -> std::result::Result<b::Surface, String> {
    let k = axis.normalized().ok_or("the axis has no direction")?;
    let foot = |p: Vec3| origin + k * (p - origin).dot(k);
    let (ra, rb) = (a - foot(a), b - foot(b));
    let along = (b - a).dot(k);
    let scale = ra.len().max(rb.len());
    if !(scale > 1e-12) {
        return Err("a line along the axis sweeps no surface".into());
    }
    if ra.cross(rb).len() > 1e-9 * scale * scale || ra.dot(rb) < 0.0 {
        return Err("not supported yet: a face revolved from a line skew to its axis or across it".into());
    }
    let x = if ra.len() >= rb.len() { ra } else { rb }.normalized().ok_or("a line on the axis")?;
    let frame = |z: Vec3| -> std::result::Result<b::Frame, String> {
        let y = z.cross(x).normalized().ok_or("frame")?;
        Ok(b::Frame { origin: arr(foot(a)), x_axis: arr(x), y_axis: arr(y) })
    };
    if along.abs() <= 1e-12 * (b - a).len() {
        let y = k.cross(x).normalized().ok_or("frame")?;
        return Ok(b::Surface::Plane { origin: arr(foot(a)), u_axis: arr(x), v_axis: arr(y) });
    }
    let slope = (rb.len() - ra.len()) / along;
    if slope.abs() <= 1e-12 {
        return Ok(b::Surface::Cylinder { frame: frame(k)?, radius: ra.len() });
    }
    // The cone widens along its z.
    let z = if slope > 0.0 { k } else { k * -1.0 };
    Ok(b::Surface::Cone { frame: frame(z)?, radius_at_origin: ra.len(), half_angle: slope.abs().det_atan() })
}

/// Whether the surface's natural normal at the probe point faces the probe's outward
/// direction (true without a probe, or where the point cannot be found on the surface).
fn outward(surface: &b::Surface, probe: Option<(Vec3, Vec3)>) -> bool {
    let Some((p, out)) = probe else { return true };
    let Ok(s) = ExactSurface::new(surface) else { return true };
    let Some((_, su, sv)) = s.project(p, None, f64::INFINITY).and_then(|uv| s.derivs(uv[0], uv[1])) else { return true };
    su.cross(sv).dot(out) >= 0.0
}

/// Below this sagitta-to-half-chord ratio an arc is the exact rational quadratic from its ends
/// and midpoint, rather than a circle about its circumcentre: the centre of an arc 12 mm long
/// with a 0.08 µm sagitta (a 225 m radius) is found to about 1e-6 mm, and the circle about it
/// would miss the arc's own ends by as much.
const FLAT_ARC: f64 = 1e-2;

/// The arc from `a` to `b` through `mid` and its interval: a circle (angle from `a`), or for a
/// flat arc one rational quadratic: the middle control point on the line from the chord's
/// midpoint through `mid`, 2 / (1 − t²) as far, weight (1 − t²) / (1 + t²), where t is the
/// sagitta over the half chord.
fn arc_curve(a: Vec3, b: Vec3, mid: Vec3) -> Result<(b::Curve, [f64; 2])> {
    let fail = || KernelError::Invalid("sew: an arc through points in line".into());
    let m = (a + b) * 0.5;
    let half = a.dist(b) / 2.0;
    let chord = (b - a).normalized().ok_or_else(fail)?;
    let bow = mid - m;
    let t = bow.len() / half;
    if half > 1e-9 && t < FLAT_ARC && bow.dot(chord).abs() <= 1e-9 * half.max(1.0) {
        let w = (1.0 - t * t) / (1.0 + t * t);
        let apex = m + bow * (2.0 / (1.0 - t * t));
        let homogeneous = vec![[a.x, a.y, a.z, 1.0], [apex.x * w, apex.y * w, apex.z * w, w], [b.x, b.y, b.z, 1.0]];
        return Ok((b::Curve::RationalSpline { knots: vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0], homogeneous }, [0.0, 1.0]));
    }
    let c = circumcentre(a, mid, b).ok_or_else(fail)?;
    let n = (mid - a).cross(b - mid).normalized().ok_or_else(fail)?;
    let x = (a - c).normalized().ok_or_else(fail)?;
    let y = n.cross(x).normalized().ok_or_else(fail)?;
    let angle = |p: Vec3| {
        let r = p - c;
        r.dot(y).det_atan2(r.dot(x)).rem_euclid(std::f64::consts::TAU)
    };
    let end = angle(b);
    if !(end > 0.0) {
        return Err(fail());
    }
    Ok((b::Curve::Circle { frame: b::Frame { origin: arr(c), x_axis: arr(x), y_axis: arr(y) }, radius: a.dist(c) }, [0.0, end]))
}

/// Sew the faces into a closed solid.
pub fn sew(faces: &[FaceSpec]) -> Result<Body> {
    let _span = solidcraft_profile::span("kernel", "sew");
    sew_impl(faces, false, None).map(|(body, _)| body)
}

/// Sew the faces into a closed solid that may touch itself: where four faces meet along a
/// straight edge (a cut-out's corner on the outline of a plate), each two of them that bound one
/// wedge of material get an edge of their own (see [`touching_sheets`]); where faces meet at a
/// point in fans joined by no edge (two caps touching at a corner), each fan gets a vertex of its
/// own; and a face whose loops meet at a vertex (a hole's corner on its face's outline) has them
/// as one loop through it (see [`join_touching_loops`]).
pub fn sew_touching(faces: &[FaceSpec]) -> Result<Body> {
    let _span = solidcraft_profile::span("kernel", "sew_touching");
    sew_impl(faces, true, None).map(|(body, _)| body)
}

/// [`sew_touching`], with the face of `faces` each face of the body was sewn from (by its place in
/// `faces`; `None` when that could not be followed): what lets the caller name the body's faces
/// by what it made each from.
pub fn sew_touching_traced(faces: &[FaceSpec]) -> Result<(Body, Option<Vec<usize>>)> {
    let _span = solidcraft_profile::span("kernel", "sew_touching");
    sew_impl(faces, true, None)
}

/// Separate boundary sheets at a shared geometric edge without moving it.
/// Optional transient sources follow only unchanged produced face identities.
/// Also reports the face each face of the body was built from (by its place in `faces`; `None`
/// when that could not be followed).
pub(crate) fn sew_touching_with_sources(faces: &[FaceSpec], sources: &[Option<crate::FaceSource>]) -> Result<(Body, Option<Vec<usize>>)> {
    if sources.len() != faces.len() {
        return Err(KernelError::Invalid("sew source alignment".into()));
    }
    sew_impl(faces, true, Some(sources))
}

type EdgeUse = (usize, usize, usize);

/// Below this angle (radians) two faces leave an edge the same way: tangent faces, ordered by
/// their curvature.
const SAME_WAY: f64 = 1e-6;

/// Where more than two faces meet along a straight edge (bodies touching along a line, or a wall
/// of no thickness), which faces bound each sheet of it (each sheet gets its own edge), and the
/// vertex fans that follow from that (see [`corner_fans`]). Only edges on planes, on the walls
/// of extruded arcs and on ruled walls are looked at.
///
/// Each sheet bounds a wedge of material, so that pieces of material meeting along an edge stay
/// apart, as SMLib keeps a solid touching itself along a line: an edge for each wedge of
/// material, the two edges sharing their end vertices. A hole touching the outline from inside
/// (tangent, or at a corner) leaves its caps an outline and a hole meeting at the edge's end, at
/// one vertex: [`join_touching_loops`] makes them one loop through it.
fn touching_sheets(faces: &[FaceSpec]) -> Result<(HashMap<EdgeUse, usize>, HashMap<Corner, usize>)> {
    let mut uses: HashMap<(Key, Key), Vec<(EdgeUse, Vec3, Vec3)>> = HashMap::new();
    for (fi, face) in faces.iter().enumerate() {
        if !matches!(face.surface, SurfSpec::Plane | SurfSpec::Extruded { .. } | SurfSpec::Ruled { .. }) {
            continue;
        }
        for (li, lp) in face.loops.iter().enumerate() {
            for (ei, e) in lp.iter().enumerate() {
                if let EdgeSpec::Line { a, b } = e {
                    let (ka, kb) = (key(*a), key(*b));
                    let k = if ka < kb { (ka, kb) } else { (kb, ka) };
                    uses.entry(k).or_default().push(((fi, li, ei), *a, *b));
                }
            }
        }
    }
    // Each contact edge's sheets: its faces in the pairs that bound a wedge of material.
    let mut sheets = HashMap::new();
    for group in uses.values().filter(|g| g.len() > 2) {
        for (sheet, pair) in edge_sheets(faces, group)?.iter().enumerate() {
            for u in pair {
                sheets.insert(*u, sheet);
            }
        }
    }
    let fans = corner_fans(faces, &sheets);
    Ok((sheets, fans))
}

/// The sheets of an edge four faces meet along, as the pairs of faces bounding each: around the
/// wedges of material between them.
///
/// Seen along the edge, each face leaves it as a curve; going round the edge, material and empty
/// wedges between them alternate. Faces are ordered by the way they leave the edge and, where
/// they leave it the same way (tangent faces), by how fast they turn from it: the order of
/// points a short way into each face, as in 2D loop chaining (`prism::tightest_left`).
fn edge_sheets(faces: &[FaceSpec], group: &[(EdgeUse, Vec3, Vec3)]) -> Result<[[EdgeUse; 2]; 2]> {
    let fail = |s: &str| KernelError::Invalid(format!("sew: {s}"));
    let (Some((_, a0, b0)), 4) = (group.first(), group.len()) else { return Err(fail("unsupported edge contact")) };
    let t = (if key(*a0) < key(*b0) { *b0 - *a0 } else { *a0 - *b0 }).normalized().ok_or_else(|| fail("a degenerate contact"))?;
    // Each face: its use, where the use starts, the way into it, its turn, its material side, and
    // the angle of the way into it from the first face's.
    let mut rays = Vec::with_capacity(4);
    let mut reference = None;
    for (u, a, b) in group {
        let face = faces.get(u.0).ok_or_else(|| fail("edge contact"))?;
        let (into, turn, ccw) = leaving(face, *u, *a, *b, t).ok_or_else(|| fail("unsupported edge contact"))?;
        let r: Vec3 = *reference.get_or_insert(into);
        let angle = r.cross(into).dot(t).det_atan2(r.dot(into)).rem_euclid(std::f64::consts::TAU);
        rays.push((*u, key(*a), turn, ccw, if angle > std::f64::consts::TAU - SAME_WAY { 0.0 } else { angle }));
    }
    rays.sort_by(|p, q| p.4.total_cmp(&q.4));
    // Faces leaving the same way, by their turn (a total order on each, which a comparison with
    // a tolerance is not).
    for i in 1..rays.len() {
        let mut j = i;
        while let (Some(p), Some(q)) = (rays.get(j.wrapping_sub(1)), rays.get(j)) {
            if q.4 - p.4 > SAME_WAY || p.2 <= q.2 {
                break;
            }
            rays.swap(j - 1, j);
            j -= 1;
        }
    }
    let rays = Ring::new(rays);
    let wedges: Vec<_> = rays.edges().collect();
    // Each wedge's faces must use the edge in opposite directions, and be told apart (faces
    // leaving the same way and turning alike lie on each other).
    let same_way = |p: f64, q: f64| {
        let gap = (q - p).rem_euclid(std::f64::consts::TAU);
        gap <= SAME_WAY || gap >= std::f64::consts::TAU - SAME_WAY
    };
    let alike = |p: f64, q: f64| (p - q).abs() <= 1e-9 * p.abs().max(q.abs()).max(1e-9);
    if wedges.iter().any(|(p, q)| p.3 == q.3 || p.1 == q.1 || (same_way(p.4, q.4) && alike(p.2, q.2))) {
        return Err(fail("ambiguous edge contact"));
    }
    let mut it = wedges.iter().filter(|(p, _)| p.3).map(|(p, q)| [p.0, q.0]);
    match (it.next(), it.next()) {
        (Some(x), Some(y)) => Ok([x, y]),
        _ => Err(fail("ambiguous edge contact")),
    }
}

/// How a face leaves the straight edge `a`→`b` it bounds (its use `u`), seen along the edge's
/// direction `t`: the way into the face square to the edge, how fast it turns from that way (its
/// curvature, positive counter-clockwise about `t`; 0 for a plane or a ruled wall), and whether
/// its material is on its counter-clockwise side. None for other faces, and for an extruded wall
/// the edge is not a ruling of.
fn leaving(face: &FaceSpec, u: EdgeUse, a: Vec3, b: Vec3, t: Vec3) -> Option<(Vec3, f64, bool)> {
    let along = (b - a).normalized()?;
    // The outward normal along the edge, and the centre of curvature (with its curvature).
    let (outward, centre) = match &face.surface {
        SurfSpec::Plane => (plane_normal(face)?, None),
        SurfSpec::Extruded { a: sa, b: sb, mid, dir } => {
            let k = dir.normalized()?;
            if along.dot(k).abs() < 1.0 - 1e-9 {
                return None;
            }
            let centre = circumcentre(*sa, *mid, *sb)?;
            let radial = |p: Vec3| {
                let r = p - centre;
                r - k * r.dot(k)
            };
            let r = radial(a);
            let (p, out) = face.probe?;
            let side = if radial(p).dot(out) < 0.0 { -1.0 } else { 1.0 };
            (r.normalized()? * side, Some((centre, 1.0 / r.len())))
        }
        // A ruled wall (a cut-out's wall across a bend, ruled between its traces on the bend's
        // two faces), standing on the edge: its normal there is square to the edge and to the way
        // the next edge leaves the edge's end into the wall, as a wall's top or bottom edge leaves
        // its upright one.
        SurfSpec::Ruled { .. } => {
            let lp = face.loops.get(u.1)?;
            let v = lp.get((u.2 + 1) % lp.len())?.start_dir()?;
            (along.cross(v - along * v.dot(along)).normalized()?, None)
        }
        _ => return None,
    };
    // A face's loops run counter-clockwise about its outward normal: it lies on their left.
    let into = outward.cross(along).normalized()?;
    let left = t.cross(into);
    let turn = match centre {
        None => 0.0,
        Some((c, curvature)) if (c - a).dot(left) > 0.0 => curvature,
        Some((_, curvature)) => -curvature,
    };
    turn.is_finite().then_some((into, turn, left.dot(outward) < 0.0))
}

/// The unit normal a planar face's outer loop runs counter-clockwise about (through its arcs'
/// midpoints and chains' control points, so that a loop of one line and one arc has one).
fn plane_normal(face: &FaceSpec) -> Option<Vec3> {
    let through = |n: Vec3, points: &[Vec3]| points.iter().zip(points.iter().skip(1)).fold(n, |n, (p, q)| n + p.cross(*q));
    let n = face.loops.first()?.iter().fold(Vec3::ZERO, |n, e| match e {
        EdgeSpec::Line { a, b } => n + a.cross(*b),
        EdgeSpec::Arc { a, b, mid } => n + a.cross(*mid) + mid.cross(*b),
        EdgeSpec::Chain { ctrl, .. } => through(n, ctrl),
        EdgeSpec::Rational(s) => through(n, &along(s)),
    });
    n.normalized()
}

/// The centre of the circle through three points; None when they are in line.
fn circumcentre(a: Vec3, b: Vec3, c: Vec3) -> Option<Vec3> {
    let (u, v) = (b - a, c - a);
    let w = u.cross(v);
    let d = 2.0 * w.dot(w);
    if !(d > 1e-300) {
        return None;
    }
    let p = a + (v.cross(w) * u.dot(u) + w.cross(u) * v.dot(v)) * (1.0 / d);
    p.is_finite().then_some(p)
}

/// A loop corner: face, loop, and the edge of the loop that starts there.
type Corner = (usize, usize, usize);

/// Where the faces meeting at a point form several fans, joined to each other by no edge (two
/// caps touching at a corner), the fan each corner there is in, from 1 for every fan past the
/// first (corners not listed are in fan 0). Each fan gets its own vertex, so that pieces of
/// material touching at a point share no vertex. Two loops of one face that meet there (a hole
/// touching the outline from inside, or another hole) are joined by the face: it lies between
/// them, from an edge of the one to an edge of the other (see [`join_touching_loops`]).
fn corner_fans(faces: &[FaceSpec], sheets: &HashMap<EdgeUse, usize>) -> HashMap<Corner, usize> {
    type EdgeId = (Key, Key, Option<Key>, usize);
    let id = |fi: usize, li: usize, ei: usize, e: &EdgeSpec| -> EdgeId {
        let (a, b) = e.ends();
        let (ka, kb) = (key(a), key(b));
        let sheet = sheets.get(&(fi, li, ei)).copied().unwrap_or(0);
        if ka <= kb { (ka, kb, e.mid_key(), sheet) } else { (kb, ka, e.mid_key(), sheet) }
    };
    // Every corner at each point, with the two edges it lies between.
    let mut at: HashMap<Key, Vec<(Corner, [EdgeId; 2])>> = HashMap::new();
    for (fi, f) in faces.iter().enumerate() {
        for (li, l) in f.loops.iter().enumerate() {
            let n = l.len();
            for (ei, e) in l.iter().enumerate() {
                let Some(prev) = l.get((ei + n - 1) % n.max(1)) else { continue };
                let p = id(fi, li, (ei + n - 1) % n.max(1), prev);
                at.entry(key(e.ends().0)).or_default().push(((fi, li, ei), [p, id(fi, li, ei, e)]));
            }
        }
    }
    let mut out = HashMap::new();
    for corners in at.values().filter(|c| c.len() > 2) {
        let mut parent: Vec<usize> = (0..corners.len()).collect();
        fn root(parent: &mut [usize], mut i: usize) -> usize {
            while let Some(&p) = parent.get(i) {
                if p == i {
                    break;
                }
                let up = parent.get(p).copied().unwrap_or(p);
                if let Some(slot) = parent.get_mut(i) {
                    *slot = up;
                }
                i = p;
            }
            i
        }
        let mut by_edge: HashMap<&EdgeId, usize> = HashMap::new();
        // The first corner of each face there, and its loop.
        let mut by_face: HashMap<usize, (usize, usize)> = HashMap::new();
        for (k, ((face, lp, _), edges)) in corners.iter().enumerate() {
            let (first_loop, first) = *by_face.entry(*face).or_insert((*lp, k));
            if first_loop != *lp {
                join(&mut parent, k, first);
            }
            for e in edges {
                match by_edge.get(e) {
                    Some(&other) => {
                        let (a, b) = (root(&mut parent, k), root(&mut parent, other));
                        if let Some(slot) = parent.get_mut(a) {
                            *slot = b;
                        }
                    }
                    None => {
                        by_edge.insert(e, k);
                    }
                }
            }
        }
        let mut fan_of_root: HashMap<usize, usize> = HashMap::new();
        for (k, (corner, _)) in corners.iter().enumerate() {
            let r = root(&mut parent, k);
            let next = fan_of_root.len();
            let fan = *fan_of_root.entry(r).or_insert(next);
            if fan > 0 {
                out.insert(*corner, fan);
            }
        }
    }
    out
}

/// The parent of `i` in a union-find forest, with path halving.
fn root(parent: &mut [usize], mut i: usize) -> usize {
    while let Some(&p) = parent.get(i) {
        if p == i {
            break;
        }
        let up = parent.get(p).copied().unwrap_or(p);
        if let Some(slot) = parent.get_mut(i) {
            *slot = up;
        }
        i = p;
    }
    i
}

fn join(parent: &mut [usize], a: usize, b: usize) {
    let (a, b) = (root(parent, a), root(parent, b));
    if let Some(slot) = parent.get_mut(a) {
        *slot = b;
    }
}

/// The faces using each edge, a face once per use.
fn edge_users(edges: usize, faces: &[PartFace]) -> Result<Vec<Vec<usize>>> {
    let mut users: Vec<Vec<usize>> = vec![Vec::new(); edges];
    for (fi, f) in faces.iter().enumerate() {
        for u in f.loops.iter().flatten() {
            users.get_mut(u.edge as usize).ok_or_else(|| KernelError::Failed("sew: edge reference".into()))?.push(fi);
        }
    }
    Ok(users)
}

/// The connected groups of faces (joined through shared edges), each ascending, and each face's
/// group.
fn components(faces: usize, users: &[Vec<usize>]) -> (Vec<Vec<usize>>, Vec<usize>) {
    let mut parent: Vec<usize> = (0..faces).collect();
    for u in users {
        for w in u.windows(2) {
            if let [a, b] = w {
                join(&mut parent, *a, *b);
            }
        }
    }
    let mut group_of_root: HashMap<usize, usize> = HashMap::new();
    let mut groups: Vec<Vec<usize>> = Vec::new();
    let mut of = vec![0; faces];
    for f in 0..faces {
        let r = root(&mut parent, f);
        let next = groups.len();
        let g = *group_of_root.entry(r).or_insert(next);
        if g == next {
            groups.push(Vec::new());
        }
        if let (Some(group), Some(slot)) = (groups.get_mut(g), of.get_mut(f)) {
            group.push(f);
            *slot = g;
        }
    }
    (groups, of)
}

/// A contact's edge sheets can end in separate vertex fans: each fan gets its own vertex at the
/// same point, so that every vertex of the boundary is a manifold one. A fan is the faces round
/// the vertex joined through the edges that end there.
fn split_vertex_fans(vertices: &mut Vec<[f64; 3]>, edges: &mut [PartEdge], faces: &[PartFace]) -> Result<()> {
    let users = edge_users(edges.len(), faces)?;
    let mut at: Vec<Vec<usize>> = vec![Vec::new(); vertices.len()];
    for (e, edge) in edges.iter().enumerate() {
        for v in edge.vertices {
            if let Some(list) = at.get_mut(v as usize)
                && list.last() != Some(&e)
            {
                list.push(e);
            }
        }
    }
    for (v, incident) in at.iter().enumerate() {
        // Faces round the vertex, joined by each incident edge.
        let mut parent: HashMap<usize, usize> = HashMap::new();
        let mut local: Vec<usize> = Vec::new();
        let mut index = |f: usize, local: &mut Vec<usize>| -> usize {
            *parent.entry(f).or_insert_with(|| {
                local.push(local.len());
                local.len() - 1
            })
        };
        let mut edge_face = Vec::with_capacity(incident.len());
        for &e in incident {
            let fs: Vec<usize> = users.get(e).map(|u| u.iter().map(|f| index(*f, &mut local)).collect()).unwrap_or_default();
            for w in fs.windows(2) {
                if let [a, b] = w {
                    join(&mut local, *a, *b);
                }
            }
            edge_face.push((e, fs.first().copied()));
        }
        let mut fan_of_root: HashMap<usize, u32> = HashMap::new();
        for (e, f) in edge_face {
            let Some(f) = f else { continue };
            let r = root(&mut local, f);
            let fan = match fan_of_root.get(&r) {
                Some(fan) => *fan,
                None => {
                    // The first fan keeps the vertex; each other gets a copy.
                    let fan = if fan_of_root.is_empty() {
                        v as u32
                    } else {
                        let p = vertices.get(v).copied().ok_or_else(|| KernelError::Failed("sew: vertex".into()))?;
                        vertices.push(p);
                        u32::try_from(vertices.len() - 1).map_err(|_| KernelError::Invalid("sew: vertex budget exceeded".into()))?
                    };
                    fan_of_root.insert(r, fan);
                    fan
                }
            };
            if let Some(edge) = edges.get_mut(e) {
                for end in &mut edge.vertices {
                    if *end as usize == v {
                        *end = fan;
                    }
                }
            }
        }
    }
    Ok(())
}

fn sew_impl(faces: &[FaceSpec], touching: bool, sources: Option<&[Option<crate::FaceSource>]>) -> Result<(Body, Option<Vec<usize>>)> {
    if faces.len() < 4 || faces.len() > 200_000 {
        return Err(KernelError::Invalid("a solid needs 4…200000 faces".into()));
    }
    let mut edge_uses = 0usize;
    for f in faces {
        for l in &f.loops {
            edge_uses = edge_uses.saturating_add(l.len().max(1));
            if edge_uses > 500_000 {
                return Err(KernelError::Invalid("sew: edge budget exceeded".into()));
            }
        }
    }
    let welded = welded(faces);
    let faces = welded.as_deref().unwrap_or(faces);
    let (mut lo, mut hi) =
        (Vec3::new(f64::INFINITY, f64::INFINITY, f64::INFINITY), Vec3::new(f64::NEG_INFINITY, f64::NEG_INFINITY, f64::NEG_INFINITY));
    let mut shortest = f64::INFINITY;
    for f in faces {
        for l in &f.loops {
            if l.is_empty() {
                return Err(KernelError::Invalid("sew: an empty loop".into()));
            }
            for e in l {
                let (a, b) = e.ends();
                // Ends that weld to one vertex make an edge of no length.
                if !e.valid() || !a.is_finite() || !b.is_finite() || a.dist(b) < 1e-9 || key(a) == key(b) {
                    return Err(KernelError::Invalid("sew: a degenerate edge".into()));
                }
                lo = lo.min(a).min(b);
                hi = hi.max(a).max(b);
                let length = match e {
                    EdgeSpec::Line { .. } => a.dist(b),
                    EdgeSpec::Arc { mid, .. } => a.dist(*mid) + mid.dist(b),
                    EdgeSpec::Chain { .. } | EdgeSpec::Rational(_) => f64::INFINITY,
                };
                shortest = shortest.min(length);
            }
        }
    }
    // The record's working tolerance: 10⁻⁶ of the solid's size, at least 10⁻⁵ mm (the tolerance
    // of a fitted face, `fill::face_tolerance`). SMLib's check holds an edge to its zone, half
    // the record's tolerance, so an edge whose ends lie nearer than that fails it (a cut's outline
    // that runs a hair inside a sheet's edge leaves one, #23744). Where a line or an arc is that
    // short (an arc no longer than its two chords through its middle), the record is as fine as
    // that edge, though never finer than 10⁻⁵ mm.
    let tol = (lo.dist(hi) * 1e-6).max(1e-5);
    let tol = if shortest * 2.0 < tol { shortest.max(1e-5) } else { tol };
    guard("sew", || {
        // Separate fans at a point only where contact is expected (as for edge sheets); a plain
        // sew refuses bodies touching at a vertex.
        let (sheets, fans) = if touching { touching_sheets(faces)? } else { (HashMap::new(), HashMap::new()) };
        let fan = |c: Corner| fans.get(&c).copied().unwrap_or(0);
        let mut built = Builder::default();
        let mut parts: Vec<Vec<Vec<PartUse>>> = Vec::with_capacity(faces.len());
        for (fi, f) in faces.iter().enumerate() {
            let mut loops = Vec::with_capacity(f.loops.len());
            for (li, l) in f.loops.iter().enumerate() {
                let n = l.len().max(1);
                let mut uses = Vec::with_capacity(l.len());
                for (ei, e) in l.iter().enumerate() {
                    let sheet = sheets.get(&(fi, li, ei)).copied().unwrap_or(0);
                    let (edge, forward) = built.edge(e, sheet, (fan((fi, li, ei)), fan((fi, li, (ei + 1) % n))))?;
                    uses.push(PartUse { edge, forward, given: None });
                }
                loops.push(uses);
            }
            parts.push(loops);
        }
        let mut out: Vec<PartFace> = Vec::with_capacity(faces.len());
        for (fi, (f, mut loops)) in faces.iter().zip(parts).enumerate() {
            let (surface, forward) = built.surface(fi, f, &mut loops, tol)?;
            out.push(PartFace { surface, forward, loops });
        }
        let Builder { mut vertices, mut edges, .. } = built;
        let users = edge_users(edges.len(), &out)?;
        if !sheets.is_empty() && components(out.len(), &users).0.len() > 1 {
            return Err(KernelError::Invalid("sew: bodies touch only along an edge".into()));
        }
        if !sheets.is_empty() {
            split_vertex_fans(&mut vertices, &mut edges, &out)?;
        }
        join_touching_loops(&mut out, &edges)?;
        // Each edge bounds two faces, and separate bodies share no vertex.
        if users.iter().any(|u| u.len() > 2) {
            return Err(KernelError::Invalid("sew: nonmanifold edge contact".into()));
        }
        if users.iter().any(|u| u.len() != 2) {
            return Err(KernelError::Invalid("sew: the faces do not close".into()));
        }
        let (groups, group_of) = components(out.len(), &users);
        if groups.len() > b::MAX_SHELLS {
            return Err(KernelError::Invalid("sew: component budget exceeded".into()));
        }
        let mut vertex_group: Vec<Option<usize>> = vec![None; vertices.len()];
        for (e, edge) in edges.iter().enumerate() {
            let Some(&g) = users.get(e).and_then(|u| u.first()).and_then(|f| group_of.get(*f)) else { continue };
            for v in edge.vertices {
                let slot = vertex_group.get_mut(v as usize).ok_or_else(|| KernelError::Failed("sew: vertex reference".into()))?;
                if slot.is_some_and(|other| other != g) {
                    return Err(KernelError::Invalid("sew: bodies touch only at a vertex".into()));
                }
                *slot = Some(g);
            }
        }
        let made = assemble(Parts { vertices, edges, faces: out, tolerance: tol }, true)?;
        let smlib = solidcraft_profile::scope("kernel", "sew.smlib_from_record", || solidcraft_smlib::Brep::from_record(&made.brep, true))
            .map_err(|e| crate::smlib_error("sew: SMLib", e))?;
        let (body, order) = crate::native::body_from_smlib_ordered(&smlib)?;
        // The face of `faces` each face of the body was built from: record face `c` is SMLib's
        // face `c`, which the order places in the body.
        let from = order.and_then(|o| {
            let mut from = vec![None; body.face_count()];
            for (spec, &c) in made.faces.iter().enumerate() {
                let j = if o.faces.is_empty() { c } else { *o.faces.get(c)? };
                *from.get_mut(j)? = Some(spec);
            }
            from.into_iter().collect::<Option<Vec<usize>>>()
        });
        let mapped = sources.map(|s| {
            let mapped: Vec<Option<crate::FaceSource>> = match &from {
                Some(from) => from.iter().map(|i| s.get(*i).cloned().flatten()).collect(),
                None => vec![None; body.face_count()],
            };
            Arc::new(mapped)
        });
        Ok((body.with_face_sources(mapped), from))
    })
}

/// Sentinel index for linked-list ends and unshared vertices inside [`join_touching_loops`].
const NO_LOOP_NODE: usize = usize::MAX;

struct LoopMergeNode {
    part_use: Option<PartUse>,
    vid: usize,
    prev: usize,
    next: usize,
    s_next: usize,
}

/// Advance `vert_head[vid]` past any loop `<= a` or already merged (`!active[li]`), pushing the
/// next active loop `> a` (if any) into `heap`.
fn push_next_active_loop(
    vid: usize,
    a: usize,
    active: &[bool],
    vert_loops: &[Vec<usize>],
    vert_head: &mut [usize],
    heap: &mut BinaryHeap<Reverse<(usize, usize)>>,
) {
    let (Some(h_slot), Some(vloops)) = (vert_head.get_mut(vid), vert_loops.get(vid)) else { return };
    while let Some(&li) = vloops.get(*h_slot) {
        if li <= a || !active.get(li).copied().unwrap_or(false) {
            *h_slot += 1;
        } else {
            heap.push(Reverse((li, vid)));
            return;
        }
    }
}

/// Register shared vertex `vid` in `a`'s frontier heap at most once (`vert_in_a[vid] == stamp`).
fn register_vert_in_frontier(
    vid: usize,
    a: usize,
    stamp: usize,
    active: &[bool],
    vert_loops: &[Vec<usize>],
    vert_head: &mut [usize],
    vert_in_a: &mut [usize],
    heap: &mut BinaryHeap<Reverse<(usize, usize)>>,
) {
    let Some(seen) = vert_in_a.get_mut(vid) else { return };
    if *seen == stamp {
        return;
    }
    *seen = stamp;
    push_next_active_loop(vid, a, active, vert_loops, vert_head, heap);
}

/// Each face's loops that meet at a vertex as one loop through it twice: the first loop up to the
/// vertex, the other from the vertex round to it again, then the rest of the first. That is how
/// SMLib keeps a face whose hole touches its outline, or whose holes touch each other, at a
/// corner: a face's loops share no vertex (SMLib's face tests 38 and 39), and two vertices at
/// one point are one (test 32). Each loop keeps its direction, so the joined loop keeps the face
/// on its left, and the outer loop stays first.
fn join_touching_loops(faces: &mut [PartFace], edges: &[PartEdge]) -> Result<()> {
    let start = |u: &PartUse| -> Result<u32> {
        let e = edges.get(u.edge as usize).ok_or_else(|| KernelError::Failed("sew: edge reference".into()))?;
        Ok(if u.forward { e.vertices[0] } else { e.vertices[1] })
    };
    for f in faces {
        if f.loops.len() <= 1 {
            for u in f.loops.iter().flatten() {
                start(u)?;
            }
            continue;
        }
        // Single pass over the face's edges: checks whether any vertex is shared across distinct
        // loops (fast path for a perforated plate's thousands of disjoint holes) while indexing
        // only the vertices that actually appear in 2+ loops.
        let total_uses: usize = f.loops.iter().map(Vec::len).sum();
        let mut first: HashMap<u32, usize> = HashMap::with_capacity(total_uses);
        let mut shared_vid: HashMap<u32, usize> = HashMap::new();
        let mut vert_loops: Vec<Vec<usize>> = Vec::new();
        for (li, l) in f.loops.iter().enumerate() {
            for u in l {
                let v = start(u)?;
                match first.entry(v) {
                    Entry::Vacant(e) => {
                        e.insert(li);
                    }
                    Entry::Occupied(e) => {
                        let first_li = *e.get();
                        if first_li != li {
                            let vid = *shared_vid.entry(v).or_insert_with(|| {
                                let id = vert_loops.len();
                                vert_loops.push(vec![first_li]);
                                id
                            });
                            if let Some(list) = vert_loops.get_mut(vid)
                                && list.last().copied() != Some(li)
                            {
                                list.push(li);
                            }
                        }
                    }
                }
            }
        }
        if vert_loops.is_empty() {
            continue;
        }

        let num_loops = f.loops.len();
        let num_shared = vert_loops.len();
        let mut loop_shared_vids: Vec<Vec<usize>> = vec![Vec::new(); num_loops];
        for (vid, loops_at_v) in vert_loops.iter().enumerate() {
            for &li in loops_at_v {
                if let Some(slot) = loop_shared_vids.get_mut(li) {
                    slot.push(vid);
                }
            }
        }

        let mut active = vec![true; num_loops];
        let mut vert_head = vec![0usize; num_shared];
        let mut vert_in_a = vec![0usize; num_shared];
        let mut heap: BinaryHeap<Reverse<(usize, usize)>> = BinaryHeap::new();
        let mut lb_first_shared_pos = vec![NO_LOOP_NODE; num_shared];
        let mut lb_touched_vids: Vec<usize> = Vec::new();
        let mut lb_shared_nodes: Vec<usize> = Vec::new();
        let mut nodes: Vec<LoopMergeNode> = Vec::new();

        // Exact lexicographic merge-order invariant:
        // Original loop indices `0..num_loops` preserve the relative order of all remaining active
        // loops across any sequence of removals. When all active loops `b > a` touching `a` (directly
        // or transitively) have been merged into `a`, no active loop `x <= a` can share a vertex with
        // any other active loop: if a newly absorbed `b > a` had shared a vertex with some earlier
        // active `x < a`, then `b` would already have been merged into `x` when the outer scan was
        // at `x`. Therefore `a` advances monotonically `0..num_loops`, and for each active `a` the
        // min-heap yields the exact smallest active `b > a` touching the current merged loop `a`.
        for a in 0..num_loops {
            if !active.get(a).copied().unwrap_or(false) || loop_shared_vids.get(a).is_none_or(Vec::is_empty) {
                continue;
            }
            let stamp = a + 1;
            heap.clear();
            if let Some(vids) = loop_shared_vids.get(a) {
                for &vid in vids {
                    register_vert_in_frontier(vid, a, stamp, &active, &vert_loops, &mut vert_head, &mut vert_in_a, &mut heap);
                }
            }

            let mut merged_any = false;
            let mut head = NO_LOOP_NODE;
            let mut s_head = NO_LOOP_NODE;

            while let Some(Reverse((b, vid))) = heap.pop() {
                if !active.get(b).copied().unwrap_or(false) {
                    push_next_active_loop(vid, a, &active, &vert_loops, &mut vert_head, &mut heap);
                    continue;
                }
                if let Some(slot) = active.get_mut(b) {
                    *slot = false;
                }
                push_next_active_loop(vid, a, &active, &vert_loops, &mut vert_head, &mut heap);

                if !merged_any {
                    merged_any = true;
                    nodes.clear();
                    let la = f.loops.get_mut(a).map(std::mem::take).unwrap_or_default();
                    let len_a = la.len();
                    let mut prev_s = NO_LOOP_NODE;
                    for (ia, u) in la.into_iter().enumerate() {
                        let v = start(&u)?;
                        let nvid = shared_vid.get(&v).copied().unwrap_or(NO_LOOP_NODE);
                        nodes.push(LoopMergeNode {
                            part_use: Some(u),
                            vid: nvid,
                            prev: if ia == 0 { NO_LOOP_NODE } else { ia - 1 },
                            next: if ia + 1 == len_a { NO_LOOP_NODE } else { ia + 1 },
                            s_next: NO_LOOP_NODE,
                        });
                        if nvid != NO_LOOP_NODE {
                            if prev_s == NO_LOOP_NODE {
                                s_head = ia;
                            } else if let Some(pn) = nodes.get_mut(prev_s) {
                                pn.s_next = ia;
                            }
                            prev_s = ia;
                        }
                    }
                    if len_a > 0 {
                        head = 0;
                    }
                }

                let lb = f.loops.get_mut(b).map(std::mem::take).unwrap_or_default();
                let len_b = lb.len();
                if len_b == 0 {
                    continue;
                }
                let base = nodes.len();
                lb_shared_nodes.clear();
                lb_touched_vids.clear();
                for (ib, u) in lb.into_iter().enumerate() {
                    let v = start(&u)?;
                    let nvid = shared_vid.get(&v).copied().unwrap_or(NO_LOOP_NODE);
                    let idx = base + ib;
                    nodes.push(LoopMergeNode {
                        part_use: Some(u),
                        vid: nvid,
                        prev: if ib == 0 { NO_LOOP_NODE } else { idx - 1 },
                        next: if ib + 1 == len_b { NO_LOOP_NODE } else { idx + 1 },
                        s_next: NO_LOOP_NODE,
                    });
                    if nvid != NO_LOOP_NODE {
                        let pos = lb_shared_nodes.len();
                        lb_shared_nodes.push(idx);
                        if let Some(slot) = lb_first_shared_pos.get_mut(nvid)
                            && *slot == NO_LOOP_NODE
                        {
                            *slot = pos;
                            lb_touched_vids.push(nvid);
                        }
                    }
                }

                // Walk only shared-vertex nodes of `la` in its current order to find the exact
                // smallest `(ia, ib)` pair, lazily unlinking vertices with no remaining active
                // loops `> a`.
                let mut s_prev = NO_LOOP_NODE;
                let mut cur = s_head;
                let mut found: Option<(usize, usize)> = None;
                while cur != NO_LOOP_NODE {
                    let Some(node) = nodes.get(cur) else {
                        return Err(KernelError::Failed("sew: loop splice".into()));
                    };
                    let nvid = node.vid;
                    let next_s = node.s_next;
                    let pos = lb_first_shared_pos.get(nvid).copied().unwrap_or(NO_LOOP_NODE);
                    if pos != NO_LOOP_NODE {
                        found = Some((cur, pos));
                        break;
                    }
                    if let (Some(h_slot), Some(vloops)) = (vert_head.get_mut(nvid), vert_loops.get(nvid)) {
                        while let Some(&li) = vloops.get(*h_slot) {
                            if li <= a || !active.get(li).copied().unwrap_or(false) {
                                *h_slot += 1;
                            } else {
                                break;
                            }
                        }
                        if *h_slot >= vloops.len() {
                            if s_prev == NO_LOOP_NODE {
                                s_head = next_s;
                            } else if let Some(pn) = nodes.get_mut(s_prev) {
                                pn.s_next = next_s;
                            }
                            cur = next_s;
                            continue;
                        }
                    }
                    s_prev = cur;
                    cur = next_s;
                }

                for &tvid in &lb_touched_vids {
                    if let Some(slot) = lb_first_shared_pos.get_mut(tvid) {
                        *slot = NO_LOOP_NODE;
                    }
                }

                let Some((curr_a, pos)) = found else {
                    return Err(KernelError::Failed("sew: loop splice".into()));
                };
                let Some(&b_first) = lb_shared_nodes.get(pos) else {
                    return Err(KernelError::Failed("sew: loop splice".into()));
                };
                let ib = b_first.saturating_sub(base);
                let tail_b = base + len_b - 1;
                let b_last = if ib == 0 { tail_b } else { b_first - 1 };

                // Splice rotated `lb` (`lb[ib..] ++ lb[..ib]`) into `la` right before `curr_a`.
                if ib > 0 {
                    if let Some(tn) = nodes.get_mut(tail_b) {
                        tn.next = base;
                    }
                    if let Some(hn) = nodes.get_mut(base) {
                        hn.prev = tail_b;
                    }
                }
                let prev_a = nodes.get(curr_a).map_or(NO_LOOP_NODE, |n| n.prev);
                if let Some(bf) = nodes.get_mut(b_first) {
                    bf.prev = prev_a;
                }
                if prev_a == NO_LOOP_NODE {
                    head = b_first;
                } else if let Some(pa) = nodes.get_mut(prev_a) {
                    pa.next = b_first;
                }
                if let Some(bl) = nodes.get_mut(b_last) {
                    bl.next = curr_a;
                }
                if let Some(ca) = nodes.get_mut(curr_a) {
                    ca.prev = b_last;
                }

                // Splice rotated `lb`'s shared nodes into `la`'s shared-only list before `curr_a`.
                let k = lb_shared_nodes.len();
                for pair in lb_shared_nodes.windows(2) {
                    if let [from, to] = *pair
                        && let Some(fn_node) = nodes.get_mut(from)
                    {
                        fn_node.s_next = to;
                    }
                }
                if pos > 0
                    && let (Some(&last_s), Some(&first_s)) = (lb_shared_nodes.last(), lb_shared_nodes.first())
                    && let Some(ln) = nodes.get_mut(last_s)
                {
                    ln.s_next = first_s;
                }
                let b_s_first = b_first;
                let b_s_last = if pos == 0 {
                    lb_shared_nodes.get(k.saturating_sub(1)).copied().unwrap_or(b_first)
                } else {
                    lb_shared_nodes.get(pos - 1).copied().unwrap_or(b_first)
                };
                if s_prev == NO_LOOP_NODE {
                    s_head = b_s_first;
                } else if let Some(sp) = nodes.get_mut(s_prev) {
                    sp.s_next = b_s_first;
                }
                if let Some(bsl) = nodes.get_mut(b_s_last) {
                    bsl.s_next = curr_a;
                }

                if let Some(b_vids) = loop_shared_vids.get(b) {
                    for &b_vid in b_vids {
                        register_vert_in_frontier(b_vid, a, stamp, &active, &vert_loops, &mut vert_head, &mut vert_in_a, &mut heap);
                    }
                }
            }

            if merged_any {
                let mut out_loop = Vec::with_capacity(nodes.len());
                let mut cur = head;
                while cur != NO_LOOP_NODE {
                    let Some(node) = nodes.get_mut(cur) else {
                        return Err(KernelError::Failed("sew: loop splice".into()));
                    };
                    if let Some(u) = node.part_use.take() {
                        out_loop.push(u);
                    }
                    cur = node.next;
                }
                if let Some(slot) = f.loops.get_mut(a) {
                    *slot = out_loop;
                }
            }
        }

        let mut keep_idx = 0usize;
        f.loops.retain(|_| {
            let keep = active.get(keep_idx).copied().unwrap_or(false);
            keep_idx += 1;
            keep
        });
    }
    Ok(())
}

/// One face to [`assemble`].
pub(crate) struct PartFace {
    pub surface: b::Surface,
    /// The surface's natural normal points out of the material (on a sheet: to its front).
    pub forward: bool,
    /// The loops, counter-clockwise about the face's outward normal, the outer one first.
    pub loops: Vec<Vec<PartUse>>,
}

/// One use of an edge in a loop: whether the loop runs along it, and its exact pcurve where the
/// caller holds one (on the edge's interval, in its direction).
pub(crate) struct PartUse {
    pub edge: u32,
    pub forward: bool,
    pub given: Option<Curve2>,
}

pub(crate) struct PartEdge {
    pub curve: b::Curve,
    /// The NURBS form the edge is parameterised on, as a record edge keeps it
    /// ([`b::Edge::nurbs`]): given, `interval` is on it and `curve` only says what the edge is,
    /// so an edge taken from a record goes back as that same edge.
    pub nurbs: Option<b::Curve>,
    pub interval: [f64; 2],
    pub vertices: [u32; 2],
}

/// Faces on shared edges and vertices, to be made a record; `tolerance` is every vertex's and
/// edge's, and the record's.
pub(crate) struct Parts {
    pub vertices: Vec<[f64; 3]>,
    pub edges: Vec<PartEdge>,
    pub faces: Vec<PartFace>,
    pub tolerance: f64,
}

/// An assembled record, with the canonical index of each face of the parts and of each edge
/// (`None` for an edge no face uses).
pub(crate) struct Assembled {
    pub brep: b::Brep,
    pub faces: Vec<usize>,
    pub edges: Vec<Option<usize>>,
}

/// Turns coaxial cylinder, cone, sphere and torus faces that share a circle edge onto one quarter
/// grid so that each shared circle's NURBS form has an exact linear pcurve on every coaxial face
/// it bounds (#21829). Faces with caller-supplied pcurves or non-turnable surfaces act as fixed
/// anchors; among all-turnable groups, prefers a member's frame that keeps every face in the
/// group within four quarters.
fn align_coaxial_frames(faces: &mut [PartFace], edges: &[PartEdge], tol: f64) {
    let nf = faces.len();
    let face_frames: Vec<Option<b::Frame>> = faces.iter().map(|f| solidcraft_kernel_services::brep::form::frame_of(&f.surface)).collect();
    let mut given_on = vec![false; edges.len()];
    for u in faces.iter().flat_map(|f| f.loops.iter().flatten()).filter(|u| u.given.is_some()) {
        if let Some(slot) = given_on.get_mut(u.edge as usize) {
            *slot = true;
        }
    }
    let turnable: Vec<bool> = faces
        .iter()
        .map(|f| {
            matches!(f.surface, b::Surface::Cylinder { .. } | b::Surface::Cone { .. } | b::Surface::Sphere { .. } | b::Surface::Torus { .. })
                && f.loops.iter().flatten().all(|u| u.given.is_none())
        })
        .collect();
    let mut edge_faces: Vec<Vec<usize>> = vec![Vec::new(); edges.len()];
    for (fi, f) in faces.iter().enumerate() {
        if face_frames[fi].is_none() {
            continue;
        }
        for u in f.loops.iter().flatten() {
            if let Some(slot) = edge_faces.get_mut(u.edge as usize)
                && !slot.contains(&fi)
            {
                slot.push(fi);
            }
        }
    }
    let mut parent: Vec<usize> = (0..nf).collect();
    for ((e, &given), users) in edges.iter().zip(&given_on).zip(&edge_faces) {
        if e.nurbs.is_some() || given || users.len() < 2 || !matches!(e.curve, b::Curve::Circle { .. }) {
            continue;
        }
        let coaxial: Vec<usize> = users
            .iter()
            .copied()
            .filter(|&fi| {
                face_frames[fi].as_ref().is_some_and(|fr| solidcraft_kernel_services::brep::form::on_frame(&e.curve, e.interval, fr, tol).is_some())
            })
            .collect();
        if let Some(&first) = coaxial.first() {
            for &other in coaxial.iter().skip(1) {
                join(&mut parent, first, other);
            }
        }
    }
    let mut groups: Vec<Vec<usize>> = vec![Vec::new(); nf];
    for (fi, frame) in face_frames.iter().enumerate() {
        if frame.is_some() {
            let r = root(&mut parent, fi);
            groups[r].push(fi);
        }
    }
    for g in &groups {
        if g.len() < 2 {
            continue;
        }
        let fits = |ref_frame: &b::Frame| -> bool {
            g.iter().all(|&fj| {
                if !turnable[fj] {
                    return true;
                }
                let f = &faces[fj];
                let Some(aligned) = solidcraft_kernel_services::brep::form::aligned_to_frame(&f.surface, ref_frame, tol) else {
                    return false;
                };
                let boundary: Vec<Vec<(&b::Curve, [f64; 2], bool)>> = f
                    .loops
                    .iter()
                    .map(|l| {
                        let edge_of = |u: &PartUse, forward: bool| edges.get(u.edge as usize).map(|edge| (&edge.curve, edge.interval, forward));
                        if f.forward {
                            l.iter().filter_map(|u| edge_of(u, u.forward)).collect()
                        } else {
                            l.iter().rev().filter_map(|u| edge_of(u, !u.forward)).collect()
                        }
                    })
                    .collect();
                solidcore_ops::eval_surface::extent(&aligned, &boundary, tol)
                    .ok()
                    .flatten()
                    .and_then(|ex| solidcraft_kernel_services::brep::form::turn_quarters(&aligned, ex, 0.0))
                    .is_some_and(|q| q <= 4)
            })
        };
        let anchor = g
            .iter()
            .copied()
            .find(|&fi| !turnable[fi])
            .and_then(|fi| face_frames[fi].as_ref())
            .or_else(|| g.iter().filter_map(|&fi| face_frames[fi].as_ref()).find(|fr| fits(fr)))
            .or_else(|| g.iter().find_map(|&fi| face_frames[fi].as_ref()));
        let Some(ref_frame) = anchor else { continue };
        for &fj in g {
            if turnable[fj]
                && let Some(aligned) = solidcraft_kernel_services::brep::form::aligned_to_frame(&faces[fj].surface, ref_frame, tol)
            {
                faces[fj].surface = aligned;
            }
        }
    }
}

/// The fewest faces worked out beside each other rather than one after another: on a smaller body
/// starting the threads costs as much as it saves.
const FACES_BESIDE: usize = 256;

/// The most threads a body's faces are shared over, as the other kernel jobs' are.
const FACE_THREADS: usize = 16;

/// A face put on its NURBS form: its loops' pcurves there, its parameter box and the form (`None`
/// where the surface is its own).
struct OnForm {
    pcurves: Vec<Vec<Curve2>>,
    domain: [[f64; 2]; 2],
    form: Option<b::Surface>,
}

/// `f` of every item, in the items' order, or the error of the first that fails: what working
/// them out one after another gives. From [`FACES_BESIDE`] items on they are worked out on
/// threads, as each stands on its own (a perforated sheet has two walls for every round hole).
fn each_in_order<T: Sync, R: Send>(items: &[T], f: impl Fn(&T) -> Result<R> + Sync) -> Result<Vec<R>> {
    if items.len() < FACES_BESIDE {
        return items.iter().map(f).collect();
    }
    crate::par::map_on_threads(items, FACE_THREADS, f)
        .into_iter()
        .enumerate()
        .map(|(i, r)| r.unwrap_or_else(|| Err(KernelError::Internal(format!("sew: face {i} was not worked out")))))
        .collect()
}

/// The schema 4 record of `parts`: each face its pcurves (the caller's exact ones where given,
/// else `pcurve::pcurves`) and parameter box; the faces grouped into shells through shared edges;
/// closed shells (every edge used twice in them) enclosing material, or a cavity where the
/// faces' outward normals enclose negative volume, each cavity in the solid around it; open
/// shells (sheets) in the infinite region; everything in canonical order and validated.
/// `solid`: every shell must be closed.
pub(crate) fn assemble(parts: Parts, solid: bool) -> Result<Assembled> {
    let _span = solidcraft_profile::span("kernel", "assemble");
    let fail = |m: String| KernelError::Invalid(format!("sew: {m}"));
    let Parts { vertices, edges, mut faces, tolerance: tol } = parts;
    let nf = faces.len();
    if nf == 0 {
        return Err(fail("no faces".into()));
    }
    // Faces sharing a circle edge about the same axis must share one quarter grid so the edge's
    // NURBS form has an exact linear pcurve on every coaxial face it bounds (#21829).
    align_coaxial_frames(&mut faces, &edges, tol);
    // The loops as the record keeps them: relative to the surface's natural normal.
    let loops: Vec<Vec<Vec<(u32, bool, Option<&Curve2>)>>> = faces
        .iter()
        .map(|f| {
            f.loops
                .iter()
                .map(|l| {
                    if f.forward {
                        l.iter().map(|u| (u.edge, u.forward, u.given.as_ref())).collect()
                    } else {
                        l.iter().rev().map(|u| (u.edge, !u.forward, u.given.as_ref())).collect()
                    }
                })
                .collect()
        })
        .collect();
    // Every circle and ellipse edge on its NURBS form (an edge the caller gave a pcurve for keeps
    // the parameter that pcurve is on).
    let given_on: Vec<bool> = {
        let mut g = vec![false; edges.len()];
        for u in faces.iter().flat_map(|f| f.loops.iter().flatten()).filter(|u| u.given.is_some()) {
            if let Some(slot) = g.get_mut(u.edge as usize) {
                *slot = true;
            }
        }
        g
    };
    // Each edge's label and NURBS form (`form::edge`): a circle about a revolved face's axis on
    // that face's frame, so its form lies on the face's quarter grid; an edge given with its form
    // keeps it, and an edge the caller gave a pcurve for keeps the parameter that pcurve is on.
    let mut frames_of: Vec<Vec<b::Frame>> = vec![Vec::new(); edges.len()];
    for f in &faces {
        let Some(frame) = solidcraft_kernel_services::brep::form::frame_of(&f.surface) else { continue };
        for u in f.loops.iter().flatten() {
            if let Some(slot) = frames_of.get_mut(u.edge as usize) {
                slot.push(frame.clone());
            }
        }
    }
    let edge_forms = solidcraft_profile::span("kernel", "sew.edge_forms");
    let mut labels: Vec<(b::Curve, [f64; 2])> = Vec::with_capacity(edges.len());
    let mut forms: Vec<Option<(b::Curve, [f64; 2])>> = Vec::with_capacity(edges.len());
    for ((e, frames), given) in edges.iter().zip(&frames_of).zip(&given_on) {
        if let Some(form) = e.nurbs.as_ref() {
            let on_label = solidcore_ops::label::curve_interval(&e.curve, Some(form), e.interval)
                .ok_or_else(|| fail("an edge's NURBS form does not evaluate".into()))?;
            labels.push((e.curve.clone(), on_label));
            forms.push(Some((form.clone(), e.interval)));
            continue;
        }
        if *given {
            labels.push((e.curve.clone(), e.interval));
            forms.push(None);
            continue;
        }
        let (label, interval, form) = solidcraft_kernel_services::brep::form::edge(&e.curve, e.interval, frames.iter(), tol)
            .ok_or_else(|| fail("an arc of more than one turn".into()))?;
        labels.push((label, interval));
        forms.push(form);
    }
    // Each face on its NURBS form: a cylinder, cone, sphere or torus over the extent its label's
    // pcurves give, then every pcurve again on the forms, exactly.
    drop(edge_forms);
    let face_pcurves = solidcraft_profile::span("kernel", "sew.face_pcurves");
    let on_form = |fi: usize, f: &PartFace, ls: &[Vec<(u32, bool, Option<&Curve2>)>]| -> Result<OnForm> {
        let failed = |e: pcurve::Error| KernelError::Failed(format!("sew: face {fi}: {e}"));
        // Edges folded across a bend: B-spline edges with no given pcurve on a cylinder or cone.
        let folded_on = |form: Option<&b::Surface>| -> Vec<(u32, Curve2)> {
            ls.iter()
                .flatten()
                .filter(|(_, _, given)| given.is_none())
                .filter_map(|&(e, _, _)| {
                    let edge = edges.get(e as usize)?;
                    let _span = solidcraft_profile::span("kernel", "sew.folded_pcurve");
                    Some((e, pcurve::folded_pcurve(&f.surface, form, &edge.curve, edge.interval)?))
                })
                .collect()
        };
        // A cylinder, cone, sphere or torus on its NURBS form, over the extent of its boundary on
        // its label.
        let form = match f.surface {
            b::Surface::Cylinder { .. } | b::Surface::Cone { .. } | b::Surface::Sphere { .. } | b::Surface::Torus { .. } => {
                let boundary: Vec<Vec<(&b::Curve, [f64; 2], bool)>> = ls
                    .iter()
                    .map(|l| l.iter().filter_map(|&(e, forward, _)| labels.get(e as usize).map(|(c, i)| (c, *i, forward))).collect())
                    .collect();
                let extent = solidcore_ops::eval_surface::extent(&f.surface, &boundary, tol)
                    .map_err(|e| fail(format!("face {fi}: {e}")))?
                    .ok_or_else(|| fail(format!("face {fi}: its boundary is not on its surface")))?;
                Some(
                    solidcraft_kernel_services::brep::form::surface(&f.surface, extent)
                        .ok_or_else(|| fail(format!("face {fi}: more than one turn")))?,
                )
            }
            _ => None,
        };
        let (form, form_box) = match form {
            Some((s, d)) => (Some(s), Some(d)),
            None => (None, None),
        };
        let on = form.as_ref().unwrap_or(&f.surface);
        let folded_form = if form.is_some() { folded_on(form.as_ref()) } else { Vec::new() };
        let pc = pcurve::pcurves_within(on, &uses_of(&edges, &forms, ls, &folded_form, tol)?, tol, form_box).map_err(failed)?;
        let domain = domain_of(on, &pc).ok_or_else(|| fail(format!("face {fi} has no area in its parameters")))?;
        Ok(OnForm { pcurves: pc, domain, form })
    };
    let items: Vec<_> = faces.iter().zip(&loops).enumerate().collect();
    let mut pcs: Vec<Vec<Vec<Curve2>>> = Vec::with_capacity(nf);
    let mut domains = Vec::with_capacity(nf);
    let mut face_forms: Vec<Option<b::Surface>> = Vec::with_capacity(nf);
    for made in each_in_order(&items, |&(fi, (f, ls))| on_form(fi, f, ls))? {
        pcs.push(made.pcurves);
        domains.push(made.domain);
        face_forms.push(made.form);
    }
    drop(face_pcurves);
    let users = edge_users(edges.len(), &faces)?;
    let (groups, _) = components(nf, &users);
    if groups.len() > b::MAX_SHELLS {
        return Err(fail("component budget exceeded".into()));
    }
    let closed: Vec<bool> = groups
        .iter()
        .map(|g| {
            g.iter()
                .flat_map(|f| faces.get(*f).into_iter().flat_map(|f| f.loops.iter().flatten()))
                .all(|u| users.get(u.edge as usize).is_some_and(|x| x.len() >= 2))
        })
        .collect();
    if solid && closed.iter().any(|c| !c) {
        return Err(fail("the faces do not close".into()));
    }
    // Closed shells: the volume their outward normals enclose, positive for a solid's outside.
    let flux_of = |g: &[usize], field: &dyn Fn(Vec3) -> Vec3| -> Result<f64> {
        let _span = solidcraft_profile::span("kernel", "sew.face_flux");
        let mut sum = 0.0;
        for &f in g {
            let (Some(face), Some(pc), Some(ls), Some(dom)) = (faces.get(f), pcs.get(f), loops.get(f), domains.get(f)) else { continue };
            let on = face_forms.get(f).and_then(Option::as_ref).unwrap_or(&face.surface);
            let s = ExactSurface::new(on).map_err(|e| KernelError::Failed(format!("sew: face {f}: {e}")))?;
            let uses: Vec<Vec<(&Curve2, bool)>> = pc.iter().zip(ls).map(|(c, l)| c.iter().zip(l).map(|(c, u)| (c, u.1)).collect()).collect();
            let flux = face_flux(&s, dom[1][0], &uses, field).ok_or_else(|| KernelError::Failed(format!("sew: face {f} cannot be evaluated")))?;
            sum += if face.forward { flux } else { -flux };
        }
        Ok(sum)
    };
    let mut volume = vec![0.0; groups.len()];
    for (k, g) in groups.iter().enumerate() {
        if closed.get(k).copied().unwrap_or(false) {
            // About a point of the shell: each face's share is then as large as the shell, where
            // about a far origin the shares are large and cancel down to the volume.
            let c = g
                .first()
                .and_then(|f| faces.get(*f))
                .and_then(|f| f.loops.first()?.first())
                .and_then(|u| edges.get(u.edge as usize))
                .and_then(|e| vertices.get(e.vertices[0] as usize))
                .map_or(Vec3::ZERO, |p| v3(*p));
            let v = flux_of(g, &|p| (p - c) * (1.0 / 3.0))?;
            if !(v.abs() > 0.0) || !v.is_finite() {
                return Err(fail("a closed shell encloses no volume".into()));
            }
            if let Some(slot) = volume.get_mut(k) {
                *slot = v;
            }
        }
    }
    let outers: Vec<usize> = (0..groups.len()).filter(|k| volume.get(*k).is_some_and(|v| *v > 0.0)).collect();
    // Each cavity in the smallest solid around it (by the winding number of one of its points).
    let mut cavities: Vec<Vec<usize>> = vec![Vec::new(); groups.len()];
    for k in (0..groups.len()).filter(|k| volume.get(*k).is_some_and(|v| *v < 0.0)) {
        let around = if let [only] = outers.as_slice() {
            Some(*only)
        } else {
            let q = groups
                .get(k)
                .and_then(|g| g.first())
                .and_then(|f| faces.get(*f))
                .and_then(|f| f.loops.first()?.first())
                .and_then(|u| edges.get(u.edge as usize))
                .and_then(|e| vertices.get(e.vertices[0] as usize))
                .map(|p| v3(*p))
                .ok_or_else(|| fail("cavity".into()))?;
            let field = move |p: Vec3| {
                let d = p - q;
                let r = d.len();
                d * (1.0 / (4.0 * std::f64::consts::PI * r * r * r))
            };
            let mut best: Option<(f64, usize)> = None;
            for &o in &outers {
                let w = flux_of(groups.get(o).map_or(&[][..], Vec::as_slice), &field)?;
                let v = volume.get(o).copied().unwrap_or(0.0);
                if (w - 1.0).abs() < 0.5 && best.is_none_or(|(b, _)| v < b) {
                    best = Some((v, o));
                }
            }
            best.map(|(_, o)| o)
        };
        let o = around.ok_or_else(|| fail("a cavity lies in no solid".into()))?;
        cavities.get_mut(o).ok_or_else(|| fail("cavity".into()))?.push(k);
    }
    // The record as its parts stand (shell k is group k, face i part face i, edges and vertices
    // as given), then put in canonical order.
    let index = |i: usize| u32::try_from(i).map_err(|_| fail("index".into()));
    let open: Vec<usize> = (0..groups.len()).filter(|k| !closed.get(*k).copied().unwrap_or(false)).collect();
    let mut regions = vec![b::Region { shells: outers.iter().chain(&open).map(|g| index(*g)).collect::<Result<_>>()?, void: false }];
    for &o in &outers {
        let mut shells = vec![index(o)?];
        for &c in cavities.get(o).into_iter().flatten() {
            shells.push(index(c)?);
        }
        regions.push(b::Region { shells, void: false });
    }
    for &o in &outers {
        for &c in cavities.get(o).into_iter().flatten() {
            regions.push(b::Region { shells: vec![index(c)?], void: true });
        }
    }
    let shells = groups
        .iter()
        .map(|g| {
            let faces = g
                .iter()
                .map(|&f| Ok(b::OrientedFace { face: index(f)?, forward: faces.get(f).is_some_and(|x| x.forward) }))
                .collect::<Result<_>>()?;
            Ok(b::Shell::Faces { faces, wires: Vec::new() })
        })
        .collect::<Result<_>>()?;
    let mut record_faces = Vec::with_capacity(nf);
    for (f, ((face, ls), (pc, domain))) in faces.iter().zip(&loops).zip(pcs.iter().zip(&domains)).enumerate() {
        let mut record_loops = Vec::with_capacity(ls.len());
        for (l, c) in ls.iter().zip(pc) {
            let oriented =
                l.iter().zip(c).map(|(&(edge, forward, _), pcurve)| b::OrientedEdge { edge, forward, pcurve: pcurve.clone().into() }).collect();
            record_loops.push(b::Loop::Edges { edges: oriented });
        }
        if record_loops.is_empty() {
            return Err(fail(format!("face {f} has no loop")));
        }
        let nurbs = face_forms.get(f).cloned().flatten();
        record_faces.push(b::Face { nurbs: nurbs.map(Into::into), surface: face.surface.clone(), domain: *domain, loops: record_loops });
    }
    let record_edges = edges
        .iter()
        .zip(forms.iter().zip(&labels))
        .map(|(e, (form, (label, label_interval)))| {
            let (nurbs, interval) = match form {
                Some((c, i)) => (Some(c.clone().into()), *i),
                None => (None, *label_interval),
            };
            b::Edge { nurbs, curve: label.clone(), interval, vertices: e.vertices, tolerance: tol, uses: Vec::new() }
        })
        .collect();
    let record_vertices = vertices.iter().map(|point| b::Vertex { point: *point, tolerance: tol }).collect();
    let loose = b::Brep { version: b::VERSION, tolerance: tol, regions, shells, faces: record_faces, edges: record_edges, vertices: record_vertices };
    let part = solidcraft_profile::scope("kernel", "sew.canonical", || loose.canonical())
        .map_err(|e| KernelError::Failed(format!("sew: the record is invalid: {e}")))?;
    let mut face_new = vec![usize::MAX; nf];
    for (c, &f) in part.faces.iter().enumerate() {
        if let Some(slot) = face_new.get_mut(f as usize) {
            *slot = c;
        }
    }
    let mut edge_new = vec![None; edges.len()];
    for (c, &e) in part.edges.iter().enumerate() {
        if let Some(slot) = edge_new.get_mut(e as usize) {
            *slot = Some(c);
        }
    }
    Ok(Assembled { brep: part.brep, faces: face_new, edges: edge_new })
}

/// A face's parameter box: around its pcurves' control points (a B-spline lies in their hull),
/// held inside the surface's natural domain (one turn where periodic). None when it has no
/// width in either direction.
/// A face's edge uses for `pcurve::pcurves`: on each edge's NURBS form where it has one, else on
/// its curve as given; `folded` gives the pcurves of edges folded across the face (see
/// [`pcurve::folded_pcurve`]).
fn uses_of<'a>(
    edges: &'a [PartEdge],
    forms: &'a [Option<(b::Curve, [f64; 2])>],
    ls: &[Vec<(u32, bool, Option<&'a Curve2>)>],
    folded: &'a [(u32, Curve2)],
    tol: f64,
) -> Result<Vec<Vec<pcurve::EdgeUse<'a>>>> {
    ls.iter()
        .map(|l| {
            l.iter()
                .map(|&(e, forward, given)| {
                    let edge = edges.get(e as usize).ok_or_else(|| KernelError::Invalid("sew: edge reference".into()))?;
                    let (curve, interval) = match forms.get(e as usize).and_then(Option::as_ref) {
                        Some((c, i)) => (c, *i),
                        _ => (&edge.curve, edge.interval),
                    };
                    let given = given.or_else(|| folded.iter().find(|(f, _)| *f == e).map(|(_, c)| c));
                    Ok(pcurve::EdgeUse { edge: e, curve, interval, forward, tolerance: tol, given })
                })
                .collect()
        })
        .collect()
}

pub(crate) fn domain_of(surface: &b::Surface, pcs: &[Vec<Curve2>]) -> Option<[[f64; 2]; 2]> {
    let (mut lo, mut hi) = ([f64::INFINITY; 2], [f64::NEG_INFINITY; 2]);
    for c in pcs.iter().flatten() {
        let points: Vec<[f64; 2]> = match c {
            Curve2::Spline { points, .. } => points.clone(),
            Curve2::RationalSpline { homogeneous, .. } => homogeneous.iter().map(|h| [h[0] / h[2], h[1] / h[2]]).collect(),
        };
        for p in points {
            for d in 0..2 {
                lo[d] = lo[d].min(p[d]);
                hi[d] = hi[d].max(p[d]);
            }
        }
    }
    let natural = solidcore_ops::label::surface_natural(surface);
    let mut out = [[0.0; 2]; 2];
    for d in 0..2 {
        let (mut a, mut z) = (lo[d], hi[d]);
        match natural[d] {
            b::Natural::Periodic => z = z.min(a + std::f64::consts::TAU),
            b::Natural::Range(n0, n1) => {
                a = a.max(n0);
                z = z.min(n1);
            }
        }
        if !(a < z) {
            return None;
        }
        out[d] = [a, z];
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use cad_geom::det::DetMath;

    fn quad(a: Vec3, b: Vec3, c: Vec3, d: Vec3) -> FaceSpec {
        FaceSpec {
            loops: vec![vec![EdgeSpec::Line { a, b }, EdgeSpec::Line { a: b, b: c }, EdgeSpec::Line { a: c, b: d }, EdgeSpec::Line { a: d, b: a }]],
            surface: SurfSpec::Plane,
            probe: None,
        }
    }

    fn box_faces(origin: Vec3, size: Vec3) -> Vec<FaceSpec> {
        let p = |x: f64, y: f64, z: f64| origin + Vec3::new(x * size.x, y * size.y, z * size.z);
        let (a, b, c, d) = (p(0., 0., 0.), p(1., 0., 0.), p(1., 1., 0.), p(0., 1., 0.));
        let (e, f, g, h) = (p(0., 0., 1.), p(1., 0., 1.), p(1., 1., 1.), p(0., 1., 1.));
        vec![quad(a, d, c, b), quad(e, f, g, h), quad(a, b, f, e), quad(b, c, g, f), quad(c, d, h, g), quad(d, a, e, h)]
    }

    /// A chain's key is the same whichever way it runs. These control points (a joining stroke
    /// of a script font) have their mean exactly halfway between two steps of the key, and
    /// summed in order one way and the other they rounded to different steps: a wall and the cap
    /// beside it, reading the curve opposite ways, got two edges and the solid did not close.
    #[test]
    fn a_chain_has_one_key_both_ways() {
        let p = |x: f64, y: f64| Vec3::new(x, y, 40.0);
        let ctrl = [
            p(34.74439583333333, 11.397236111111111),
            p(35.066196759259256, 11.722652777777778),
            p(35.32833796296296, 11.885361111111111),
            p(35.53081944444444, 11.885361111111111),
        ];
        let forward = EdgeSpec::Chain { degree: 3, ctrl: ctrl.to_vec().into() };
        assert_eq!(forward.mid_key(), forward.reversed().mid_key());
    }

    #[test]
    fn disconnected_closed_faces_keep_every_material_component() {
        let mut faces = box_faces(Vec3::ZERO, Vec3::new(2.0, 3.0, 4.0));
        faces.extend(box_faces(Vec3::X * 10.0, Vec3::new(2.0, 3.0, 4.0)));
        for reverse in [false, true] {
            if reverse {
                faces.reverse();
            }
            let body = sew(&faces).unwrap();
            assert_eq!(body.shell_count(), 2);
            assert!(body.validity().is_empty());
            assert!((crate::measure(&body).unwrap().volume - 48.0).abs() < 1e-9);
            let lumps = body.lumps().unwrap();
            assert_eq!(lumps.len(), 2);
            assert!(lumps.iter().all(|b| (crate::measure(b).unwrap().volume - 24.0).abs() < 1e-9));
            let mesh = body.mesh(&crate::MeshTolerance::chord(0.01)).unwrap();
            assert!(mesh.contains(Vec3::new(1.0, 1.0, 1.0)));
            assert!(mesh.contains(Vec3::new(11.0, 1.0, 1.0)));
            assert!(!mesh.contains(Vec3::new(5.0, 1.0, 1.0)));
            let imported = crate::step_import(&crate::step_export(&[&body], "sewn pieces").unwrap()).unwrap();
            assert!(imported.warnings.is_empty());
            let volume: f64 = imported.bodies.iter().map(|b| crate::measure(&b.body).unwrap().volume).sum();
            assert!((volume - 48.0).abs() < 1e-6);
        }
    }

    #[test]
    fn sewing_preserves_inward_cavity_orientation_and_refuses_vertex_contact() {
        let outer = box_faces(Vec3::ZERO, Vec3::new(2.0, 3.0, 4.0));
        let mut inner = box_faces(Vec3::new(0.5, 0.75, 1.0), Vec3::new(1.0, 1.5, 2.0));
        for face in &mut inner {
            for lp in &mut face.loops {
                lp.reverse();
                for edge in lp {
                    if let EdgeSpec::Line { a, b } = edge {
                        std::mem::swap(a, b);
                    }
                }
            }
        }
        let cavity = sew(&outer.iter().chain(&inner).cloned().collect::<Vec<_>>()).unwrap();
        assert_eq!(cavity.shell_count(), 2);
        assert_eq!(cavity.lumps().unwrap().len(), 1);
        assert!((crate::measure(&cavity).unwrap().volume - 21.0).abs() < 1e-9);
        assert!(!cavity.mesh(&crate::MeshTolerance::chord(0.01)).unwrap().contains(Vec3::new(1.0, 1.5, 2.0)));
        let touching = box_faces(Vec3::new(2.0, 3.0, 4.0), Vec3::new(2.0, 3.0, 4.0));
        assert!(sew(&outer.iter().chain(&touching).cloned().collect::<Vec<_>>()).unwrap_err().to_string().contains("vertex"));
        let mut hostile = outer.clone();
        hostile[0].loops = vec![Vec::new(); 500_001];
        assert!(sew(&hostile).unwrap_err().to_string().contains("budget"));
    }

    /// Two boxes sharing a face touch face to face: at each edge of that face two faces leave
    /// the same way and lie on each other, so which faces bound which box there is ambiguous. The
    /// touching sew refuses that rather than guess (a sheet's fold must never hand it such faces).
    #[test]
    fn faces_lying_on_each_other_at_an_edge_are_refused_as_ambiguous() {
        let mut faces = box_faces(Vec3::ZERO, Vec3::new(2.0, 3.0, 4.0));
        faces.extend(box_faces(Vec3::X * 2.0, Vec3::new(2.0, 3.0, 4.0)));
        let e = sew_touching_traced(&faces).err().map(|e| e.to_string()).unwrap_or_default();
        assert!(e.contains("ambiguous edge contact"), "{e}");
    }

    #[test]
    fn flat_arcs_far_from_the_origin_keep_their_ends_and_their_faces_planes() {
        // A 12 x 30 x 2 slab 1000 mm out whose y = 0 side bows 0.00008 mm (a 225 m radius).
        for (o, bow) in [(Vec3::new(1000.0, 500.0, 0.0), 8e-5), (Vec3::new(-1238.4, 4.0, 14.0), 8e-5), (Vec3::ZERO, 0.5)] {
            let p = |x: f64, y: f64, z: f64| o + Vec3::new(x, y, z);
            let (a, b, c, d) = (p(0., 0., 0.), p(12., 0., 0.), p(12., 30., 0.), p(0., 30., 0.));
            let up = Vec3::new(0., 0., 2.);
            let (e, f, g, h) = (a + up, b + up, c + up, d + up);
            let (m0, m1) = (p(6., -bow, 0.), p(6., -bow, 2.));
            let line = |a, b| EdgeSpec::Line { a, b };
            let plane = |l: Vec<EdgeSpec>| FaceSpec { loops: vec![l], surface: SurfSpec::Plane, probe: None };
            let wall = FaceSpec {
                loops: vec![vec![EdgeSpec::Arc { a, b, mid: m0 }, line(b, f), EdgeSpec::Arc { a: f, b: e, mid: m1 }, line(e, a)]],
                surface: SurfSpec::Extruded { a, b, mid: m0, dir: up },
                probe: Some((p(6., -bow, 1.), Vec3::new(0., -1., 0.))),
            };
            let faces = vec![
                plane(vec![line(a, d), line(d, c), line(c, b), EdgeSpec::Arc { a: b, b: a, mid: m0 }]),
                plane(vec![EdgeSpec::Arc { a: e, b: f, mid: m1 }, line(f, g), line(g, h), line(h, e)]),
                wall,
                quad(b, c, g, f),
                quad(c, d, h, g),
                quad(d, a, e, h),
            ];
            let body = sew(&faces).unwrap_or_else(|e| panic!("{o:?} {bow}: {e}"));
            assert!(body.validity().is_empty(), "{o:?}");
            // The circular segment added to the slab (the measure follows flat arcs by chords).
            let r = (36.0 + bow * bow) / (2.0 * bow);
            let half = (6.0 / r).det_asin();
            let segment = r * r * (half - half.det_sin() * half.det_cos());
            let want = (360.0 + segment) * 2.0;
            let got = crate::measure(&body).unwrap().volume;
            assert!((got - want).abs() < 1e-4 * want, "{o:?} {bow}: {got} vs {want}");
        }
    }

    /// A 10 x 6 x 2 plate with a triangular cut-out whose corner touches the plate's edge x = 0
    /// at (0, 3): the plate touches itself along the line of that corner, where four walls meet.
    /// As SMLib keeps such a solid, each cap is one loop through the corner twice, the line two
    /// edges (one per wedge of material) between the corner's two vertices: SMLib finds it valid.
    /// The caps had been an outline and a hole, each with its own vertex at the corner, which
    /// SMLib refuses (a face with coincident vertices, loops touching).
    #[test]
    fn a_cut_out_touching_the_outline_at_a_corner_caps_with_one_loop() {
        let at = |x: f64, y: f64, z: f64| Vec3::new(x, y, z);
        let outline = [(0.0, 0.0), (10.0, 0.0), (10.0, 6.0), (0.0, 6.0), (0.0, 3.0)];
        // Clockwise: a hole.
        let hole = [(0.0, 3.0), (2.0, 3.5), (2.0, 2.5)];
        let ring = |pts: &[(f64, f64)], z: f64| -> Vec<EdgeSpec> {
            (0..pts.len())
                .map(|i| EdgeSpec::Line { a: at(pts[i].0, pts[i].1, z), b: at(pts[(i + 1) % pts.len()].0, pts[(i + 1) % pts.len()].1, z) })
                .collect()
        };
        let down = |l: Vec<EdgeSpec>| -> Vec<EdgeSpec> { l.into_iter().rev().map(|e| e.reversed()).collect() };
        let mut faces = vec![
            FaceSpec { loops: vec![ring(&outline, 2.0), ring(&hole, 2.0)], surface: SurfSpec::Plane, probe: None },
            FaceSpec { loops: vec![down(ring(&outline, 0.0)), down(ring(&hole, 0.0))], surface: SurfSpec::Plane, probe: None },
        ];
        for pts in [&outline[..], &hole[..]] {
            for i in 0..pts.len() {
                let ((ax, ay), (bx, by)) = (pts[i], pts[(i + 1) % pts.len()]);
                faces.push(quad(at(ax, ay, 0.0), at(bx, by, 0.0), at(bx, by, 2.0), at(ax, ay, 2.0)));
            }
        }
        let body = sew_touching(&faces).unwrap();
        assert!((crate::measure(&body).unwrap().volume - 118.0).abs() < 1e-9);
        let record = crate::brep_record(&body).unwrap();
        let caps: Vec<&b::Face> =
            record.faces.iter().filter(|f| f.loops.len() == 1 && matches!(&f.loops[0], b::Loop::Edges { edges } if edges.len() == 8)).collect();
        assert_eq!(caps.len(), 2, "each cap one loop of the outline's five edges and the cut-out's three");
        assert_eq!(record.vertices.len(), 14, "the corner one vertex on each cap");
        let v = crate::validity(&body);
        assert!(v.ok(), "{v:?}");
    }

    /// #31849: the same plate and cut-out, with 5 mm more plate past the edge the cut-out touches,
    /// as caps of its own (a sheet's flat beside its bend). No wall stands on that edge, so only the
    /// cap the two loops bound joins them at the corner: it is one vertex there, on one loop. It had
    /// been two at one point, which SMLib refuses.
    #[test]
    fn a_cut_out_touching_the_line_two_caps_meet_along_shares_its_vertex() {
        let ring = |pts: &[(f64, f64)], z: f64| -> Vec<EdgeSpec> {
            let at = |i: usize| pts.get(i % pts.len()).map(|(x, y)| Vec3::new(*x, *y, z)).unwrap();
            (0..pts.len()).map(|i| EdgeSpec::Line { a: at(i), b: at(i + 1) }).collect()
        };
        let down = |l: Vec<EdgeSpec>| -> Vec<EdgeSpec> { l.into_iter().rev().map(|e| e.reversed()).collect() };
        let outline: &[(f64, f64)] = &[(0.0, 0.0), (10.0, 0.0), (10.0, 6.0), (0.0, 6.0), (0.0, 3.0)];
        // Clockwise: a hole.
        let hole: &[(f64, f64)] = &[(0.0, 3.0), (2.0, 3.5), (2.0, 2.5)];
        let beside: &[(f64, f64)] = &[(-5.0, 0.0), (0.0, 0.0), (0.0, 3.0), (0.0, 6.0), (-5.0, 6.0)];
        let mut faces = Vec::new();
        for loops in [vec![outline, hole], vec![beside]] {
            faces.push(FaceSpec { loops: loops.iter().map(|l| ring(l, 2.0)).collect(), surface: SurfSpec::Plane, probe: None });
            faces.push(FaceSpec { loops: loops.iter().map(|l| down(ring(l, 0.0))).collect(), surface: SurfSpec::Plane, probe: None });
        }
        for (a, b) in [outline, hole, beside].iter().flat_map(|l| ring(l, 0.0)).map(|e| e.ends()) {
            // No wall along the line the caps meet along.
            if a.x == 0.0 && b.x == 0.0 {
                continue;
            }
            let up = Vec3::new(0.0, 0.0, 2.0);
            faces.push(quad(a, b, b + up, a + up));
        }
        let body = sew_touching(&faces).unwrap();
        // (10 x 6 - 1) x 2 and 5 x 6 x 2.
        assert!((crate::measure(&body).unwrap().volume - 178.0).abs() < 1e-9);
        let record = crate::brep_record(&body).unwrap();
        assert_eq!(record.vertices.len(), 18, "the outline's five, the cut-out's other two and the far two on each side");
        let caps = record.faces.iter().filter(|f| f.loops.len() == 1 && matches!(f.loops.as_slice(), [b::Loop::Edges { edges }] if edges.len() == 8));
        assert_eq!(caps.count(), 2, "each cap one loop of the outline's five edges and the cut-out's three");
        let v = crate::validity(&body);
        assert!(v.ok(), "{v:?}");
    }

    /// A 40 x 40 x 1 plate with a grid of 400 square holes, as a perforated sheet's caps carry
    /// them: the holes touch nothing, so each cap keeps its outline and every hole as a loop of
    /// its own, and no wall's vertex is shared with another loop.
    #[test]
    fn a_plate_of_many_holes_keeps_each_hole_a_loop_of_its_own() {
        let n = 20;
        let at = |x: f64, y: f64, z: f64| Vec3::new(x, y, z);
        let ring = |pts: &[(f64, f64)], z: f64| -> Vec<EdgeSpec> {
            (0..pts.len())
                .map(|i| EdgeSpec::Line { a: at(pts[i].0, pts[i].1, z), b: at(pts[(i + 1) % pts.len()].0, pts[(i + 1) % pts.len()].1, z) })
                .collect()
        };
        let down = |l: Vec<EdgeSpec>| -> Vec<EdgeSpec> { l.into_iter().rev().map(|e| e.reversed()).collect() };
        let side = 2.0 * n as f64;
        let outline = vec![(0.0, 0.0), (side, 0.0), (side, side), (0.0, side)];
        // Clockwise: holes, 1 x 1 on a 2 mm grid.
        let holes: Vec<Vec<(f64, f64)>> = (0..n)
            .flat_map(|i| (0..n).map(move |j| (2.0 * i as f64 + 0.5, 2.0 * j as f64 + 0.5)))
            .map(|(x, y)| vec![(x, y), (x, y + 1.0), (x + 1.0, y + 1.0), (x + 1.0, y)])
            .collect();
        let loops = std::iter::once(&outline).chain(&holes);
        let mut faces = vec![
            FaceSpec { loops: loops.clone().map(|l| ring(l, 1.0)).collect(), surface: SurfSpec::Plane, probe: None },
            FaceSpec { loops: loops.clone().map(|l| down(ring(l, 0.0))).collect(), surface: SurfSpec::Plane, probe: None },
        ];
        for pts in loops {
            for i in 0..pts.len() {
                let ((ax, ay), (bx, by)) = (pts[i], pts[(i + 1) % pts.len()]);
                faces.push(quad(at(ax, ay, 0.0), at(bx, by, 0.0), at(bx, by, 1.0), at(ax, ay, 1.0)));
            }
        }
        let body = sew_touching(&faces).unwrap();
        let record = crate::brep_record(&body).unwrap();
        assert_eq!(record.faces.len(), 2 + 4 + 4 * n * n);
        assert_eq!(record.faces.iter().filter(|f| f.loops.len() == 1 + n * n).count(), 2, "each cap: the outline and every hole");
        assert_eq!(record.vertices.len(), 8 * (1 + n * n), "no vertex shared between loops");
        let v = crate::validity(&body);
        assert!(v.ok(), "{v:?}");
    }

    /// A 1 mm plate with an `n` x `n` grid of 2 mm round holes at a 4 mm pitch, and its volume.
    fn perforated(n: usize) -> (Vec<FaceSpec>, f64) {
        let at = |x: f64, y: f64, z: f64| Vec3::new(x, y, z);
        let side = 4.0 * n as f64;
        let outline = [(0.0, 0.0), (side, 0.0), (side, side), (0.0, side)];
        let down = |l: &[EdgeSpec]| -> Vec<EdgeSpec> { l.iter().rev().map(EdgeSpec::reversed).collect() };
        let ring = |z: f64| -> Vec<EdgeSpec> {
            (0..4).map(|i| (outline[i], outline[(i + 1) % 4])).map(|(p, q)| EdgeSpec::Line { a: at(p.0, p.1, z), b: at(q.0, q.1, z) }).collect()
        };
        let mut faces: Vec<FaceSpec> = (0..4)
            .map(|i| (outline[i], outline[(i + 1) % 4]))
            .map(|(p, q)| quad(at(p.0, p.1, 0.0), at(q.0, q.1, 0.0), at(q.0, q.1, 1.0), at(p.0, p.1, 1.0)))
            .collect();
        let (mut top, mut bottom) = (vec![ring(1.0)], vec![down(&ring(0.0))]);
        for c in (0..n * n).map(|k| at(4.0 * (k % n) as f64 + 2.0, 4.0 * (k / n) as f64 + 2.0, 0.0)) {
            // Clockwise: a hole, as two half turns.
            let halves = [(-Vec3::X, Vec3::Y, Vec3::X), (Vec3::X, -Vec3::Y, -Vec3::X)];
            let arcs = |up: Vec3| halves.map(|(a, mid, b)| EdgeSpec::Arc { a: c + a + up, b: c + b + up, mid: c + mid + up });
            top.push(arcs(Vec3::Z).to_vec());
            bottom.push(down(&arcs(Vec3::ZERO)));
            for (low, (a, mid, b)) in arcs(Vec3::ZERO).into_iter().zip(halves) {
                let high = EdgeSpec::Arc { a: c + b + Vec3::Z, b: c + a + Vec3::Z, mid: c + mid + Vec3::Z };
                let (rise, fall) = (EdgeSpec::Line { a: c + b, b: c + b + Vec3::Z }, EdgeSpec::Line { a: c + a + Vec3::Z, b: c + a });
                faces.push(FaceSpec {
                    loops: vec![vec![low, rise, high, fall]],
                    surface: SurfSpec::Extruded { a: c + a, b: c + b, mid: c + mid, dir: Vec3::Z },
                    probe: Some((c + mid + Vec3::Z * 0.5, -mid)),
                });
            }
        }
        faces.extend([top, bottom].map(|loops| FaceSpec { loops, surface: SurfSpec::Plane, probe: None }));
        (faces, side * side - (n * n) as f64 * std::f64::consts::PI)
    }

    /// A perforated plate past [`FACES_BESIDE`], its faces worked out on threads: the same body
    /// every time, every hole two walls and a loop of each cap, with the exact volume.
    #[test]
    fn a_perforated_plate_sewn_on_threads_is_the_same_body_every_time() {
        let n = 12;
        let (faces, volume) = perforated(n);
        assert!(faces.len() >= FACES_BESIDE);
        let body = sew_touching(&faces).unwrap();
        let record = crate::brep_record(&body).unwrap();
        assert_eq!(record.faces.len(), 6 + 2 * n * n);
        assert_eq!(record.faces.iter().filter(|f| f.loops.len() == 1 + n * n).count(), 2, "each cap: the outline and every hole");
        let got = crate::measure(&body).unwrap().volume;
        assert!((got - volume).abs() < 1e-9 * volume, "{got} vs {volume}");
        assert!(crate::validity(&body).ok());
        for _ in 0..3 {
            assert_eq!(crate::brep_record(&sew_touching(&faces).unwrap()).unwrap(), record);
        }
    }

    /// The items' order and the first error in it are kept on threads too, and an item that
    /// panics is an error rather than a face left out.
    #[test]
    fn items_worked_out_beside_each_other_answer_in_order() {
        for count in [3, FACES_BESIDE, 4 * FACES_BESIDE] {
            let items: Vec<usize> = (0..count).collect();
            assert_eq!(each_in_order(&items, |i| Ok(2 * i)).unwrap(), items.iter().map(|i| 2 * i).collect::<Vec<_>>());
            let fails = |i: &usize| if *i == 1 || *i == count - 1 { Err(KernelError::Failed(format!("item {i}"))) } else { Ok(()) };
            assert!(each_in_order(&items, fails).unwrap_err().to_string().contains("item 1"));
        }
        let items: Vec<usize> = (0..FACES_BESIDE).collect();
        let lost = each_in_order(&items, |i| {
            assert!(*i != 7, "a panic on a thread");
            Ok(())
        });
        assert!(matches!(lost, Err(KernelError::Internal(m)) if m.contains("face 7")));
    }

    #[test]
    #[ignore = "benchmark: prints how long a plate of 22,500 round holes takes to sew; run with --release -- --ignored --nocapture"]
    fn a_plate_of_tens_of_thousands_of_holes() {
        for n in [50, 100, 150] {
            let (faces, volume) = perforated(n);
            let t = web_time::Instant::now();
            let body = sew_touching(&faces).unwrap();
            println!("{} holes sewn in {:.2} s", n * n, t.elapsed().as_secs_f64());
            assert_eq!(body.face_count(), 6 + 2 * n * n);
            assert!((crate::measure(&body).unwrap().volume - volume).abs() < 1e-9 * volume);
        }
    }

    #[test]
    fn a_sewn_box() {
        let p = |x: f64, y: f64, z: f64| Vec3::new(x, y, z);
        let (a, b, c, d) = (p(0., 0., 0.), p(2., 0., 0.), p(2., 3., 0.), p(0., 3., 0.));
        let (e, f, g, h) = (p(0., 0., 4.), p(2., 0., 4.), p(2., 3., 4.), p(0., 3., 4.));
        let faces = vec![quad(a, d, c, b), quad(e, f, g, h), quad(a, b, f, e), quad(b, c, g, f), quad(c, d, h, g), quad(d, a, e, h)];
        let body = sew(&faces).unwrap();
        let m = crate::measure(&body).unwrap();
        assert!((m.volume - 24.0).abs() < 1e-9, "{}", m.volume);
        assert_eq!(body.face_count(), 6);
        assert!(sew(&faces[..5]).is_err());
    }

    /// A 2.0000005 x 3 x 4 box: x = 2.0000005 mm is a border between two cells of the 1e-6 mm
    /// grid vertices are found on. The bottom face's edges meet at its corner (x, 3, 0) 2e-9 mm
    /// to either side of the border, as an arc's end and the end of the line it meets can: the
    /// ends weld and the box closes. Ends 3e-6 mm apart stay apart.
    #[test]
    fn edge_ends_a_hair_apart_across_a_grid_border_weld() {
        let x = 2.0000005;
        let p = |x: f64, y: f64, z: f64| Vec3::new(x, y, z);
        let (a, b, c, d) = (p(0., 0., 0.), p(x, 0., 0.), p(x, 3., 0.), p(0., 3., 0.));
        let (e, f, g, h) = (p(0., 0., 4.), p(x, 0., 4.), p(x, 3., 4.), p(0., 3., 4.));
        let line = |a, b| EdgeSpec::Line { a, b };
        let faces = |into: Vec3, from: Vec3| {
            let bottom = FaceSpec { loops: vec![vec![line(a, d), line(d, into), line(from, b), line(b, a)]], surface: SurfSpec::Plane, probe: None };
            vec![bottom, quad(e, f, g, h), quad(a, b, f, e), quad(b, c, g, f), quad(c, d, h, g), quad(d, a, e, h)]
        };
        let (lo, hi) = (p(x - 2e-9, 3., 0.), p(x + 2e-9, 3., 0.));
        assert_ne!(key(lo), key(hi));
        for (into, from) in [(lo, hi), (hi, lo), (lo, c), (hi, c)] {
            let body = sew(&faces(into, from)).unwrap_or_else(|e| panic!("{into:?} {from:?}: {e}"));
            assert!(body.validity().is_empty(), "{:?}", body.validity());
            let v = crate::measure(&body).unwrap().volume;
            assert!((v - x * 12.0).abs() < 1e-6, "{v}");
        }
        assert!(sew(&faces(p(x - 2e-6, 3., 0.), p(x + 1e-6, 3., 0.))).is_err());
    }

    /// A 4 × 3 × 2 box whose +x wall bulges out as the cubic (4,0) (5,0) (5,3) (4,3), given as a
    /// chain of its two halves at the bottom (`z = 0`) and the top, the wall ruled between them.
    fn bulged_box(bottom: EdgeSpec, top: EdgeSpec) -> Vec<FaceSpec> {
        let p = |x: f64, y: f64, z: f64| Vec3::new(x, y, z);
        let (a, b, c, d) = (p(0., 0., 0.), p(4., 0., 0.), p(4., 3., 0.), p(0., 3., 0.));
        let (e, f, g, h) = (p(0., 0., 2.), p(4., 0., 2.), p(4., 3., 2.), p(0., 3., 2.));
        let line = |a: Vec3, b: Vec3| EdgeSpec::Line { a, b };
        let flat = |edges: Vec<EdgeSpec>| FaceSpec { loops: vec![edges], surface: SurfSpec::Plane, probe: None };
        vec![
            flat(vec![line(a, d), line(d, c), bottom.reversed(), line(b, a)]),
            flat(vec![line(e, f), top.clone(), line(g, h), line(h, e)]),
            quad(a, b, f, e),
            quad(c, d, h, g),
            quad(d, a, e, h),
            FaceSpec {
                loops: vec![vec![bottom.clone(), line(c, g), top.reversed(), line(f, b)]],
                surface: SurfSpec::Ruled { a: bottom, b: top },
                probe: Some((p(4.75, 1.5, 1.0), Vec3::X)),
            },
        ]
    }

    /// The bulge's cubic split at its middle (de Casteljau), at height `z`.
    fn bulge(z: f64) -> EdgeSpec {
        let ctrl = [(4.0, 0.0), (4.5, 0.0), (4.75, 0.75), (4.75, 1.5), (4.75, 2.25), (4.5, 3.0), (4.0, 3.0)];
        EdgeSpec::Chain { degree: 3, ctrl: ctrl.iter().map(|(x, y)| Vec3::new(*x, *y, z)).collect() }
    }

    /// The bulge's cubic raised to degree 5, (4,0) (4.6,0) (4.9,0.9) (4.9,2.1) (4.6,3) (4,3), and
    /// split at its middle (de Casteljau), at height `z`: the same curve as a quintic chain.
    fn quintic_bulge(z: f64) -> EdgeSpec {
        let raised = [(4.0, 0.0), (4.6, 0.0), (4.9, 0.9), (4.9, 2.1), (4.6, 3.0), (4.0, 3.0)].map(|(x, y)| Vec3::new(x, y, z));
        let (mut left, mut right, mut w) = (Vec::new(), Vec::new(), raised.to_vec());
        while let (Some(first), Some(last)) = (w.first().copied(), w.last().copied()) {
            left.push(first);
            right.push(last);
            w = w.windows(2).map(|p| (p[0] + p[1]) * 0.5).collect();
        }
        right.reverse();
        left.extend(right.into_iter().skip(1));
        EdgeSpec::Chain { degree: 5, ctrl: left.into() }
    }

    /// The cubic (4,0) (5,0) (5,3) (4,3) of [`bulged_box`] cut into `n` equal pieces (each its
    /// blossom over its span), at height `z`: one long spline edge of `n` pieces.
    fn bulge_pieces(n: usize, z: f64) -> EdgeSpec {
        let b = [(4.0, 0.0), (5.0, 0.0), (5.0, 3.0), (4.0, 3.0)].map(|(x, y)| Vec3::new(x, y, z));
        let blossom = |t: [f64; 3]| {
            let mut w = b.to_vec();
            for t in t {
                w = w.windows(2).map(|p| p[0] * (1.0 - t) + p[1] * t).collect();
            }
            w[0]
        };
        let mut ctrl = vec![b[0]];
        for i in 0..n {
            let (s, e) = (i as f64 / n as f64, (i + 1) as f64 / n as f64);
            ctrl.extend([blossom([s, s, e]), blossom([s, e, e]), blossom([e, e, e])]);
        }
        EdgeSpec::Chain { degree: 3, ctrl: ctrl.into() }
    }

    /// The helix `(r cos θ, r sin θ, 5 + 4θ/π)` for θ from 0 to π/2, as a chain of `n` degree-7
    /// Hermite pieces matching its point and first three derivatives at each joint: an edge
    /// folded across a sheet metal bend.
    fn helix_pieces(n: usize, r: f64) -> EdgeSpec {
        let k = 4.0 / std::f64::consts::PI;
        let d = std::f64::consts::FRAC_PI_2 / n as f64;
        let at = |t: f64| {
            let (s, c) = (t.det_sin(), t.det_cos());
            [
                Vec3::new(r * c, r * s, 5.0 + k * t),
                Vec3::new(-r * s, r * c, k) * d,
                Vec3::new(-r * c, -r * s, 0.0) * (d * d),
                Vec3::new(r * s, -r * c, 0.0) * (d * d * d),
            ]
        };
        let mut ctrl = vec![at(0.0)[0]];
        for i in 0..n {
            let ([p, p1, p2, p3], [q, q1, q2, q3]) = (at(d * i as f64), at(d * (i + 1) as f64));
            ctrl.extend([
                p + p1 * (1.0 / 7.0),
                p + p1 * (2.0 / 7.0) + p2 * (1.0 / 42.0),
                p + p1 * (3.0 / 7.0) + p2 * (3.0 / 42.0) + p3 * (1.0 / 210.0),
                q - q1 * (3.0 / 7.0) + q2 * (3.0 / 42.0) - q3 * (1.0 / 210.0),
                q - q1 * (2.0 / 7.0) + q2 * (1.0 / 42.0),
                q - q1 * (1.0 / 7.0),
                q,
            ]);
        }
        EdgeSpec::Chain { degree: 7, ctrl: ctrl.into() }
    }

    /// A quarter of a sheet metal bend (radii 10 and 12 about z, from θ = 0 to π/2) standing on
    /// z = 0, its top a helicoid ruled between the helices of [`helix_pieces`] on the two
    /// cylinders: two chains of `n` pieces folded across cylinder faces.
    fn helical_bend(n: usize) -> Vec<FaceSpec> {
        let (r1, r2) = (10.0, 12.0);
        let p = |x: f64, y: f64, z: f64| Vec3::new(x, y, z);
        let (a1, a2, b1, b2) = (p(r1, 0., 0.), p(r2, 0., 0.), p(0., r1, 0.), p(0., r2, 0.));
        let (ta1, ta2, tb1, tb2) = (p(r1, 0., 5.), p(r2, 0., 5.), p(0., r1, 7.), p(0., r2, 7.));
        let h = std::f64::consts::FRAC_1_SQRT_2;
        let (m1, m2) = (p(r1 * h, r1 * h, 0.), p(r2 * h, r2 * h, 0.));
        let (h1, h2) = (helix_pieces(n, r1), helix_pieces(n, r2));
        let line = |a: Vec3, b: Vec3| EdgeSpec::Line { a, b };
        let k = 4.0 / std::f64::consts::PI;
        vec![
            FaceSpec {
                loops: vec![vec![EdgeSpec::Arc { a: a1, b: b1, mid: m1 }, line(b1, b2), EdgeSpec::Arc { a: b2, b: a2, mid: m2 }, line(a2, a1)]],
                surface: SurfSpec::Plane,
                probe: None,
            },
            FaceSpec {
                loops: vec![vec![line(ta1, ta2), h2.clone(), line(tb2, tb1), h1.reversed()]],
                surface: SurfSpec::Ruled { a: h1.clone(), b: h2.clone() },
                probe: Some((p(11.0 * h, 11.0 * h, 6.0), Vec3::new(k * h, -k * h, 11.0))),
            },
            FaceSpec {
                loops: vec![vec![line(a1, ta1), h1, line(tb1, b1), EdgeSpec::Arc { a: b1, b: a1, mid: m1 }]],
                surface: SurfSpec::Extruded { a: a1, b: b1, mid: m1, dir: Vec3::Z },
                probe: Some((p(r1 * h, r1 * h, 2.0), p(-h, -h, 0.))),
            },
            FaceSpec {
                loops: vec![vec![EdgeSpec::Arc { a: a2, b: b2, mid: m2 }, line(b2, tb2), h2.reversed(), line(ta2, a2)]],
                surface: SurfSpec::Extruded { a: a2, b: b2, mid: m2, dir: Vec3::Z },
                probe: Some((p(r2 * h, r2 * h, 2.0), p(h, h, 0.))),
            },
            quad(a1, a2, ta2, ta1),
            quad(b2, b1, tb1, tb2),
        ]
    }

    /// The time sewing takes on long spline edges: [`bulged_box`] with its bulge in 4 to 128
    /// pieces, and [`helical_bend`] with its helices in as many, each sewn a few times (the best
    /// time kept), then once more with the profiler on for where the time goes. Each body's
    /// record is written to `SEW_BENCH_DUMP` (a directory) when that is set, to compare builds;
    /// `SEW_BENCH_ONLY=helical_bend:128` sews only that case (for `perf stat`).
    #[test]
    #[ignore = "timing harness for sew on long spline edges; run with --profile profiling -- --ignored --nocapture"]
    fn bench_sew_long_spline_edges() {
        let dump = std::env::var_os("SEW_BENCH_DUMP").map(std::path::PathBuf::from);
        let reps: usize = std::env::var("SEW_BENCH_REPS").ok().and_then(|r| r.parse().ok()).unwrap_or(5);
        let only = std::env::var("SEW_BENCH_ONLY").ok();
        for n in [4, 16, 64, 128] {
            let cases = [("bulged_box", bulged_box(bulge_pieces(n, 0.0), bulge_pieces(n, 2.0))), ("helical_bend", helical_bend(n))];
            for (name, faces) in cases {
                if only.as_ref().is_some_and(|o| *o != format!("{name}:{n}")) {
                    continue;
                }
                let first = sew(&faces).unwrap_or_else(|e| panic!("{name} {n}: {e}"));
                assert!(first.validity().is_empty(), "{name} {n}: {:?}", first.validity());
                let mut best = f64::INFINITY;
                for _ in 0..reps {
                    let t = std::time::Instant::now();
                    let body = sew(&faces).unwrap();
                    best = best.min(t.elapsed().as_secs_f64() * 1e3);
                    drop(body);
                }
                solidcraft_profile::reset();
                solidcraft_profile::set_enabled(true);
                let body = sew(&faces).unwrap();
                solidcraft_profile::set_enabled(false);
                let report = solidcraft_profile::report();
                println!("SEWBENCH {name} pieces={n} faces={} best_ms={best:.3}", body.face_count());
                println!("{}", report.table(14));
                if let Some(dir) = &dump {
                    std::fs::create_dir_all(dir).unwrap();
                    let record = serde_json::to_string(&crate::brep_record(&body).unwrap()).unwrap();
                    std::fs::write(dir.join(format!("{name}-{n}.json")), record).unwrap();
                }
            }
        }
    }

    #[test]
    fn a_ruled_wall_between_bezier_chains_closes_the_solid() {
        let body = sew(&bulged_box(bulge(0.0), bulge(2.0))).unwrap();
        assert_eq!(body.face_count(), 6);
        assert!(body.validity().is_empty(), "{:?}", body.validity());
        // x = 4 + 3t(1 − t), y = 3(3t² − 2t³): the bulge adds ∫ (x − 4) dy = 54 ∫ t²(1 − t)² dt
        // = 1.8 to the 4 × 3 section; the solid is that section 2 high.
        let m = crate::measure(&body).unwrap();
        assert!((m.volume - 27.6).abs() < 2e-3, "{}", m.volume);
        assert!((m.bbox.max.x - 4.75).abs() < 1e-3, "{:?}", m.bbox);
    }

    #[test]
    fn a_ruled_wall_between_quintic_chains_closes_the_same_solid() {
        let EdgeSpec::Chain { ctrl, .. } = quintic_bulge(0.0) else { panic!() };
        assert_eq!(ctrl.len(), 11);
        let body = sew(&bulged_box(quintic_bulge(0.0), quintic_bulge(2.0))).unwrap();
        assert_eq!(body.face_count(), 6);
        assert!(body.validity().is_empty(), "{:?}", body.validity());
        let m = crate::measure(&body).unwrap();
        assert!((m.volume - 27.6).abs() < 2e-3, "{}", m.volume);
        assert!((m.bbox.max.x - 4.75).abs() < 1e-3, "{:?}", m.bbox);
    }

    #[test]
    fn hostile_bezier_chains_are_refused() {
        let chain = |ctrl: Vec<Vec3>| EdgeSpec::Chain { degree: 3, ctrl: ctrl.into() };
        let EdgeSpec::Chain { ctrl, .. } = bulge(2.0) else { panic!() };
        // Not 3n + 1 control points; a control point that is not a number; too many pieces.
        let mut nan = ctrl.to_vec();
        nan[2].x = f64::NAN;
        let long: Vec<Vec3> = (0..MAX_CHAIN_POINTS + 3).map(|i| Vec3::new(4.0, 3.0 * i as f64 / (MAX_CHAIN_POINTS + 2) as f64, 2.0)).collect();
        for top in [chain(ctrl[..6].to_vec()), chain(ctrl[..3].to_vec()), chain(Vec::new()), chain(nan), chain(long)] {
            assert!(sew(&bulged_box(bulge(0.0), top)).is_err());
        }
        // A ruled wall needs chains with the same number of pieces.
        let whole = chain(vec![Vec3::new(4.0, 0.0, 2.0), Vec3::new(5.0, 0.0, 2.0), Vec3::new(5.0, 3.0, 2.0), Vec3::new(4.0, 3.0, 2.0)]);
        let e = sew(&bulged_box(bulge(0.0), whole)).unwrap_err().to_string();
        assert!(e.contains("ruled chains differ"), "{e}");
        // Degree 0, or above the highest, or a count of control points that doesn't fit the degree
        // (11 control points are no chain of quartics).
        let EdgeSpec::Chain { ctrl: fifth, .. } = quintic_bulge(2.0) else { panic!() };
        let degree = |degree: usize, ctrl: &[Vec3]| EdgeSpec::Chain { degree, ctrl: ctrl.to_vec().into() };
        // `n` control points bulging out from (4, 0) to (4, 3) at height `z`.
        let arch = |n: usize, z: f64| -> Vec<Vec3> {
            let at = |i: usize| i as f64 / (n - 1) as f64;
            (0..n).map(|i| Vec3::new(4.0 + (std::f64::consts::PI * at(i)).det_sin(), 3.0 * at(i), z)).collect()
        };
        for top in [degree(0, &ctrl), degree(MAX_CHAIN_DEGREE + 1, &arch(MAX_CHAIN_DEGREE + 2, 2.0)), degree(4, &fifth)] {
            assert!(sew(&bulged_box(bulge(0.0), top)).is_err());
        }
        // A ruled wall needs chains of one degree: 16 control points are five cubic pieces or
        // three quintic ones.
        let e = sew(&bulged_box(degree(3, &arch(16, 0.0)), degree(5, &arch(16, 2.0)))).unwrap_err().to_string();
        assert!(e.contains("ruled chains differ"), "{e}");
    }

    /// A quarter turn about the z axis of the section under the arc of radius 2 about (`off` + 2, 2)
    /// that comes down tangent to the floor at `off` + 2 out and ends 2 up, `off` out; every point
    /// (x, y, z) then taken to (1.5 x + z / 2, y, z): the arc's face turns about no axis and its
    /// edges are conics. `off` 0: the face narrows to a point there. The patch's rows run round the
    /// turn, or (`up`) along the arc. The floor, the two flat sides, the lid where there is one, and
    /// the patch last.
    fn turned_quarter(off: f64, up: bool) -> Vec<FaceSpec> {
        let h = std::f64::consts::FRAC_1_SQRT_2;
        let at = |x: f64, y: f64, z: f64| Vec3::new(1.5 * x + 0.5 * z, y, z);
        let (section, turn) = ([(off + 2.0, 0.0, 1.0), (off, 0.0, h), (off, 2.0, 1.0)], [(1.0, 0.0, 1.0), (1.0, 1.0, h), (0.0, 1.0, 1.0)]);
        let net = section.map(|(r, z, w)| turn.map(|(x, y, v)| HPoint::weighted(at(r * x, r * y, z), w * v)));
        let across = [0, 1, 2].map(|j| net.map(|row| row[j]));
        let span = |ctrl: [HPoint; 3]| SpaceBezier::new(&ctrl).unwrap();
        let edge = |ctrl: [HPoint; 3]| EdgeSpec::Rational(Box::new(span(ctrl)));
        let line = |a: Vec3, b: Vec3| EdgeSpec::Line { a, b };
        let flat = |edges: Vec<EdgeSpec>| FaceSpec { loops: vec![edges], surface: SurfSpec::Plane, probe: None };
        let (o, t) = (at(0.0, 0.0, 0.0), at(0.0, 0.0, 2.0));
        let (a, b) = (at(off + 2.0, 0.0, 0.0), at(0.0, off + 2.0, 0.0));
        let (c, d) = (at(off, 0.0, 2.0), at(0.0, off, 2.0));
        let mut faces = vec![
            flat(vec![line(o, b), edge(net[0]).reversed(), line(a, o)]),
            flat(vec![line(o, a), edge(across[0]), line(c, t), line(t, o)]),
            flat(vec![line(o, t), line(t, d), edge(across[2]).reversed(), line(b, o)]),
        ];
        let mut round = vec![edge(net[0]), edge(across[2]), edge(net[2]).reversed(), edge(across[0]).reversed()];
        if off > 0.0 {
            faces.push(flat(vec![line(t, c), edge(net[2]), line(d, t)]));
        } else {
            faces[1].loops[0].remove(2);
            faces[2].loops[0].remove(1);
            round.remove(2);
        }
        let rows = if up { across } else { net };
        faces.push(FaceSpec { loops: vec![round], surface: SurfSpec::Patch { rows: rows.map(span).to_vec() }, probe: None });
        faces
    }

    /// By Pappus, a quarter turn is π/2 times the section's moment about the axis. The section is the
    /// rectangle `off` + 2 by 2 less the quarter disc of area π whose centre of mass lies 8 / 3π in from
    /// its centre, `off` + 2 out. `off` 1: 9 − π (3 − 8 / 3π) = 35/3 − 3π, so 3.521551; `off` 0:
    /// 4 − π (2 − 8 / 3π) = 20/3 − 2π, so 0.602371. The map then makes each 1.5 times as large.
    #[test]
    fn a_patch_bounded_by_its_own_sides_closes_a_solid() {
        use std::f64::consts::{FRAC_PI_2, PI};
        for (off, moment, counts) in [(1.0, 35.0 / 3.0 - 3.0 * PI, (5, 9)), (0.0, 20.0 / 3.0 - 2.0 * PI, (4, 6))] {
            for up in [false, true] {
                let tag = format!("off {off}, rows up the section {up}");
                let body = sew(&turned_quarter(off, up)).unwrap_or_else(|e| panic!("{tag}: {e}"));
                assert_eq!((body.face_count(), body.edge_count()), counts, "{tag}");
                assert!(body.validity().is_empty(), "{tag}: {:?}", body.validity());
                let (got, want) = (crate::measure(&body).unwrap().volume, 1.5 * FRAC_PI_2 * moment);
                assert!((got - want).abs() < 1e-6 * want, "{tag}: {got} vs {want}");
            }
        }
    }

    #[test]
    fn patches_that_are_not_bounded_by_their_sides_are_refused() {
        let refused = |what: &str, says: &str, change: &dyn Fn(&mut Vec<FaceSpec>)| {
            let mut faces = turned_quarter(1.0, false);
            change(&mut faces);
            let e = sew(&faces).err().map(|e| e.to_string()).unwrap_or_default();
            assert!(e.contains(says), "{what}: {e:?}");
        };
        let rows = |faces: &mut Vec<FaceSpec>, change: &dyn Fn(&mut Vec<SpaceBezier>)| {
            if let Some(SurfSpec::Patch { rows }) = faces.last_mut().map(|f| &mut f.surface) {
                change(rows);
            }
        };
        refused("no rows", "2 to 10 control rows", &|f| rows(f, &Vec::clear));
        refused("one row", "2 to 10 control rows", &|f| rows(f, &|r| r.truncate(1)));
        refused("eleven rows", "2 to 10 control rows", &|f| rows(f, &|r| r.resize(11, r[0])));
        refused("rows of two degrees", "2 to 10 control rows", &|f| rows(f, &|r| r[1] = SpaceBezier::new(&r[1].ctrl()[..2]).unwrap()));
        refused("two sides that are points", "more than one side", &|f| {
            rows(f, &|r| {
                for i in [0, 2] {
                    let p = r[i].start();
                    r[i] = r[i].mapped(|_| p).unwrap();
                }
            });
        });
        refused("a side no edge runs along", "own sides", &|f| rows(f, &|r| r[0] = r[0].mapped(|p| p * 1.01).unwrap()));
        // the same curve at another pace: weights 1, 2h, 4 for 1, h, 1
        refused("a side at another pace", "own sides", &|f| {
            rows(f, &|r| {
                let ctrl: Vec<HPoint> = r[0].ctrl().iter().zip([1.0, 2.0, 4.0]).map(|(q, k)| *q * k).collect();
                r[0] = SpaceBezier::new(&ctrl).unwrap();
            });
        });
        refused("a side with no edge", "no edge", &|f| {
            if let Some(f) = f.last_mut() {
                f.loops[0].pop();
            }
        });
        refused("an edge the other way", "run round", &|f| {
            if let Some(f) = f.last_mut() {
                f.loops[0][1] = f.loops[0][1].reversed();
            }
        });
        // Control points and weights that are not finite, or no weight, never make a piece.
        let q = HPoint::weighted(Vec3::X, 1.0);
        for bad in [HPoint { w: 0.0, ..q }, HPoint { w: -1.0, ..q }, HPoint { w: f64::NAN, ..q }, HPoint { x: f64::INFINITY, ..q }] {
            assert!(SpaceBezier::new(&[q, bad, q]).is_none(), "{bad:?}");
        }
        // Nor is a piece an edge that runs from a point to itself, or whose end has too small a weight
        // to tell its point.
        for ctrl in [[q, q * 2.0, q], [HPoint { w: 1e-310, ..q }, q, HPoint::weighted(Vec3::Y, 1.0)]] {
            refused("an edge of no length", "degenerate edge", &|f| {
                f[0].loops[0][1] = EdgeSpec::Rational(Box::new(SpaceBezier::new(&ctrl).unwrap()));
            });
        }
    }

    #[test]
    fn thin_faces_away_from_the_origin_get_their_planes() {
        // Slabs 30 x 2 mm and 0.00013 to 0.1 mm thick, away from the origin and turned off the
        // axes. A plane fitted by summing the cross products of a boundary's points about a far
        // centre turns a thin face's short normal so far that a 0.00013 x 30 mm face at
        // (-300, -200, 5) lies 2e-6 mm out of it; summed about the boundary's mean it lies
        // within 1e-14 mm.
        let turned = |about_z: f64, about_x: f64| {
            let (sz, cz) = about_z.det_sin_cos();
            let (sx, cx) = about_x.det_sin_cos();
            // The x, y and z axes turned about x, then about z.
            (Vec3::new(cz, sz, 0.0), Vec3::new(-sz * cx, cz * cx, sx), Vec3::new(sz * sx, -cz * sx, cx))
        };
        // A box on the corner `o` with the edges `u`, `v` and `w` (right-handed).
        let skew_box = |o: Vec3, u: Vec3, v: Vec3, w: Vec3| {
            let p = |x: f64, y: f64, z: f64| o + u * x + v * y + w * z;
            let (a, b, c, d) = (p(0., 0., 0.), p(1., 0., 0.), p(1., 1., 0.), p(0., 1., 0.));
            let (e, f, g, h) = (p(0., 0., 1.), p(1., 0., 1.), p(1., 1., 1.), p(0., 1., 1.));
            vec![quad(a, d, c, b), quad(e, f, g, h), quad(a, b, f, e), quad(b, c, g, f), quad(c, d, h, g), quad(d, a, e, h)]
        };
        for o in [Vec3::new(-300.0, -200.0, 5.0), Vec3::new(2500.0, -1800.0, 40.0), Vec3::ZERO] {
            for width in [1.3e-4, 1e-3, 0.1] {
                for (about_z, about_x) in [(0.0, 0.0), (0.0, 0.45), (0.9, 0.0), (-0.65, 0.45), (2.2, 1.1)] {
                    let tag = format!("{o:?}, {width} wide, turned {about_z} and {about_x}");
                    let (u, v, w) = turned(about_z, about_x);
                    let body = sew(&skew_box(o, u * width, v * 2.0, w * 30.0)).unwrap_or_else(|e| panic!("{tag}: {e}"));
                    assert!(body.validity().is_empty() && body.shell_count() == 1 && body.face_count() == 6, "{tag}: {:?}", body.validity());
                    // (The measure sums about the origin: it is good to about 1e-14 of the
                    // distance cubed, which three metres out is more than the thinnest slabs hold.)
                    let (got, want) = (crate::measure(&body).unwrap().volume, width * 60.0);
                    assert!((got - want).abs() < 1e-5 * want + 1e-14 * o.len().det_powi(3) + 1e-9, "{tag}: {got} vs {want}");
                }
            }
        }
        // A boundary that leaves its plane is refused as before: one corner of a face lifted by
        // a thousandth of a millimetre, on a cube and on a sliver.
        for size in [Vec3::new(10.0, 10.0, 10.0), Vec3::new(10.0, 2e-4, 10.0)] {
            let mut warped = box_faces(Vec3::new(500.0, 300.0, 0.0), size);
            if let EdgeSpec::Line { b, .. } = &mut warped[1].loops[0][1] {
                b.z += 1e-3;
            }
            if let EdgeSpec::Line { a, .. } = &mut warped[1].loops[0][2] {
                a.z += 1e-3;
            }
            let e = sew(&warped).unwrap_err().to_string();
            assert!(e.contains("face 1") && e.contains("not on one plane"), "{e}");
        }
        // So is one with no area.
        let mut flat = box_faces(Vec3::ZERO, Vec3::new(10.0, 10.0, 10.0));
        let p = Vec3::new(0.0, 0.0, 10.0);
        flat[1] = quad(p, p + Vec3::X * 3.0, p + Vec3::X * 7.0, p + Vec3::X * 10.0);
        assert!(sew(&flat).unwrap_err().to_string().contains("not on one plane"));
    }

    /// #21829: coaxial cone faces whose frames start at different azimuths (as a cone roll's caps
    /// and rim walls do at any non-90° sweep) must align onto one quarter grid during `sew`,
    /// regardless of face ordering (caps before walls or walls before caps).
    #[test]
    fn coaxial_cones_sharing_circle_edges_sew_at_non_quarter_sweeps() {
        // Cross-section from #21829: outer cone (60, 0) -> (30, 40), inner cone (59.2, -0.6) -> (29.2, 39.4).
        let pt = |r: f64, z: f64, deg: f64| {
            let (s, c) = deg.to_radians().det_sin_cos();
            Vec3::new(r * c, r * s, z)
        };
        let arc = |r: f64, z: f64, a0: f64, a1: f64| EdgeSpec::Arc { a: pt(r, z, a0), b: pt(r, z, a1), mid: pt(r, z, 0.5 * (a0 + a1)) };
        let line = |a: Vec3, b: Vec3| EdgeSpec::Line { a, b };
        let build_frustum = |sweep_deg: f64, walls_first: bool| {
            let (a0, a1) = (0.0, sweep_deg);
            let angle = sweep_deg.to_radians();
            let (ob0, ob1) = (pt(60.0, 0.0, a0), pt(60.0, 0.0, a1));
            let (ot0, ot1) = (pt(30.0, 40.0, a0), pt(30.0, 40.0, a1));
            let (ib0, ib1) = (pt(59.2, -0.6, a0), pt(59.2, -0.6, a1));
            let (it0, it1) = (pt(29.2, 39.4, a0), pt(29.2, 39.4, a1));
            let outer = FaceSpec {
                loops: vec![vec![arc(60.0, 0.0, a0, a1), line(ob1, ot1), arc(30.0, 40.0, a1, a0), line(ot0, ob0)]],
                surface: SurfSpec::Revolved { a: ob0, b: ot0, axis_origin: Vec3::ZERO, axis: Vec3::Z, angle },
                probe: Some((pt(45.0, 20.0, 0.5 * a1), pt(0.8, 0.6, 0.5 * a1))),
            };
            let inner = FaceSpec {
                loops: vec![vec![arc(59.2, -0.6, a1, a0), line(ib0, it0), arc(29.2, 39.4, a0, a1), line(it1, ib1)]],
                surface: SurfSpec::Revolved { a: ib0, b: it0, axis_origin: Vec3::ZERO, axis: Vec3::Z, angle },
                probe: Some((pt(44.2, 19.4, 0.5 * a1), pt(-0.8, -0.6, 0.5 * a1))),
            };
            // Top rim wall starts at `a1` (turned by `sweep_deg` from the caps' frame!).
            let top_rim = FaceSpec {
                loops: vec![vec![arc(30.0, 40.0, a0, a1), line(ot1, it1), arc(29.2, 39.4, a1, a0), line(it0, ot0)]],
                surface: SurfSpec::Revolved { a: ot1, b: it1, axis_origin: Vec3::ZERO, axis: Vec3::Z, angle },
                probe: Some((pt(29.6, 39.7, 0.5 * a1), pt(-0.6, 0.8, 0.5 * a1))),
            };
            let bot_rim = FaceSpec {
                loops: vec![vec![arc(60.0, 0.0, a1, a0), line(ob0, ib0), arc(59.2, -0.6, a0, a1), line(ib1, ob1)]],
                surface: SurfSpec::Revolved { a: ob1, b: ib1, axis_origin: Vec3::ZERO, axis: Vec3::Z, angle },
                probe: Some((pt(59.6, -0.3, 0.5 * a1), pt(0.6, -0.8, 0.5 * a1))),
            };
            let end0 =
                FaceSpec { loops: vec![vec![line(ob0, ot0), line(ot0, it0), line(it0, ib0), line(ib0, ob0)]], surface: SurfSpec::Plane, probe: None };
            let end1 =
                FaceSpec { loops: vec![vec![line(ob1, ib1), line(ib1, it1), line(it1, ot1), line(ot1, ob1)]], surface: SurfSpec::Plane, probe: None };
            if walls_first { vec![top_rim, bot_rim, end0, end1, outer, inner] } else { vec![outer, inner, top_rim, bot_rim, end0, end1] }
        };
        // Analytic volume of the 1 mm thick frustum: area (50 mm²) * centroid radius (44.6 mm) * sweep_rad.
        for (deg, want_vol) in [(100.0, 3_892.084), (200.0, 7_784.168), (359.0, 13_972.582)] {
            for walls_first in [false, true] {
                let body = sew(&build_frustum(deg, walls_first)).unwrap_or_else(|e| panic!("{deg}° walls_first={walls_first}: {e}"));
                assert_eq!(body.face_count(), 6);
                assert!(body.validity().is_empty(), "{deg}° walls_first={walls_first}: {:?}", body.validity());
                let vol = crate::measure(&body).unwrap().volume;
                assert!((vol - want_vol).abs() < 0.05, "{deg}° walls_first={walls_first}: got {vol:.3}, want {want_vol:.3}");
            }
        }
    }

    /// Verbatim reference implementation of `join_touching_loops` prior to #27238, used for
    /// bit-exact parity tests and A+B benchmarking.
    fn naive_join_touching_loops(faces: &mut [PartFace], edges: &[PartEdge]) -> Result<()> {
        let start = |u: &PartUse| -> Result<u32> {
            let e = edges.get(u.edge as usize).ok_or_else(|| KernelError::Failed("sew: edge reference".into()))?;
            Ok(if u.forward { e.vertices[0] } else { e.vertices[1] })
        };
        for f in faces {
            let mut first: HashMap<u32, usize> = HashMap::new();
            let mut uses = f.loops.iter().enumerate().flat_map(|(li, l)| l.iter().map(move |u| (li, u)));
            if !uses.try_fold(false, |shared, (li, u)| Ok::<_, KernelError>(shared || *first.entry(start(u)?).or_insert(li) != li))? {
                continue;
            }
            'join: while f.loops.len() > 1 {
                for a in 0..f.loops.len() {
                    for b in a + 1..f.loops.len() {
                        let (Some(la), Some(lb)) = (f.loops.get(a), f.loops.get(b)) else { continue };
                        let mut at = None;
                        'find: for (ia, ua) in la.iter().enumerate() {
                            let v = start(ua)?;
                            for (ib, ub) in lb.iter().enumerate() {
                                if start(ub)? == v {
                                    at = Some((ia, ib));
                                    break 'find;
                                }
                            }
                        }
                        let Some((ia, ib)) = at else { continue };
                        let mut lb = f.loops.remove(b);
                        if let Some(la) = f.loops.get_mut(a) {
                            let rest = la.split_off(ia);
                            let head: Vec<PartUse> = lb.drain(..ib).collect();
                            la.extend(lb);
                            la.extend(head);
                            la.extend(rest);
                        }
                        continue 'join;
                    }
                }
                break;
            }
        }
        Ok(())
    }

    /// #29826: a ruled face narrower than the sew tolerance along one row (a bend's side face at
    /// 0.01°: 8.7e-5 mm wide at the bottom, 1.4e-4 mm at the top, tolerance 1.2e-4 mm). Each end
    /// of the ruling at its far side is within the tolerance of both bottom corners: it is placed
    /// at the nearest one, so it runs across the face, from (n, 0) to (n, 1), and the ruling at
    /// the near side from (0, 0) to (0, 1).
    #[test]
    fn a_ruling_of_a_face_narrower_than_the_tolerance_lies_at_its_nearest_corners() {
        let tol = 1.2155207633411819e-4;
        let (x, y0) = (138.125979, -133.390452083);
        let row = |z: f64, width: f64| -> Vec<[f64; 3]> { (0..=7).map(|i| [x, y0 - width * f64::from(i) / 7.0, z]).collect() };
        let (bottom, top) = (row(0.0, 8.726e-5), row(0.3, 1.3962e-4));
        let knots = vec![0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0, 1.0, 1.0, 1.0, 1.0];
        let n = 1.0;
        let edge =
            |start: [f64; 3], end: [f64; 3]| PartEdge { curve: b::Curve::Line { start, end }, nurbs: None, interval: [0.0, 1.0], vertices: [0, 1] };
        let ends = |c: Curve2| match c {
            Curve2::Spline { points, .. } => (points[0], points[points.len() - 1]),
            other => panic!("not a spline: {other:?}"),
        };
        let far = ruled_pcurve(&edge(bottom[7], top[7]), 7, &knots, [&bottom, &top], tol).map(ends);
        assert_eq!(far, Some(([n, 0.0], [n, 1.0])));
        let near = ruled_pcurve(&edge(top[0], bottom[0]), 7, &knots, [&bottom, &top], tol).map(ends);
        assert_eq!(near, Some(([0.0, 1.0], [0.0, 0.0])));
    }

    fn make_test_part_edge(v0: u32, v1: u32) -> PartEdge {
        PartEdge { curve: b::Curve::Line { start: [0.0, 0.0, 0.0], end: [1.0, 0.0, 0.0] }, nurbs: None, interval: [0.0, 1.0], vertices: [v0, v1] }
    }

    fn make_test_part_face(loops: Vec<Vec<PartUse>>) -> PartFace {
        PartFace { surface: b::Surface::Plane { origin: [0.0, 0.0, 0.0], u_axis: [1.0, 0.0, 0.0], v_axis: [0.0, 1.0, 0.0] }, forward: true, loops }
    }

    fn clone_part_faces(faces: &[PartFace]) -> Vec<PartFace> {
        faces
            .iter()
            .map(|f| PartFace {
                surface: f.surface.clone(),
                forward: f.forward,
                loops: f
                    .loops
                    .iter()
                    .map(|l| l.iter().map(|u| PartUse { edge: u.edge, forward: u.forward, given: u.given.clone() }).collect())
                    .collect(),
            })
            .collect()
    }

    fn snapshot_face_loops(faces: &[PartFace]) -> Vec<Vec<Vec<(u32, bool, Option<Curve2>)>>> {
        faces.iter().map(|f| f.loops.iter().map(|l| l.iter().map(|u| (u.edge, u.forward, u.given.clone())).collect()).collect()).collect()
    }

    fn build_face_from_vertex_cycles(cycles: &[Vec<u32>], mix_directions: bool, tag_pcurves: bool) -> (PartFace, Vec<PartEdge>) {
        let mut edges: Vec<PartEdge> = Vec::new();
        let mut loops: Vec<Vec<PartUse>> = Vec::with_capacity(cycles.len());
        for cycle in cycles {
            let len: usize = cycle.len();
            let mut uses: Vec<PartUse> = Vec::with_capacity(len);
            for i in 0usize..len {
                let v_start = cycle[i];
                let v_end = cycle[(i + 1) % len];
                let edge_idx: usize = edges.len();
                let forward = !mix_directions || edge_idx.is_multiple_of(2);
                if forward {
                    edges.push(make_test_part_edge(v_start, v_end));
                } else {
                    edges.push(make_test_part_edge(v_end, v_start));
                }
                let given = if tag_pcurves && edge_idx.is_multiple_of(3) {
                    Some(Curve2::Spline { knots: vec![0.0, 0.0, 1.0, 1.0], points: vec![[edge_idx as f64, 0.0], [edge_idx as f64, 1.0]] })
                } else {
                    None
                };
                uses.push(PartUse { edge: edge_idx as u32, forward, given });
            }
            loops.push(uses);
        }
        (make_test_part_face(loops), edges)
    }

    fn assert_join_touching_loops_parity(label: &str, faces: &[PartFace], edges: &[PartEdge]) {
        let mut expected = clone_part_faces(faces);
        let mut actual = clone_part_faces(faces);
        naive_join_touching_loops(&mut expected, edges).unwrap_or_else(|e| panic!("{label}: naive failed: {e}"));
        join_touching_loops(&mut actual, edges).unwrap_or_else(|e| panic!("{label}: optimized failed: {e}"));
        assert_eq!(snapshot_face_loops(&actual), snapshot_face_loops(&expected), "{label}: bit-exact parity mismatch");
    }

    #[test]
    fn join_touching_loops_parity_disjoint_single_pair_and_errors() {
        // Empty face and single-loop face.
        let (empty_face, empty_edges) = build_face_from_vertex_cycles(&[], true, true);
        assert_join_touching_loops_parity("empty face", &[empty_face], &empty_edges);

        let (single_face, single_edges) = build_face_from_vertex_cycles(&[vec![0, 1, 2, 3]], true, true);
        assert_join_touching_loops_parity("single loop", &[single_face], &single_edges);

        // 200 disjoint square holes (fast path).
        let disjoint_cycles: Vec<Vec<u32>> = (0u32..200u32).map(|i: u32| vec![4 * i, 4 * i + 1, 4 * i + 2, 4 * i + 3]).collect();
        let (disjoint_face, disjoint_edges) = build_face_from_vertex_cycles(&disjoint_cycles, true, false);
        assert_join_touching_loops_parity("200 disjoint loops", &[disjoint_face], &disjoint_edges);

        // Single touching pair among 200 holes at early, middle, late, and outer+last positions.
        for (label, a, b, va, vb) in [
            ("early pair", 0usize, 1usize, 2usize, 1usize),
            ("middle pair", 99usize, 100usize, 3usize, 0usize),
            ("late pair", 198usize, 199usize, 1usize, 3usize),
            ("outer and last", 0usize, 199usize, 0usize, 2usize),
        ] {
            let mut cycles = disjoint_cycles.clone();
            let shared_v = cycles[a][va];
            cycles[b][vb] = shared_v;
            let (face, edges) = build_face_from_vertex_cycles(&cycles, true, true);
            assert_join_touching_loops_parity(label, &[face], &edges);
        }

        // Empty loop mixed with touching loops.
        let (mixed_empty, mixed_edges) = build_face_from_vertex_cycles(&[vec![0, 1, 2], vec![], vec![2, 3, 4]], true, true);
        assert_join_touching_loops_parity("empty loop among touching", &[mixed_empty], &mixed_edges);

        // Multiple faces in one batch (empty, single, disjoint, touching).
        let mut batch_edges: Vec<PartEdge> = Vec::new();
        let mut add_cycles = |cycles: &[Vec<u32>]| -> PartFace {
            let mut loops: Vec<Vec<PartUse>> = Vec::with_capacity(cycles.len());
            for cycle in cycles {
                let len: usize = cycle.len();
                let mut uses: Vec<PartUse> = Vec::with_capacity(len);
                for i in 0usize..len {
                    let edge_idx: usize = batch_edges.len();
                    batch_edges.push(make_test_part_edge(cycle[i], cycle[(i + 1) % len]));
                    uses.push(PartUse { edge: edge_idx as u32, forward: true, given: None });
                }
                loops.push(uses);
            }
            make_test_part_face(loops)
        };
        let batch_faces = vec![
            add_cycles(&[]),
            add_cycles(&[vec![0, 1, 2]]),
            add_cycles(&[vec![10, 11, 12], vec![13, 14, 15]]),
            add_cycles(&[vec![20, 21, 22], vec![22, 23, 24], vec![24, 25, 26]]),
        ];
        assert_join_touching_loops_parity("multi-face batch", &batch_faces, &batch_edges);

        // Out-of-bounds edge reference returns Err for both single-loop and multi-loop faces.
        let mut bad_single = vec![make_test_part_face(vec![vec![PartUse { edge: 99, forward: true, given: None }]])];
        assert!(join_touching_loops(&mut bad_single, &[]).is_err());
        let mut bad_multi = vec![make_test_part_face(vec![
            vec![PartUse { edge: 0, forward: true, given: None }],
            vec![PartUse { edge: 99, forward: true, given: None }],
        ])];
        assert!(join_touching_loops(&mut bad_multi, &[make_test_part_edge(0, 1)]).is_err());
    }

    #[test]
    fn join_touching_loops_parity_chains_stars_multi_shared_and_self_touching() {
        // Forward chain of 16 loops: L0-L1-L2-...-L15.
        let mut next_v: u32 = 100;
        let forward_chain: Vec<Vec<u32>> = (0u32..16u32)
            .map(|i: u32| {
                let a = i;
                let b = i + 1;
                let c = next_v;
                let d = next_v + 1;
                next_v += 2;
                vec![c, a, d, b]
            })
            .collect();
        let (face, edges) = build_face_from_vertex_cycles(&forward_chain, true, true);
        assert_join_touching_loops_parity("forward chain of 16", &[face], &edges);

        // Reverse chain where L0 connects to L15, L15 to L14, ..., L2 to L1: forces repeated
        // decreasing `b` selections as new vertices enter L0.
        let mut rev_chain = forward_chain.clone();
        rev_chain[1..].reverse();
        let (face, edges) = build_face_from_vertex_cycles(&rev_chain, true, true);
        assert_join_touching_loops_parity("reverse chain of 16", &[face], &edges);

        // Star / hub vertex shared by 6 loops (hub at varying positions inside each loop).
        let star = vec![vec![10, 11, 0, 12], vec![20, 0, 21], vec![0, 30, 31, 32], vec![40, 41, 42, 0], vec![50, 0, 51, 52], vec![60, 61, 0]];
        let (face, edges) = build_face_from_vertex_cycles(&star, true, true);
        assert_join_touching_loops_parity("6-loop star hub", &[face], &edges);

        // Two stars attached to one base loop, with the earlier vertex touching a higher loop index.
        let two_stars =
            vec![vec![100, 1, 101, 2, 102], vec![200, 2, 201], vec![202, 2, 203], vec![204, 2, 205], vec![300, 1, 301], vec![302, 1, 303]];
        let (face, edges) = build_face_from_vertex_cycles(&two_stars, true, true);
        assert_join_touching_loops_parity("two stars on one base loop", &[face], &edges);

        // Multiple shared vertices between two loops + post-splice vertex order change.
        let multi_shared = vec![vec![0, 1, 2], vec![1, 3], vec![2, 3]];
        let (face, edges) = build_face_from_vertex_cycles(&multi_shared, true, true);
        assert_join_touching_loops_parity("post-splice order changes first shared vertex", &[face], &edges);

        // Self-touching / repeated vertices inside one loop (fast path) and across two loops.
        let self_only = vec![vec![0, 1, 0, 2], vec![10, 11, 10, 12]];
        let (face, edges) = build_face_from_vertex_cycles(&self_only, true, true);
        assert_join_touching_loops_parity("self-touching disjoint loops", &[face], &edges);

        let self_and_cross = vec![vec![5, 1, 6, 1, 7], vec![8, 1, 9, 1], vec![10, 6, 11, 1]];
        let (face, edges) = build_face_from_vertex_cycles(&self_and_cross, true, true);
        assert_join_touching_loops_parity("repeated vertices inside la and lb", &[face], &edges);

        // Interleaved transitive merge unlocking smaller active `b`, multi-shared vertices,
        // repeated vertices in `lb`, and an untouched disjoint loop.
        let interleaved = vec![vec![0, 1, 2], vec![3, 4], vec![2, 5, 1], vec![5, 6, 4], vec![7, 8], vec![6, 3, 6]];
        let (face, edges) = build_face_from_vertex_cycles(&interleaved, true, true);
        assert_join_touching_loops_parity("interleaved transitive multi-shared graph", &[face], &edges);
    }

    #[test]
    fn join_touching_loops_parity_randomized_dense_graphs() {
        let mut rng_state: u64 = 0x9E37_79B9_7F4A_7C15;
        let mut next_u64 = || -> u64 {
            rng_state = rng_state.wrapping_add(0x9E37_79B9_7F4A_7C15);
            let mut z = rng_state;
            z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
            z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
            z ^ (z >> 31)
        };

        // 32 dense small multi-merge graphs (high vertex collision rate, repeated vertices, 1-edge loops).
        for seed in 0usize..32usize {
            let num_loops: usize = 3 + (next_u64() as usize % 18);
            let num_verts: u32 = 3 + (next_u64() as u32 % 12);
            let mut cycles: Vec<Vec<u32>> = Vec::with_capacity(num_loops);
            for _ in 0usize..num_loops {
                let len: usize = 1 + (next_u64() as usize % 8);
                let mut cycle: Vec<u32> = Vec::with_capacity(len);
                for _ in 0usize..len {
                    cycle.push((next_u64() as u32) % num_verts);
                }
                cycles.push(cycle);
            }
            let (face, edges) = build_face_from_vertex_cycles(&cycles, true, true);
            assert_join_touching_loops_parity(&format!("dense random seed {seed}"), &[face], &edges);
        }

        // 32 medium sparse/clustered graphs (mix of disjoint loops, chains, stars, multi-touches).
        for seed in 0usize..32usize {
            let num_loops: usize = 20 + (next_u64() as usize % 61);
            let num_verts: u32 = 30 + (next_u64() as u32 % 140);
            let mut cycles: Vec<Vec<u32>> = Vec::with_capacity(num_loops);
            for _ in 0usize..num_loops {
                let len: usize = 2 + (next_u64() as usize % 5);
                let mut cycle: Vec<u32> = Vec::with_capacity(len);
                for _ in 0usize..len {
                    cycle.push((next_u64() as u32) % num_verts);
                }
                cycles.push(cycle);
            }
            let (face, edges) = build_face_from_vertex_cycles(&cycles, true, false);
            assert_join_touching_loops_parity(&format!("medium random seed {seed}"), &[face], &edges);
        }
    }

    #[test]
    #[ignore = "A+B performance benchmark for #27238; run with --release -- --ignored --nocapture"]
    fn bench_join_touching_loops_ab() {
        let measure = |label: &str, base_faces: &[PartFace], edges: &[PartEdge], iters: usize| {
            // Warmup + bit-exact parity assertion.
            let mut before_ref = clone_part_faces(base_faces);
            let mut after_ref = clone_part_faces(base_faces);
            naive_join_touching_loops(&mut before_ref, edges).unwrap();
            join_touching_loops(&mut after_ref, edges).unwrap();
            assert_eq!(snapshot_face_loops(&after_ref), snapshot_face_loops(&before_ref), "{label}: parity mismatch");

            let mut before_total = std::time::Duration::ZERO;
            let mut after_total = std::time::Duration::ZERO;
            for _ in 0usize..iters {
                let mut f_before = clone_part_faces(base_faces);
                let t0 = web_time::Instant::now();
                naive_join_touching_loops(std::hint::black_box(f_before.as_mut_slice()), std::hint::black_box(edges)).unwrap();
                before_total += t0.elapsed();
                std::hint::black_box(&f_before);

                let mut f_after = clone_part_faces(base_faces);
                let t1 = web_time::Instant::now();
                join_touching_loops(std::hint::black_box(f_after.as_mut_slice()), std::hint::black_box(edges)).unwrap();
                after_total += t1.elapsed();
                std::hint::black_box(&f_after);
            }

            let before_ms = before_total.as_secs_f64() * 1000.0 / iters as f64;
            let after_ms = after_total.as_secs_f64() * 1000.0 / iters as f64;
            let speedup = if after_ms > 0.0 { before_ms / after_ms } else { f64::INFINITY };
            println!(
                "bench_join_touching_loops_ab [{label}]: before_ms={before_ms:.3} after_ms={after_ms:.3} speedup={speedup:.1}x (loops: {} -> {})",
                base_faces[0].loops.len(),
                after_ref[0].loops.len()
            );
        };

        // Scenario 1: L = 1000 loops (4 edges each) with 1 touching pair at the end.
        let mut s1_cycles: Vec<Vec<u32>> = (0u32..1000u32).map(|i: u32| vec![4 * i, 4 * i + 1, 4 * i + 2, 4 * i + 3]).collect();
        s1_cycles[999][2] = s1_cycles[998][1];
        let (s1_face, s1_edges) = build_face_from_vertex_cycles(&s1_cycles, false, false);
        measure("L=1000_1_touching_pair", &[s1_face], &s1_edges, 5);

        // Scenario 2: L = 500 loops (4 edges each) with 50 touching merges (10 chains of 5 + 10 pairs).
        let mut s2_cycles: Vec<Vec<u32>> = (0u32..500u32).map(|i: u32| vec![4 * i, 4 * i + 1, 4 * i + 2, 4 * i + 3]).collect();
        // 10 chains of 5 loops (40 merges), placed near the tail so naive scans heavily.
        for c in 0usize..10usize {
            let base = 400 + c * 5;
            for step in 0usize..4usize {
                s2_cycles[base + step + 1][0] = s2_cycles[base + step][2];
            }
        }
        // 10 touching pairs (10 merges) spread across the remaining loops.
        for p in 0usize..10usize {
            let a = 50 + p * 30;
            let b = a + 15;
            s2_cycles[b][1] = s2_cycles[a][3];
        }
        let (s2_face, s2_edges) = build_face_from_vertex_cycles(&s2_cycles, false, false);
        measure("L=500_50_merges_chains_and_pairs", &[s2_face], &s2_edges, 3);

        // Scenario 3: L = 1000 disjoint loops (fast path).
        let s3_cycles: Vec<Vec<u32>> = (0u32..1000u32).map(|i: u32| vec![4 * i, 4 * i + 1, 4 * i + 2, 4 * i + 3]).collect();
        let (s3_face, s3_edges) = build_face_from_vertex_cycles(&s3_cycles, false, false);
        measure("L=1000_disjoint_fast_path", &[s3_face], &s3_edges, 20);
    }
}
