//! The swept volume of a convex polyhedron under any rigid motion ([`Rigid`]: moves done
//! together), as one closed shell: a cube tumbling through space.
//!
//! # Derivation
//!
//! The motion carries a point `p` of the polyhedron `P` to `M(t) p`, `t` from 0 to 1. A point
//! `x` held still moves in the body along `p(t) = M(t)⁻¹ x`, and is swept when that path meets
//! `P`. Its height over the plane of a face `F` is `h(t) = n · p(t) − d`, and `F` is *in front*
//! where it moves out over the point, `g = −h′ > 0`. A rigid motion's velocity is affine in the
//! point, so `g` is affine on each flat face: `F`'s front part is cut off by one straight line,
//! its characteristic. A face's corners cross its characteristic at isolated times (events).
//!
//! A point on the boundary of the swept volume `S` is touched by the moving `P` and never lies
//! strictly inside it. So it is
//! - on a face not in front at the motion's start, or one in front at its end;
//! - or touched at a time between them by a point of `P`'s boundary its path only grazes: on an
//!   edge with one of its two faces in front and the other not (that edge's *wall*, ruled
//!   between its corners' paths, exactly: `M(t)` is affine), or on a face's characteristic where
//!   `h″ ≥ 0`. Where `h″ < 0` its path is inside `P` just before and after.
//!
//! Those sheets hold the whole boundary of `S`. [`shell`] trims them to it: along the corners'
//! paths, along the characteristics' crossings with the edges, and along the creases where the
//! envelope folds back through itself ([`crease`]). Then [`proof`] shows, from bounds on the
//! motion and not from samples, that the shell is `S`'s boundary, or it is refused.
//!
//! Each path is a cubic through the exact points and velocities (Hermite, `C¹`), halved until the
//! exact point at the quarters and middle of every span lies within the tolerance. Both faces
//! along an edge are built on that edge's one wall, fitted once over the whole motion.
//!
//! # Refusals (never a wrong body)
//!
//! A polyhedron that is not convex; a corner on its face's characteristic at the motion's start or
//! end or touching it without crossing, or two corners of one face crossing at once; a
//! characteristic that bends both ways ([`Refusal::Cusp`]); a path that does not fit; a shell not
//! proved to be the swept volume's boundary ([`Refusal::Unproved`]), as where the body comes back
//! through where it has been.
//!
//! Upstream: none (not in SMLib).
//!
//! Deviations: no upstream counterpart.

mod crease;
mod fits;
mod proof;
mod shell;

use super::moves::{BackBounds, Rigid};
use super::{add, cross, dot, mul, norm, sub, unit, Refusal, V};
use crate::eval::geometry::{Curve, Curve2, Surface};
use fits::{fit_together, Path};

/// The even times the motion's bounds are taken at.
const BOUND_TIMES: usize = 256;

/// A convex polyhedron: its corners, and each face as its corners' indices running
/// counter-clockwise seen from outside.
#[derive(Clone, Debug, PartialEq)]
pub struct Polyhedron {
    /// The corners.
    pub vertices: Vec<V>,
    /// Each face's corners, counter-clockwise seen from outside (turned to be, where not).
    pub faces: Vec<Vec<usize>>,
}

/// A swept volume's boundary, as the parts of a closed shell: its corners, its edges and its
/// faces, each face's first loop counter-clockwise about its surface's natural normal and the
/// loops round its holes clockwise.
#[derive(Clone, Debug, PartialEq)]
pub struct Piece {
    /// The corners.
    pub vertices: Vec<V>,
    /// The edges, between corners.
    pub edges: Vec<PieceEdge>,
    /// The faces, bounded by edges.
    pub faces: Vec<PieceFace>,
}

/// An edge of a [`Piece`]: its curve over `interval`, from `vertices[0]` to `vertices[1]`.
#[derive(Clone, Debug, PartialEq)]
pub struct PieceEdge {
    /// The curve it lies on.
    pub curve: Curve,
    /// The curve's parameters it spans.
    pub interval: [f64; 2],
    /// Its start and end corners.
    pub vertices: [usize; 2],
}

/// A face of a [`Piece`]: its surface over `domain`, whether the surface's natural normal points
/// out of the piece, and its loops.
#[derive(Clone, Debug, PartialEq)]
pub struct PieceFace {
    /// The surface it lies on.
    pub surface: Surface,
    /// The surface's parameters around its loop.
    pub domain: [[f64; 2]; 2],
    /// Whether the surface's natural normal points out of the piece.
    pub outward: bool,
    /// Its loops, the outer one first.
    pub loops: Vec<Vec<PieceUse>>,
}

/// An edge as a face's loop runs it: `forward` from its start to its end, and the edge in the
/// face's parameters over the edge's interval.
#[derive(Clone, Debug, PartialEq)]
pub struct PieceUse {
    /// The edge.
    pub edge: usize,
    /// Whether the loop runs it from its start to its end.
    pub forward: bool,
    /// The edge in the face's parameters, over the edge's interval.
    pub pcurve: Curve2,
}

/// The swept volume of a polyhedron, and how near the exact one it is.
#[derive(Clone, Debug, PartialEq)]
pub struct Envelope {
    /// Its boundary.
    pub shell: Piece,
    /// The largest distance measured between a fitted path or surface and the exact one.
    pub error: f64,
    /// The distance within which the shell was proved to be the swept volume's boundary: a
    /// point farther than this from the shell is swept if and only if the shell holds it.
    pub proved: f64,
}

impl Envelope {
    /// The tolerance its edges and corners are good to on their faces: ten times the largest
    /// distance measured, which was measured at a few places of each span.
    #[must_use]
    pub fn edge_tolerance(&self) -> f64 {
        10.0 * self.error
    }
}

/// What every part of one envelope shares: the polyhedron, the motion, each face's outward
/// normal and plane, bounds on the motion and each corner's fitted path.
struct Ctx<'a> {
    poly: &'a Polyhedron,
    moves: &'a dyn Rigid,
    normals: Vec<V>,
    /// Each face's plane: `n · p = d` on it.
    offsets: Vec<f64>,
    bounds: BackBounds,
    /// The size of the polyhedron.
    size: f64,
    tolerance: f64,
    /// Each corner's path over the whole motion (knots shared by all).
    path_knots: Vec<f64>,
    paths: Vec<Vec<V>>,
    /// The largest distance measured between a corner's fitted path and its own.
    fitted: f64,
    /// Whether the caller has stopped the work.
    cancelled: &'a dyn Fn() -> bool,
}

impl Ctx<'_> {
    /// How fast the body point `p` of a face of outward normal `n` moves out over what it passes
    /// at `t`.
    fn g(&self, p: V, n: V, t: f64) -> f64 {
        let (q, v) = self.moves.at_with_velocity(p, t);
        let nw = sub(self.moves.at(add(p, n), t), q);
        dot(nw, v)
    }

    /// The world normal of face `f` at `t`.
    fn normal(&self, f: usize, t: f64) -> Option<V> {
        let n = *self.normals.get(f)?;
        unit(sub(self.moves.at(n, t), self.moves.at([0.0; 3], t)))
    }

    /// The point of the edge `r` at the fraction `s` from its lower corner, in the body.
    fn on_rim(&self, r: &shell::Rim, s: f64) -> Result<V, Refusal> {
        let p = |c: usize| self.poly.vertices.get(c).copied().ok_or(Refusal::NotConvex);
        let (a, b) = (p(r.corners[0])?, p(r.corners[1])?);
        Ok(add(mul(a, 1.0 - s), mul(b, s)))
    }

    /// How deep the point `x` lies inside the solid at `t`: the least depth under its faces'
    /// planes.
    fn depth_at(&self, x: V, t: f64) -> f64 {
        let p = self.moves.back(x, t);
        self.normals
            .iter()
            .zip(&self.offsets)
            .map(|(n, d)| d - dot(*n, p))
            .fold(f64::INFINITY, f64::min)
    }

    /// The wall of the edge between corners `a < b`: `u` from `a` (0) to `b` (1), `v` the
    /// motion's `t`.
    fn wall(&self, a: usize, b: usize) -> Option<Surface> {
        Some(Surface::Spline {
            u_knots: vec![0.0, 0.0, 1.0, 1.0],
            v_knots: self.path_knots.clone(),
            points: vec![self.paths.get(a)?.clone(), self.paths.get(b)?.clone()],
        })
    }
}

/// `i` counted round a loop of `m`.
fn wrapped(i: usize, m: usize) -> usize {
    i.checked_rem(m).unwrap_or(0)
}

/// The tolerance the envelope of `poly` under `moves` is fitted to: a hundredth of
/// [`super::moves::tolerance`] (a billionth of the larger of the polyhedron's size and how far
/// it moves), so the volume it bounds is good to far better than a millionth.
#[must_use]
pub fn tolerance(poly: &Polyhedron, moves: &dyn Rigid) -> f64 {
    let first = poly.vertices.first().copied().unwrap_or([0.0; 3]);
    let radius = poly
        .vertices
        .iter()
        .map(|p| norm(sub(*p, first)))
        .fold(0.0, f64::max);
    super::moves::tolerance(moves, first, radius) * 1e-2
}

/// The swept volume of `poly` under `moves` over `t` from 0 to 1: its boundary as one closed
/// shell, each path and surface within `tolerance` of the exact one, proved to be that boundary.
///
/// # Errors
/// - [`Refusal::NotConvex`] for a polyhedron that is not closed, flat-faced and convex;
/// - [`Refusal::Motion`] for a motion that moves nothing, is not finite or has no bounds
///   ([`Rigid::back_bounds`]);
/// - [`Refusal::Grazing`] for a corner on its face's characteristic at the motion's start or end,
///   touching it without crossing, or two corners of one face crossing at once;
/// - [`Refusal::Cusp`] for a characteristic that bends both ways;
/// - [`Refusal::Region`] for sheets whose loops do not close;
/// - [`Refusal::Fit`] for a path that does not fit within the tolerance on the most spans;
/// - [`Refusal::Cancelled`] where `cancelled` says so, asked now and then;
/// - [`Refusal::Unproved`] for a shell not proved to be the swept volume's boundary.
pub fn envelope(
    poly: &Polyhedron,
    moves: &dyn Rigid,
    tolerance: f64,
    cancelled: &dyn Fn() -> bool,
) -> Result<Envelope, Refusal> {
    let oriented = oriented(poly)?;
    let normals = checked_normals(&oriented)?;
    let ctx = context(&oriented, normals, moves, tolerance, cancelled)?;
    let tracks = shell::tracks(&ctx)?;
    let (shell, sheets, error) = shell::shell(&ctx, &tracks)?;
    let proved = proof::prove(&ctx, &tracks, &shell, &sheets)?;
    Ok(Envelope {
        shell,
        error: error.max(ctx.fitted),
        proved,
    })
}

/// The motion's bounds ([`Rigid::back_bounds`]) over every place `poly` is carried to, sharpened:
/// taken at even times, each good for the times nearer it than the next by what the bounds one
/// order up allow.
fn bounds(poly: &Polyhedron, moves: &dyn Rigid) -> Option<BackBounds> {
    let count = poly.vertices.len() as f64;
    let centre = mul(
        poly.vertices.iter().fold([0.0; 3], |s, p| add(s, *p)),
        1.0 / count,
    );
    let size = poly
        .vertices
        .iter()
        .map(|p| norm(sub(*p, centre)))
        .fold(0.0, f64::max);
    let whole = moves.back_bounds(centre, moves.reach(centre, size)?)?;
    let times = (0..=BOUND_TIMES).map(|k| k as f64 / BOUND_TIMES as f64);
    let half = 0.5 / BOUND_TIMES as f64;
    // a ball that holds every place it is carried to
    let places: Vec<V> = times.clone().map(|t| moves.at(centre, t)).collect();
    let (lo, hi) = places.iter().fold(
        ([f64::INFINITY; 3], [f64::NEG_INFINITY; 3]),
        |(lo, hi), p| {
            (
                [lo[0].min(p[0]), lo[1].min(p[1]), lo[2].min(p[2])],
                [hi[0].max(p[0]), hi[1].max(p[1]), hi[2].max(p[2])],
            )
        },
    );
    let middle = mul(add(lo, hi), 0.5);
    let far = places
        .iter()
        .map(|p| norm(sub(*p, middle)))
        .fold(0.0, f64::max);
    let radius = far + size + whole.speed * half;
    let mut out = BackBounds {
        speed: 0.0,
        second: 0.0,
        ..moves.back_bounds(middle, radius)?
    };
    let turning = out.turning;
    let (second, third) = (whole.second, out.third.min(whole.third));
    out.third = third;
    for t in times {
        let [_, v, a] = moves.back_jet(middle, t)?;
        out.second = out
            .second
            .max(norm(a) + turning * turning * radius + third * half);
        out.speed = out.speed.max(norm(v) + turning * radius + second * half);
    }
    Some(out)
}

fn context<'a>(
    poly: &'a Polyhedron,
    normals: Vec<V>,
    moves: &'a dyn Rigid,
    tolerance: f64,
    cancelled: &'a dyn Fn() -> bool,
) -> Result<Ctx<'a>, Refusal> {
    if !(tolerance > 0.0 && tolerance.is_finite()) {
        return Err(Refusal::Motion);
    }
    let offsets = poly
        .faces
        .iter()
        .zip(&normals)
        .map(|(f, n)| Some(dot(*n, *poly.vertices.get(*f.first()?)?)))
        .collect::<Option<Vec<_>>>()
        .ok_or(Refusal::NotConvex)?;
    let first = *poly.vertices.first().ok_or(Refusal::NotConvex)?;
    let size = poly
        .vertices
        .iter()
        .map(|p| norm(sub(*p, first)))
        .fold(0.0, f64::max);
    let bounds = bounds(poly, moves).ok_or(Refusal::Motion)?;
    // every corner's path over the whole motion, on one set of spans
    let funcs: Vec<_> = poly
        .vertices
        .iter()
        .map(|&p| move |t: f64| Some(moves.at_with_velocity(p, t)))
        .collect();
    let refs: Vec<(Path<'_, 3>, f64)> = funcs
        .iter()
        .map(|f| (f as Path<'_, 3>, tolerance))
        .collect();
    let (fits, fitted) = fit_together::<3>([0.0, 1.0], &refs)?;
    let path_knots = fits.first().ok_or(Refusal::NotConvex)?.0.clone();
    let paths = fits.into_iter().map(|f| f.1).collect();
    Ok(Ctx {
        poly,
        moves,
        normals,
        offsets,
        bounds,
        size,
        tolerance,
        path_knots,
        paths,
        fitted,
        cancelled,
    })
}

/// `poly` with each face turned to run counter-clockwise seen from outside: a face whose
/// corners all lie on the side its corners' order turns toward is turned over.
fn oriented(poly: &Polyhedron) -> Result<Polyhedron, Refusal> {
    let mut out = poly.clone();
    for face in &mut out.faces {
        let pts: Vec<V> = face
            .iter()
            .map(|&i| poly.vertices.get(i).copied())
            .collect::<Option<_>>()
            .ok_or(Refusal::NotConvex)?;
        let mut nn = [0.0; 3];
        for (p, q) in pts.iter().zip(pts.iter().cycle().skip(1)) {
            nn = add(nn, cross(*p, *q));
        }
        let n = unit(nn).ok_or(Refusal::NotConvex)?;
        let o = *pts.first().ok_or(Refusal::NotConvex)?;
        // the farthest corner on either side of the face's plane
        let (lo, hi) = poly.vertices.iter().fold((0.0f64, 0.0f64), |(lo, hi), p| {
            let h = dot(n, sub(*p, o));
            (lo.min(h), hi.max(h))
        });
        if hi > -lo {
            face.reverse();
        }
    }
    Ok(out)
}

/// Each face's outward unit normal, `poly` checked closed (each edge used once each way by two
/// faces), flat-faced and convex (every corner on or inside every face's plane, each face a
/// convex polygon turning counter-clockwise about its normal).
fn checked_normals(poly: &Polyhedron) -> Result<Vec<V>, Refusal> {
    let vs = &poly.vertices;
    if vs.len() < 4 || poly.faces.len() < 4 || vs.iter().any(|p| !super::finite(*p)) {
        return Err(Refusal::NotConvex);
    }
    let (mut lo, mut hi) = ([f64::INFINITY; 3], [f64::NEG_INFINITY; 3]);
    for p in vs {
        for ((l, h), x) in lo.iter_mut().zip(hi.iter_mut()).zip(p) {
            *l = l.min(*x);
            *h = h.max(*x);
        }
    }
    let size = norm(sub(hi, lo));
    if size <= 0.0 {
        return Err(Refusal::NotConvex);
    }
    let flat = 1e-9 * size;
    let mut normals = Vec::new();
    let mut uses: std::collections::BTreeMap<(usize, usize), usize> =
        std::collections::BTreeMap::new();
    for face in &poly.faces {
        if face.len() < 3 {
            return Err(Refusal::NotConvex);
        }
        let pts: Vec<V> = face
            .iter()
            .map(|&i| vs.get(i).copied())
            .collect::<Option<_>>()
            .ok_or(Refusal::NotConvex)?;
        // Newell's normal
        let mut nn = [0.0; 3];
        for (p, q) in pts.iter().zip(pts.iter().cycle().skip(1)) {
            nn = add(nn, cross(*p, *q));
        }
        let n = unit(nn).ok_or(Refusal::NotConvex)?;
        let o = *pts.first().ok_or(Refusal::NotConvex)?;
        if vs.iter().any(|p| dot(n, sub(*p, o)) > flat) {
            return Err(Refusal::NotConvex);
        }
        if pts.iter().any(|p| dot(n, sub(*p, o)).abs() > flat) {
            return Err(Refusal::NotConvex);
        }
        let m = pts.len();
        for k in 0..m {
            let at = |i: usize| pts.get(wrapped(i, m)).copied().ok_or(Refusal::NotConvex);
            let (a, b, c) = (at(k)?, at(k + 1)?, at(k + 2)?);
            if dot(cross(sub(b, a), sub(c, b)), n) <= flat * size {
                return Err(Refusal::NotConvex);
            }
            let id = |i: usize| face.get(wrapped(i, m)).copied().ok_or(Refusal::NotConvex);
            *uses.entry((id(k)?, id(k + 1)?)).or_insert(0) += 1;
        }
        normals.push(n);
    }
    for (&(a, b), &count) in &uses {
        if count != 1 || uses.get(&(b, a)) != Some(&1) {
            return Err(Refusal::NotConvex);
        }
    }
    Ok(normals)
}

/// Whether `piece` is a closed shell its faces' orientations agree on: every edge used twice,
/// once each way seen from outside.
fn consistent(piece: &Piece) -> Result<(), Refusal> {
    let mut seen: Vec<Vec<bool>> = vec![Vec::new(); piece.edges.len()];
    for face in &piece.faces {
        for u in face.loops.iter().flatten() {
            seen.get_mut(u.edge)
                .ok_or(Refusal::Fit)?
                .push(u.forward == face.outward);
        }
    }
    if seen
        .iter()
        .all(|s| matches!(s.as_slice(), [a, b] if a != b))
    {
        Ok(())
    } else {
        Err(Refusal::Fit)
    }
}

#[cfg(test)]
mod tests {
    use super::super::moves::Moves;
    use super::super::Motion;
    use super::fits::spline_point;
    use super::*;
    use crate::math::det;

    fn cube(lo: V, hi: V) -> Polyhedron {
        let v = |i: usize| {
            [
                if i & 1 == 0 { lo[0] } else { hi[0] },
                if i & 2 == 0 { lo[1] } else { hi[1] },
                if i & 4 == 0 { lo[2] } else { hi[2] },
            ]
        };
        Polyhedron {
            vertices: (0..8).map(v).collect(),
            faces: vec![
                vec![0, 2, 3, 1], // z low
                vec![4, 5, 7, 6], // z high
                vec![0, 1, 5, 4], // y low
                vec![2, 6, 7, 3], // y high
                vec![0, 4, 6, 2], // x low
                vec![1, 3, 7, 5], // x high
            ],
        }
    }

    #[test]
    fn a_cube_is_convex_and_a_dented_one_is_not() {
        let c = cube([0.0; 3], [1.0; 3]);
        assert!(checked_normals(&c).is_ok());
        let mut d = c.clone();
        d.vertices[7] = [0.5, 0.5, 0.5];
        assert_eq!(checked_normals(&d), Err(Refusal::NotConvex));
    }

    /// A point and the two derivatives of a sheet: a plane, or a wall ruled in `u`.
    fn sheet_at(s: &Surface, q: [f64; 2]) -> [V; 3] {
        match s {
            Surface::Plane {
                origin,
                u_axis,
                v_axis,
            } => [
                add(*origin, add(mul(*u_axis, q[0]), mul(*v_axis, q[1]))),
                *u_axis,
                *v_axis,
            ],
            Surface::Spline {
                v_knots, points, ..
            } => {
                let at = |i: usize, v: f64| spline_point(v_knots, &points[i], v).unwrap();
                let (lo, hi) = (v_knots[0], v_knots[v_knots.len() - 1]);
                let h = 1e-5;
                let slope = |i: usize| {
                    let (a, b) = ((q[1] - h).max(lo), (q[1] + h).min(hi));
                    mul(sub(at(i, b), at(i, a)), 1.0 / (b - a))
                };
                let mix = |a: V, b: V| add(mul(a, 1.0 - q[0]), mul(b, q[0]));
                let (a, b) = (at(0, q[1]), at(1, q[1]));
                [mix(a, b), sub(b, a), mix(slope(0), slope(1))]
            }
            _ => panic!("a plane or a wall"),
        }
    }

    /// The volume a shell bounds, by the divergence theorem on each face and Green's on its
    /// loops: independent of the kernel's own measure.
    fn volume(shell: &Piece) -> f64 {
        const G: [(f64, f64); 3] = [
            (-0.774_596_669_241_483_4, 5.0 / 9.0),
            (0.0, 8.0 / 9.0),
            (0.774_596_669_241_483_4, 5.0 / 9.0),
        ];
        let mut total = 0.0;
        for face in &shell.faces {
            let mut sum = 0.0;
            for u in face.loops.iter().flatten() {
                let Curve2::Spline { knots, points } = &u.pcurve else {
                    panic!("a spline");
                };
                let [t0, t1] = shell.edges[u.edge].interval;
                let mut cuts: Vec<f64> = (0..=400)
                    .map(|k| t0 + (t1 - t0) * f64::from(k) / 400.0)
                    .collect();
                cuts.extend(knots.iter().filter(|k| **k > t0 && **k < t1));
                cuts.sort_by(f64::total_cmp);
                for w in cuts.windows(2) {
                    let (mid, half) = (0.5 * (w[0] + w[1]), 0.5 * (w[1] - w[0]));
                    let at = |t: f64| spline_point(knots, points, t).unwrap();
                    let dv = at(w[1])[1] - at(w[0])[1];
                    for (x, wx) in G {
                        let q = at(mid + half * x);
                        let mut inner = 0.0;
                        for (y, wy) in G {
                            let p = [0.5 * q[0] * (1.0 + y), q[1]];
                            let [s, su, sv] = sheet_at(&face.surface, p);
                            inner += 0.5 * q[0] * wy * dot(s, cross(su, sv)) / 3.0;
                        }
                        // the pcurve's own speed is near even over so short a stretch
                        sum += 0.5 * wx * inner * dv * if u.forward { 1.0 } else { -1.0 };
                    }
                }
            }
            total += if face.outward { sum } else { -sum };
        }
        total
    }

    /// The tumbling cube of `solidcore-ops`' swept volume tests.
    fn tumbling() -> (Polyhedron, Moves) {
        let deg = |d: f64| d * std::f64::consts::PI / 180.0;
        let x = [1.0, 0.0, 0.0];
        let z = [0.0, 0.0, 1.0];
        let b = [0.0, 0.5, 0.5];
        let mut c = cube([2.4, -0.6, 1.4], [3.6, 0.6, 2.6]);
        // the steps done one after the other: the first whole, then the second whole
        for v in &mut c.vertices {
            let p = Motion::Turn {
                point: [2.0, 0.0, 0.0],
                axis: z,
                angle: deg(-18.75),
            }
            .at(*v, 1.0);
            *v = Motion::Turn {
                point: b,
                axis: x,
                angle: deg(75.0),
            }
            .at(p, 1.0);
        }
        let (cs, sn) = (det::cos(deg(75.0)), det::sin(deg(75.0)));
        let a_point = [
            2.0,
            0.5 + (-0.5) * cs - (-0.5) * sn,
            0.5 + (-0.5) * sn + (-0.5) * cs,
        ];
        let moves = Moves {
            steps: vec![
                Motion::Turn {
                    point: a_point,
                    axis: [0.0, -sn, cs],
                    angle: deg(37.5),
                },
                Motion::Turn {
                    point: b,
                    axis: x,
                    angle: deg(-150.0),
                },
            ],
        };
        (c, moves)
    }

    #[test]
    fn a_tumbling_cube_has_one_shell() {
        let (c, moves) = tumbling();
        let rigid = moves.rigid().unwrap();
        let oriented = oriented(&c).unwrap();
        let normals = checked_normals(&oriented).unwrap();
        let ctx = context(&oriented, normals, &rigid, tolerance(&c, &rigid), &|| false).unwrap();
        let tracks = shell::tracks(&ctx).unwrap();
        let (shell, sheets, error) = shell::shell(&ctx, &tracks).unwrap();
        assert!(error < 1e-6 * ctx.size);
        // every edge is drawn on its faces over its own interval
        for u in shell.faces.iter().flat_map(|f| f.loops.iter().flatten()) {
            let Curve2::Spline { knots, .. } = &u.pcurve else {
                panic!("a spline");
            };
            let interval = shell.edges[u.edge].interval;
            assert_eq!([knots[0], knots[knots.len() - 1]], interval);
        }
        // the volume the fine union of the cube's places comes to (the test of the same motion
        // in `solidcore-ops`)
        assert!((volume(&shell) - 11.099_319_388_25).abs() < 1e-6);
        let proved = proof::prove(&ctx, &tracks, &shell, &sheets).unwrap();
        assert!(proved < 1e-4 * ctx.size);
        // with a face left out it is not the boundary
        let last = shell.faces.len() - 1;
        assert!(matches!(sheets[last], shell::Sheet::Line(..)));
        for i in [0, 9, 18, last] {
            let (mut less, mut on) = (shell.clone(), sheets.clone());
            less.faces.remove(i);
            on.remove(i);
            assert_eq!(
                proof::prove(&ctx, &tracks, &less, &on),
                Err(Refusal::Unproved),
                "without face {i} on {:?}",
                sheets[i]
            );
        }
    }

    fn turn(point: V, axis: V, degrees: f64) -> Motion {
        Motion::Turn {
            point,
            axis,
            angle: degrees * std::f64::consts::PI / 180.0,
        }
    }

    /// Whole envelopes against the share of a box's points the solid is over at some time, each
    /// point's greatest depth sought on its own: within four of that count's deviations.
    #[test]
    fn envelopes_hold_what_random_points_say_is_swept() {
        const POINTS: u32 = 6000;
        let c = cube([0.0; 3], [1.0; 3]);
        let wedge = Polyhedron {
            vertices: vec![[0.0; 3], [1.0, 0.0, 0.0], [0.1, 1.0, 0.0], [0.2, 0.3, 1.0]],
            faces: vec![vec![0, 2, 1], vec![0, 1, 3], vec![1, 2, 3], vec![2, 0, 3]],
        };
        let mid = [0.5; 3];
        let cases = [
            (
                c.clone(),
                vec![
                    turn(mid, [1.0, 0.2, 0.3], 90.0),
                    Motion::Slide {
                        by: [0.5, 3.0, 0.3],
                    },
                ],
            ),
            (
                c,
                vec![
                    turn(mid, [1.0, 0.0, 0.0], 90.0),
                    Motion::Slide {
                        by: [3.0, 0.0, 0.0],
                    },
                ],
            ),
            (
                wedge,
                vec![
                    turn(mid, [1.0, 0.2, 0.3], 60.0),
                    Motion::Slide {
                        by: [0.5, 3.0, 0.3],
                    },
                ],
            ),
        ];
        for (case, (poly, steps)) in cases.into_iter().enumerate() {
            let moves = Moves { steps };
            let rigid = moves.rigid().unwrap();
            let fit = tolerance(&poly, &rigid);
            let swept = envelope(&poly, &rigid, fit, &|| false).unwrap();
            let oriented = oriented(&poly).unwrap();
            let normals = checked_normals(&oriented).unwrap();
            let ctx = context(&oriented, normals, &rigid, fit, &|| false).unwrap();
            let (mut lo, mut hi) = ([f64::INFINITY; 3], [f64::NEG_INFINITY; 3]);
            for q in &poly.vertices {
                for k in 0..=100 {
                    let y = rigid.at(*q, f64::from(k) / 100.0);
                    for i in 0..3 {
                        lo[i] = lo[i].min(y[i] - 0.01);
                        hi[i] = hi[i].max(y[i] + 0.01);
                    }
                }
            }
            let mut seed = 0x9e37_79b9_7f4a_7c15_u64;
            let mut random = |i: usize| {
                seed ^= seed << 13;
                seed ^= seed >> 7;
                seed ^= seed << 17;
                #[allow(clippy::cast_precision_loss)]
                let u = (seed >> 11) as f64 / (1u64 << 53) as f64;
                lo[i] + u * (hi[i] - lo[i])
            };
            let mut held = 0;
            for _ in 0..POINTS {
                let x = [random(0), random(1), random(2)];
                held += u32::from(shell::depth(&ctx, x) > 0.0);
            }
            let whole = (hi[0] - lo[0]) * (hi[1] - lo[1]) * (hi[2] - lo[2]);
            let share = f64::from(held) / f64::from(POINTS);
            let off = 4.0 * whole * (share * (1.0 - share) / f64::from(POINTS)).sqrt();
            let v = volume(&swept.shell);
            assert!(
                (v - share * whole).abs() < off,
                "case {case}: {v} against {} within {off}",
                share * whole
            );
        }
    }

    /// Motions that sweep through where they have been, or whose sheets have cusps, are refused:
    /// a whole turn, and a cube spun in place.
    #[test]
    fn what_is_not_one_plain_envelope_is_refused() {
        let far = cube([2.0, -0.5, -0.5], [3.0, 0.5, 0.5]);
        let round = Moves {
            steps: vec![turn([0.0; 3], [0.2, 0.3, 1.0], 360.0)],
        };
        let spun = Moves {
            steps: vec![turn([2.5, 0.0, 0.0], [0.2, 0.3, 1.0], 30.0)],
        };
        for moves in [round, spun] {
            let r = envelope(&far, &moves.rigid().unwrap(), 1e-8, &|| false);
            assert!(r.is_err(), "{r:?}");
        }
    }

    #[test]
    fn a_stopped_envelope_says_so() {
        let (c, moves) = tumbling();
        let r = envelope(&c, &moves.rigid().unwrap(), 1e-8, &|| true);
        assert_eq!(r, Err(Refusal::Cancelled));
    }

    #[test]
    fn a_slid_cube_is_one_shell() {
        let c = cube([0.0; 3], [1.0; 3]);
        let moves = Moves {
            steps: vec![Motion::Slide {
                by: [1.0, 0.5, 0.25],
            }],
        };
        let s = envelope(&c, &moves.rigid().unwrap(), 1e-9, &|| false).unwrap();
        // three faces behind, three in front, six walls
        assert_eq!(s.shell.faces.len(), 12);
        assert!(s.error <= 1e-9);
    }
}
