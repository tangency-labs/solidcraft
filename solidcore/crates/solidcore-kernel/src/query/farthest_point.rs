//! The point of a B-rep farthest from a given point, on its exact vertices, edges and trimmed
//! faces: branch and bound on their rational Bézier pieces, never on a tessellation.
//!
//! Upstream: none (not in SMLib).
//!
//! | Rust | Upstream |
//! |------|----------|
//! | [`farthest_point`], [`FarthestPoint`] | none |
//!
//! With a piece's homogeneous coordinates taken about the given point, `(X, Y, Z, W)`, the
//! squared distance is `N / W^2`, `N = X^2 + Y^2 + Z^2`. Both are Bernstein polynomials and `W^2`
//! has positive coefficients, so on the piece the squared distance lies between the least and the
//! greatest ratio of their coefficients. The search keeps the greatest value found so far and
//! takes the piece with the greatest bound next:
//!
//! 1. A piece whose bound is not above the greatest value found is done with.
//! 2. So is one along which the squared distance only rises or only falls one way (the
//!    coefficients of that derivative's numerator, `N' W - 2 N W'`, are all of one sign): the
//!    greatest value over a face or an edge is at a place where both derivatives are zero, on a
//!    border of a patch, at an end of an edge's piece (a crease or a corner may lie there), or on
//!    an edge or a vertex, and those are searched on their own.
//! 3. A piece of a face whose least value is above every edge's is crossed by no edge, so the
//!    face holds all of it or none: its middle, classified against the face's trims, decides.
//! 4. Any other piece is halved, the way its values differ most. The distance to a ball from its
//!    centre, or to a ring from its axis, is level one way, and a piece is never halved that way.
//!
//! The edges are searched first, so that 3. can go by their greatest value. The face of a plane
//! needs no search: the distance to a point has no greatest value inside a flat face.
//!
//! Deviations: none (no upstream counterpart). No recursion: the pieces wait on a heap, at most
//! [`MAX_CELLS`] are taken from it and none is halved more than [`MAX_DEPTH`] times.

use std::cmp::Ordering;
use std::collections::BinaryHeap;

use crate::blend::blend_corner::on_face::bezier_spans;
use crate::curve::curve::CurveKind;
use crate::geom::tol::zone_tol3d;
use crate::intersect::point_class::PointClassType;
use crate::kernel::Kernel;
use crate::math::{Point2, Point3};
use crate::offset::construction::bernstein::{Bernstein2, Binomials};
use crate::query::brep::LazyBrep;
use crate::query::face::p3::classify_uv;
use crate::surface::distance_bound::BezierPatches;
use crate::surface::surface::SurfaceKind;
use crate::topology::brep::p1 as bp1;
use crate::topology::{Brep, EdgeId, FaceId};
use crate::{Result, SolidError};

const OP: &str = "query::farthest_point::farthest_point";

/// The most pieces one search takes from its heap. A search of a ball, a ring or a spline body
/// takes a few hundred.
pub const MAX_CELLS: usize = 200_000;

/// The most times a piece is halved. Each way about 25 halvings make a piece level.
pub const MAX_DEPTH: usize = 120;

/// How far apart the squared distances over a piece may be, against the greatest of them, for
/// the piece to be level: the distance is then found to half of this, relatively.
const LEVEL: f64 = 1e-13;

/// How many rounding units of its coordinates a piece's points are taken to be off by.
const ROUNDING: f64 = 16.0 * f64::EPSILON;

/// The point of a B-rep farthest from a given point ([`farthest_point`]).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FarthestPoint {
    /// Its distance from the given point.
    pub distance: f64,
    /// The point, on a vertex, an edge or a face as it is trimmed.
    pub point: Point3,
}

/// What a piece is a part of, in whose parameters its rectangle lies.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Of {
    Edge(EdgeId),
    Face(FaceId),
}

/// A piece of an edge (level in `v`) or of a face or a border of one of its patches.
#[derive(Debug, Clone)]
struct Cell {
    of: Of,
    /// The squared distance's numerator `N`.
    n: Bernstein2,
    /// Its weight `W`.
    w: Bernstein2,
    /// Its rectangle, `[u0, u1, v0, v1]`.
    uv: [f64; 4],
    /// The bounds of the squared distance over it.
    lower: f64,
    upper: f64,
    /// Whether halving `u` parts its values more than halving `v`.
    along_u: bool,
    /// How far apart its values may be for it to be level.
    tol: f64,
    /// How far its face's trims may lie from its edges.
    zone: f64,
    /// Whether it is known to lie inside its face.
    inside: bool,
    depth: usize,
    /// The order it was made in, which decides between equal bounds.
    serial: usize,
}

impl PartialEq for Cell {
    fn eq(&self, o: &Self) -> bool {
        self.cmp(o) == Ordering::Equal
    }
}
impl Eq for Cell {}
impl PartialOrd for Cell {
    fn partial_cmp(&self, o: &Self) -> Option<Ordering> {
        Some(self.cmp(o))
    }
}
impl Ord for Cell {
    // the heap pops the greatest bound first, the earliest made of equal ones
    fn cmp(&self, o: &Self) -> Ordering {
        self.upper
            .total_cmp(&o.upper)
            .then_with(|| o.serial.cmp(&self.serial))
    }
}

/// The least and the greatest ratio of the coefficients of `n` and `w^2`, and whether the ratios
/// differ more along `u` than along `v`.
fn bounds(n: &Bernstein2, w: &Bernstein2, bi: &Binomials) -> Result<(f64, f64, bool)> {
    let d = w.mul(w, bi)?;
    let (du, dv) = d.degrees();
    if n.degrees() != (du, dv) || !n.is_finite() || !(d.is_finite() && d.min_coefficient() > 0.0) {
        return Err(SolidError::Unsupported {
            operation: OP,
            reason: "a piece without finite coordinates and positive weights",
        });
    }
    let ratios: Vec<f64> = n
        .coefficients()
        .iter()
        .zip(d.coefficients())
        .map(|(n, d)| n / d)
        .collect();
    let spread = |of: &mut dyn Iterator<Item = f64>| {
        let (lo, hi) = of.fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), r| {
            (lo.min(r), hi.max(r))
        });
        (lo, hi)
    };
    let (lower, upper) = spread(&mut ratios.iter().copied());
    let (mut in_u, mut in_v) = (0.0_f64, 0.0_f64);
    for i in 0..=du {
        let (lo, hi) = spread(&mut ratios.iter().skip(i * (dv + 1)).take(dv + 1).copied());
        in_v = in_v.max(hi - lo);
    }
    for j in 0..=dv {
        let column = (0..=du).filter_map(|i| ratios.get(i * (dv + 1) + j));
        let (lo, hi) = spread(&mut column.copied());
        in_u = in_u.max(hi - lo);
    }
    Ok((lower, upper, dv == 0 || (du > 0 && in_u >= in_v)))
}

impl Cell {
    /// The piece whose homogeneous coordinates about the given point are `h`, over `uv`; `size`
    /// is the largest coordinate the given point and the piece were read at.
    fn new(
        of: Of,
        h: &[Bernstein2; 4],
        uv: [f64; 4],
        size: f64,
        zone: f64,
        bi: &Binomials,
    ) -> Result<Self> {
        let [x, y, z, w] = h;
        let n = x
            .mul(x, bi)?
            .add(&y.mul(y, bi)?, bi)?
            .add(&z.mul(z, bi)?, bi)?;
        let (lower, upper, along_u) = bounds(&n, w, bi)?;
        let reach = upper.max(0.0).sqrt();
        // a point off by e moves the squared distance by 2 e |P|
        let tol = (LEVEL * upper).max(2.0 * ROUNDING * (size + reach) * reach);
        Ok(Self {
            of,
            n,
            w: w.clone(),
            uv,
            lower,
            upper,
            along_u,
            tol,
            zone,
            inside: matches!(of, Of::Edge(_)),
            depth: 0,
            serial: 0,
        })
    }

    /// Its two halves, the way its values differ most.
    fn halves(&self, bi: &Binomials) -> Result<[Self; 2]> {
        let [u0, u1, v0, v1] = self.uv;
        let ((na, nb), (wa, wb), a, b) = if self.along_u {
            let m = 0.5 * (u0 + u1);
            (
                self.n.split_u(0.5),
                self.w.split_u(0.5),
                [u0, m, v0, v1],
                [m, u1, v0, v1],
            )
        } else {
            let m = 0.5 * (v0 + v1);
            (
                self.n.split_v(0.5),
                self.w.split_v(0.5),
                [u0, u1, v0, m],
                [u0, u1, m, v1],
            )
        };
        let half = |n: Bernstein2, w: Bernstein2, uv: [f64; 4]| -> Result<Self> {
            let (lower, upper, along_u) = bounds(&n, &w, bi)?;
            Ok(Self {
                n,
                w,
                uv,
                lower,
                upper,
                along_u,
                depth: self.depth + 1,
                ..*self
            })
        };
        Ok([half(na, wa, a)?, half(nb, wb, b)?])
    }

    /// The numerators of the squared distance's two derivatives, `N' W - 2 N W'` (over the
    /// positive `W^3`).
    fn slopes(&self, bi: &Binomials) -> Result<[Bernstein2; 2]> {
        let of = |dn: &Bernstein2, dw: &Bernstein2| {
            dn.mul(&self.w, bi)?
                .add_scaled(&self.n.mul(dw, bi)?, -2.0, bi)
        };
        Ok([
            of(&self.n.deriv_u(), &self.w.deriv_u())?,
            of(&self.n.deriv_v(), &self.w.deriv_v())?,
        ])
    }

    /// Whether the squared distance only rises or only falls one way over the piece, `slopes`
    /// its derivatives' numerators.
    fn one_way(&self, slopes: &[Bernstein2; 2]) -> bool {
        let (du, dv) = self.n.degrees();
        let w = self.w.max_abs_coefficient();
        // each coefficient of N is off by the rounding `tol` allows for, a derivative takes two
        // of them times the degree, and the other factor is at most w
        let off = self.tol * w * w + 32.0 * f64::EPSILON * self.n.max_abs_coefficient();
        slopes.iter().zip([du, dv]).any(|(s, degree)| {
            #[allow(clippy::cast_precision_loss)]
            let slack = 4.0 * degree as f64 * off * w;
            degree > 0 && (s.min_coefficient() > slack || s.max_coefficient() < -slack)
        })
    }

    /// The squared distance at `(s, t)` of its unit square.
    fn value(&self, s: f64, t: f64) -> f64 {
        let w = self.w.eval(s, t);
        self.n.eval(s, t) / (w * w)
    }

    /// Where the piece's greatest value is taken to be, on its unit square, and the value: the
    /// place both derivatives are zero that Newton's steps reach from the middle, or the middle
    /// where they leave the piece or reach a lesser value. Either is a value of the piece, so it
    /// only ever raises the greatest value found.
    fn summit(&self, slopes: &[Bernstein2; 2]) -> ([f64; 2], f64) {
        let middle = ([0.5, 0.5], self.value(0.5, 0.5));
        let [gu, gv] = slopes;
        let [guu, guv, gvv] = [gu.deriv_u(), gu.deriv_v(), gv.deriv_v()];
        let [mut s, mut t] = middle.0;
        for _ in 0..NEWTON_STEPS {
            let (a, b, c) = (guu.eval(s, t), guv.eval(s, t), gvv.eval(s, t));
            let (f, g) = (gu.eval(s, t), gv.eval(s, t));
            let det = a * c - b * b;
            // (a ridge is level one way: then each way on its own, and none where it is level)
            let (ds, dt) = if det.abs() > SINGULAR * (a * a + b * b + c * c) {
                ((b * g - c * f) / det, (b * f - a * g) / det)
            } else {
                let least = SINGULAR * (a.abs() + c.abs());
                (
                    if a.abs() > least { -f / a } else { 0.0 },
                    if c.abs() > least { -g / c } else { 0.0 },
                )
            };
            s += ds;
            t += dt;
            if !((0.0..=1.0).contains(&s) && (0.0..=1.0).contains(&t)) {
                return middle;
            }
            if ds.abs() + dt.abs() <= f64::EPSILON {
                break;
            }
        }
        let value = self.value(s, t);
        if value >= middle.1 {
            ([s, t], value)
        } else {
            middle
        }
    }

    /// The parameters of `(s, t)` of its unit square.
    fn at(&self, [s, t]: [f64; 2]) -> Point2 {
        let [u0, u1, v0, v1] = self.uv;
        Point2::new(u0 + s * (u1 - u0), v0 + t * (v1 - v0))
    }
}

/// The most of Newton's steps [`Cell::summit`] takes.
const NEWTON_STEPS: usize = 12;

/// The determinant, against the second derivatives' squares, below which they are taken as level
/// one way.
const SINGULAR: f64 = 1e-9;

/// The greatest squared distance found and where: a vertex's point, or a parameter of an edge or
/// a face.
struct Best {
    value: f64,
    place: Place,
}

enum Place {
    None,
    At(Point3),
    On(Of, Point2),
}

/// The search's state: what waits, and the greatest value found.
struct Search {
    bi: Binomials,
    heap: BinaryHeap<Cell>,
    made: usize,
    taken: usize,
    best: Best,
}

impl Search {
    fn push(&mut self, mut cell: Cell) {
        if cell.upper > self.best.value + cell.tol {
            cell.serial = self.made;
            self.made += 1;
            self.heap.push(cell);
        }
    }

    fn raise(&mut self, value: f64, place: Place) {
        if value > self.best.value {
            self.best = Best { value, place };
        }
    }

    /// Take the waiting pieces until none can hold a greater value.
    fn run(&mut self, k: &Kernel, lb: &mut LazyBrep<'_>) -> Result<()> {
        while let Some(mut cell) = self.heap.pop() {
            k.check_cancelled(OP)?;
            if cell.upper <= self.best.value + cell.tol {
                continue;
            }
            self.taken += 1;
            if self.taken > MAX_CELLS {
                return Err(SolidError::Unsupported {
                    operation: OP,
                    reason: "a search past its limit of pieces",
                });
            }
            let level = cell.upper - cell.lower <= cell.tol || cell.depth >= MAX_DEPTH;
            let slopes = cell.slopes(&self.bi)?;
            if !level && cell.one_way(&slopes) {
                continue;
            }
            // the edges and the trims are at most `zone` apart
            let past_edges =
                cell.lower.max(0.0).sqrt() > self.best.value.max(0.0).sqrt() + cell.zone;
            if !cell.inside && (level || past_edges) {
                if !holds(k, lb, &cell, cell.at([0.5, 0.5]))? {
                    continue;
                }
                cell.inside = true;
            }
            if cell.inside {
                let (at, value) = cell.summit(&slopes);
                self.raise(value, Place::On(cell.of, cell.at(at)));
            }
            if !level {
                for half in cell.halves(&self.bi)? {
                    self.push(half);
                }
            }
        }
        Ok(())
    }
}

/// Whether the face `cell` is a piece of holds the point at `uv` (an edge holds its own).
fn holds(k: &Kernel, lb: &mut LazyBrep<'_>, cell: &Cell, uv: Point2) -> Result<bool> {
    let Of::Face(f) = cell.of else {
        return Ok(true);
    };
    match classify_uv(k, lb, f, uv, cell.zone)? {
        Some(class) => Ok(class != PointClassType::Unknown),
        None => Err(SolidError::Unsupported {
            operation: OP,
            reason: "a place on a face that can't be classified against its trims",
        }),
    }
}

/// The largest coordinate of `p`.
fn size_of(p: Point3) -> f64 {
    p.x.abs().max(p.y.abs()).max(p.z.abs())
}

/// Wait edge `e`'s pieces, their ends taken at once. A straight edge has none: its farthest point is an end.
fn push_edge(k: &Kernel, b: &Brep, e: EdgeId, p: Point3, search: &mut Search) -> Result<()> {
    let edge = b.edge(e)?;
    let Some(curve) = edge.curve.as_ref() else {
        return Ok(());
    };
    if matches!(curve.kind(), CurveKind::Line(_)) {
        return Ok(());
    }
    let refused = |reason| SolidError::Unsupported {
        operation: OP,
        reason,
    };
    let spans = bezier_spans(k, curve)?
        .ok_or_else(|| refused("an edge whose curve has no B-spline of positive weights"))?;
    let (lo, hi) = (edge.interval.min(), edge.interval.max());
    let (first, last) = spans
        .iter()
        .fold((f64::INFINITY, f64::NEG_INFINITY), |(a, b), ([s, t], _)| {
            (a.min(*s), b.max(*t))
        });
    let room = 1e-9 * (last - first);
    if !(lo >= first - room && hi <= last + room) {
        return Err(refused("an edge that runs past its curve's B-spline"));
    }
    for ([a, b], piece) in spans {
        let (from, to) = (a.max(lo), b.min(hi));
        if from >= to {
            continue;
        }
        let degree = piece.len().saturating_sub(1);
        let of = |f: &dyn Fn(&[f64; 4]) -> f64| -> Result<Bernstein2> {
            let c = Bernstein2::new(degree, 0, piece.iter().map(f).collect())?;
            Ok(if from == a && to == b {
                c
            } else {
                c.restrict((from - a) / (b - a), (to - a) / (b - a), 0.0, 1.0)
            })
        };
        let h = [
            of(&|h| h[0] - p.x * h[3])?,
            of(&|h| h[1] - p.y * h[3])?,
            of(&|h| h[2] - p.z * h[3])?,
            of(&|h| h[3])?,
        ];
        let cell = Cell::new(
            Of::Edge(e),
            &h,
            [from, to, 0.0, 0.0],
            size_of(p),
            0.0,
            &search.bi,
        )?;
        // the ends of a piece, where the curve may have a corner
        for end in [0.0, 1.0] {
            let at = cell.at([end, 0.0]);
            search.raise(cell.value(end, 0.0), Place::On(cell.of, at));
        }
        search.push(cell);
    }
    Ok(())
}

/// Wait face `f`'s patches that reach past the greatest value found, and their borders and
/// corners, where the surface may have a crease or end, so that the distance can be greatest
/// there without its derivatives being zero.
fn push_face(
    k: &Kernel,
    lb: &mut LazyBrep<'_>,
    f: FaceId,
    p: Point3,
    search: &mut Search,
) -> Result<()> {
    let face = lb.get().face(f)?;
    let Some(surface) = face.surface.as_ref() else {
        return Ok(());
    };
    if matches!(surface.kind(), SurfaceKind::Plane(_)) {
        return Ok(());
    }
    let domain = face.uv_domain;
    let (pieces, slack) = BezierPatches::of(k, surface)?.pieces_about(Some(&domain), p)?;
    let zone = zone_tol3d(k, face.tolerance) + slack;
    for piece in pieces {
        let patch = Cell::new(
            Of::Face(f),
            &piece.h,
            piece.uv,
            size_of(p),
            zone,
            &search.bi,
        )?;
        if patch.upper <= search.best.value + patch.tol {
            continue;
        }
        let [u0, u1, v0, v1] = piece.uv;
        let (du, dv) = patch.w.degrees();
        let borders = [
            (0, 1, dv + 1, [u0, u0, v0, v1]),
            (du * (dv + 1), 1, dv + 1, [u1, u1, v0, v1]),
            (0, dv + 1, du + 1, [u0, u1, v0, v0]),
            (dv, dv + 1, du + 1, [u0, u1, v1, v1]),
        ];
        for (start, step, count, uv) in borders {
            let along_v = step == 1;
            let of = |h: &Bernstein2| {
                let c = (0..count).filter_map(|i| h.coefficients().get(start + i * step));
                let c = c.copied().collect();
                if along_v {
                    Bernstein2::new(0, dv, c)
                } else {
                    Bernstein2::new(du, 0, c)
                }
            };
            let [x, y, z, w] = &piece.h;
            let h = [of(x)?, of(y)?, of(z)?, of(w)?];
            let border = Cell::new(Of::Face(f), &h, uv, size_of(p), zone, &search.bi)?;
            for at in [[0.0, 0.0], [1.0, 1.0]] {
                let value = border.value(at[0], at[1]);
                if value > search.best.value + border.tol && holds(k, lb, &border, border.at(at))? {
                    search.raise(value, Place::On(border.of, border.at(at)));
                }
            }
            search.push(border);
        }
        search.push(patch);
    }
    Ok(())
}

/// The point of `brep` farthest from `p`: the farthest of its vertices, its edges over their
/// intervals and its faces as they are trimmed, to a relative 1e-13 of the squared distance and
/// the rounding of the coordinates (module docs). Of places equally far, one of them.
///
/// Classifying a place against a face's trims may add the face's UV trim curves to the B-rep, as
/// any point classification does.
///
/// # Errors
///
/// `InvalidInput` for a point that is not finite and for a B-rep without a vertex, an edge or a
/// face; `Unsupported` for an edge or a face without a B-spline of positive weights (an offset
/// surface), for a place that can't be classified and past [`MAX_CELLS`]; those of reading the
/// B-rep and of evaluating the point; a cancellation.
pub fn farthest_point(k: &Kernel, brep: &mut Brep, p: Point3) -> Result<FarthestPoint> {
    if !(p.x.is_finite() && p.y.is_finite() && p.z.is_finite()) {
        return Err(SolidError::invalid_input(OP, "a point not finite"));
    }
    let mut search = Search {
        bi: Binomials::new(),
        heap: BinaryHeap::new(),
        made: 0,
        taken: 0,
        best: Best {
            value: -1.0,
            place: Place::None,
        },
    };
    for v in bp1::vertices(brep, None)? {
        let at = brep.vertex(v)?.point;
        search.raise((at - p).length_squared(), Place::At(at));
    }
    for e in bp1::edges(brep, None)? {
        push_edge(k, brep, e, p, &mut search)?;
    }
    let faces = bp1::faces(brep, None)?;
    let mut lb = LazyBrep::from(brep);
    search.run(k, &mut lb)?;
    for f in faces {
        push_face(k, &mut lb, f, p, &mut search)?;
    }
    search.run(k, &mut lb)?;
    let b = lb.get();
    let point = match search.best.place {
        Place::At(at) => at,
        Place::On(Of::Edge(e), at) => match b.edge(e)?.curve.as_ref() {
            Some(curve) => curve.evaluate_point(k, at.x)?,
            None => return Err(SolidError::invalid_input(OP, "an edge without a curve")),
        },
        Place::On(Of::Face(f), at) => match b.face(f)?.surface.as_ref() {
            Some(surface) => surface.evaluate_point(k, at)?,
            None => return Err(SolidError::invalid_input(OP, "a face without a surface")),
        },
        Place::None => return Err(SolidError::invalid_input(OP, "a B-rep with no geometry")),
    };
    Ok(FarthestPoint {
        distance: (point - p).length(),
        point,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::nurbs::b_spline_surface::BSplineSurface;
    use crate::nurbs::math::{CPoint, NOW};
    use crate::nurbs::srf_basic::Surface as Net;
    use crate::surface::surface::Surface;
    use crate::topology::brep::sheet::sheet_on;

    /// A sheet of one face on the surface (x, y, a(x) + b(y)) over x -10…10 and y -6…6, of degree
    /// 2 both ways with a double knot in the middle: `a` and `b` are the five control heights
    /// along x and along y, and where a middle one stands above its neighbours the surface has a
    /// crease there.
    fn tent(k: &mut Kernel, a: [f64; 5], b: [f64; 5]) -> Brep {
        let along = |half: f64| [-half, -0.5 * half, 0.0, 0.5 * half, half];
        let rows = along(10.0)
            .iter()
            .zip(a)
            .map(|(&x, za)| {
                let row = along(6.0).into_iter().zip(b);
                row.map(|(y, zb)| CPoint::new(x, y, za + zb, NOW)).collect()
            })
            .collect();
        let knots = vec![0.0, 0.0, 0.0, 1.0, 1.0, 2.0, 2.0, 2.0];
        let net = Net::new(rows, 2, 2, knots.clone(), knots).unwrap();
        let surface = Surface::from(BSplineSurface::from_gw_nurb(&net));
        let (b, _) = sheet_on(k, surface, 1e-6).unwrap();
        assert_eq!(bp1::faces(&b, None).unwrap().len(), 1);
        b
    }

    /// Along the crease of a tent, and at a tent's peak where two creases cross, the distance is
    /// greatest although it only rises or falls on each side of them. From (0, 0, -20) under a
    /// ridge of height 8 that bows up 3 more in its middle (control heights 0, 3, 3, 3, 0: 3 at
    /// y = 0), the middle is 31 away; under a peak of 8 + 8 it is 36 away. The rim is at most 29.8
    /// away: 10 across and 28 up.
    #[test]
    fn the_farthest_point_may_lie_on_a_crease_inside_a_face() {
        let mut k = Kernel::default();
        let from = Point3::new(0.0, 0.0, -20.0);
        let crease = [0.0, 1.0, 8.0, 1.0, 0.0];
        for (b, height) in [([0.0, 3.0, 3.0, 3.0, 0.0], 11.0), (crease, 16.0)] {
            let mut sheet = tent(&mut k, crease, b);
            let found = farthest_point(&k, &mut sheet, from).unwrap();
            assert!(
                (found.distance - (20.0 + height)).abs() <= 1e-11,
                "{found:?}"
            );
            let peak = Point3::new(0.0, 0.0, height);
            assert!(found.point.distance(peak) <= 1e-6, "{found:?}");
        }
    }

    /// A point that is not finite is refused, and so is a B-rep that holds nothing.
    #[test]
    fn a_point_not_finite_and_an_empty_body_are_refused() {
        let mut k = Kernel::default();
        let mut sheet = tent(&mut k, [0.0; 5], [0.0; 5]);
        for x in [f64::NAN, f64::INFINITY] {
            let refused = farthest_point(&k, &mut sheet, Point3::new(x, 0.0, 0.0));
            assert!(matches!(refused, Err(SolidError::InvalidInput { .. })));
        }
        let refused = farthest_point(&k, &mut Brep::default(), Point3::ZERO);
        assert!(matches!(refused, Err(SolidError::InvalidInput { .. })));
    }
}
