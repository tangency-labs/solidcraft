//! The point of a B-rep farthest from a given point or axis, on its exact vertices, edges and
//! trimmed faces: branch and bound on their rational Bézier pieces, never on a tessellation.
//!
//! Upstream: none (not in SMLib).
//!
//! | Rust | Upstream |
//! |------|----------|
//! | [`farthest_point`], [`farthest_from_axis`], [`FarthestPoint`] | none |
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
//! Every bound is one of the pieces as they are computed. Where those are off the surface by the
//! rounding of their coordinates, the distance found is off by as much once, however many pieces
//! were dropped; widening the bounds by it would find nothing nearer the truth.
//!
//! A blend's pieces are those of its net, which lies within a bound `e` of the blend's definition,
//! the surface it is evaluated on (up to 4e-6 at a B-rep tolerance of 1e-5). Each such face is
//! searched on its own, last, for a place of its net no nearer than the greatest distance found
//! less `e`, and from the net's farthest place Newton's steps climb to the definition's
//! ([`climb`]). The distance found can so be short by `2 e` at most, and only where the
//! definition's farthest place is not the one its net's leads to. (For a blend built with "Certify
//! geometry" off, `e` is the estimate the build took, not a proved bound.)
//!
//! From an axis, `X` and `Y` are taken across it and `Z` is left out. All else holds as it is, but
//! a blend is refused: its climb is for a point.
//!
//! Deviations: none (no upstream counterpart). No recursion: the pieces wait on a heap, at most
//! [`MAX_CELLS`] are taken from it and none is halved more than [`MAX_DEPTH`] times.

use std::cmp::Ordering;
use std::collections::BinaryHeap;

use crate::blend::blend_corner::on_face::bezier_spans;
use crate::curve::curve::{Curve, CurveKind};
use crate::geom::extent2d::Extent2d;
use crate::geom::tol::zone_tol3d;
use crate::intersect::point_class::PointClassType;
use crate::kernel::Kernel;
use crate::math::{Point2, Point3, Vec2, Vec3};
use crate::offset::construction::bernstein::{Bernstein2, Binomials};
use crate::query::brep::LazyBrep;
use crate::query::face::p3::classify_uv;
use crate::surface::distance_bound::BezierPatches;
use crate::surface::surface::{Surface, SurfaceKind};
use crate::surface::surface_cache::p3::definition_bound;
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

/// The point of a B-rep farthest from a given point or axis ([`farthest_point`],
/// [`farthest_from_axis`]).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FarthestPoint {
    /// Its distance from the given point or axis.
    pub distance: f64,
    /// The point, on a vertex, an edge or a face as it is trimmed.
    pub point: Point3,
}

/// What the distances are from: a point, or the axis through it that two unit vectors lie across.
#[derive(Debug, Clone, Copy)]
struct Start {
    p: Point3,
    across: Option<[Vec3; 2]>,
}

impl Start {
    fn squared(&self, q: Point3) -> f64 {
        let d = q - self.p;
        match self.across {
            None => d.length_squared(),
            Some([u, v]) => d.dot(u) * d.dot(u) + d.dot(v) * d.dot(v),
        }
    }

    /// A piece's homogeneous coordinates `h` about the point, or those across the axis.
    fn seen(&self, h: &[Bernstein2; 4], bi: &Binomials) -> Result<[Bernstein2; 4]> {
        let [x, y, z, w] = h;
        let Some([u, v]) = self.across else {
            return Ok(h.clone());
        };
        let along = |d: Vec3| {
            let level = x.scale(d.x).add_scaled(y, d.y, bi)?;
            level.add_scaled(z, d.z, bi)
        };
        Ok([along(u)?, along(v)?, z.scale(0.0), w.clone()])
    }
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
    /// The greatest value on the vertices and edges.
    edges: f64,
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
            let edges = self.edges.max(self.best.value).max(0.0).sqrt();
            let past_edges = cell.lower.max(0.0).sqrt() > edges + cell.zone;
            if !cell.inside && (level || past_edges) {
                if !holds(k, lb, cell.of, cell.at([0.5, 0.5]), cell.zone)? {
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

/// Whether the face `of` holds the point at `uv`, its trims up to `zone` off its edges (an edge
/// holds its own).
fn holds(k: &Kernel, lb: &mut LazyBrep<'_>, of: Of, uv: Point2, zone: f64) -> Result<bool> {
    let Of::Face(f) = of else {
        return Ok(true);
    };
    match classify_uv(k, lb, f, uv, zone)? {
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

/// Bound the squared distance on each rational span, restricted to the curve's trim.
fn curve_cells(
    k: &Kernel,
    curve: &Curve,
    [lo, hi]: [f64; 2],
    start: &Start,
    of: Of,
    bi: &Binomials,
) -> Result<Vec<Cell>> {
    let refused = |reason| SolidError::Unsupported {
        operation: OP,
        reason,
    };
    k.check_cancelled(OP)?;
    let spans = bezier_spans(k, curve)?
        .ok_or_else(|| refused("an edge whose curve has no B-spline of positive weights"))?;
    let (first, last) = spans
        .iter()
        .fold((f64::INFINITY, f64::NEG_INFINITY), |(a, b), ([s, t], _)| {
            (a.min(*s), b.max(*t))
        });
    let room = 1e-9 * (last - first);
    if !(lo >= first - room && hi <= last + room) {
        return Err(refused("an edge that runs past its curve's B-spline"));
    }
    let mut cells = Vec::new();
    let p = start.p;
    for ([a, b], piece) in spans {
        k.check_cancelled(OP)?;
        let (from, to) = (a.max(lo), b.min(hi));
        if from >= to {
            continue;
        }
        let degree = piece.len().saturating_sub(1);
        let coordinate = |f: &dyn Fn(&[f64; 4]) -> f64| -> Result<Bernstein2> {
            let c = Bernstein2::new(degree, 0, piece.iter().map(f).collect())?;
            Ok(if from == a && to == b {
                c
            } else {
                c.restrict((from - a) / (b - a), (to - a) / (b - a), 0.0, 1.0)
            })
        };
        let h = [
            coordinate(&|h| h[0] - p.x * h[3])?,
            coordinate(&|h| h[1] - p.y * h[3])?,
            coordinate(&|h| h[2] - p.z * h[3])?,
            coordinate(&|h| h[3])?,
        ];
        cells.push(Cell::new(
            of,
            &start.seen(&h, bi)?,
            [from, to, 0.0, 0.0],
            size_of(p),
            0.0,
            bi,
        )?);
    }
    Ok(cells)
}

/// Wait edge `e`'s pieces, their ends taken at once. A straight edge has none: its farthest point is an end.
fn push_edge(k: &Kernel, b: &Brep, e: EdgeId, start: &Start, search: &mut Search) -> Result<()> {
    let edge = b.edge(e)?;
    let Some(curve) = edge.curve.as_ref() else {
        return Ok(());
    };
    if matches!(curve.kind(), CurveKind::Line(_)) {
        return Ok(());
    }
    let interval = [edge.interval.min(), edge.interval.max()];
    for cell in curve_cells(k, curve, interval, start, Of::Edge(e), &search.bi)? {
        // the ends of a piece, where the curve may have a corner
        for end in [0.0, 1.0] {
            let at = cell.at([end, 0.0]);
            search.raise(cell.value(end, 0.0), Place::On(cell.of, at));
        }
        search.push(cell);
    }
    Ok(())
}

/// The greatest radius about the z axis on the trimmed curve of a horizontal section.
///
/// # Errors
/// The curve's evaluation and span errors, cancellation, or subdivision past the work limit.
pub(crate) fn farthest_radius_on_section(
    k: &Kernel,
    curve: &Curve,
    interval: &crate::geom::extent1d::Extent1d,
    face: FaceId,
    bi: &Binomials,
) -> Result<f64> {
    k.check_cancelled(OP)?;
    let [a, b] = [interval.min(), interval.max()];
    let squared_radius = |p: Point3| p.x * p.x + p.y * p.y;
    if let CurveKind::Ellipse(round) = curve.kind() {
        let frame = &round.position;
        if round.radius_x == round.radius_y && frame.x_axis().z == 0.0 && frame.y_axis().z == 0.0 {
            let center = squared_radius(frame.origin());
            let whole =
                *interval == curve.natural_interval() && round.anal_domain.length() >= 360.0;
            if center == 0.0 || whole {
                return Ok(center.sqrt() + round.radius_x);
            }
        }
    }
    let mut best = squared_radius(curve.evaluate_point(k, a)?)
        .max(squared_radius(curve.evaluate_point(k, b)?));
    if a == b || matches!(curve.kind(), CurveKind::Line(_)) {
        return Ok(best.sqrt());
    }
    let start = Start {
        p: Point3::ZERO,
        across: Some([Vec3::X, Vec3::Y]),
    };
    let mut cells = curve_cells(k, curve, [a, b], &start, Of::Face(face), bi)?;
    for _ in 0..MAX_CELLS {
        let Some(cell) = cells.pop() else {
            return Ok(best.sqrt());
        };
        k.check_cancelled(OP)?;
        best = best.max(cell.value(0.0, 0.0)).max(cell.value(1.0, 0.0));
        if cell.upper <= best + cell.tol {
            continue;
        }
        let slopes = cell.slopes(bi)?;
        if cell.one_way(&slopes) {
            continue;
        }
        best = best.max(cell.summit(&slopes).1);
        if cell.upper > best + cell.tol {
            if cell.depth >= MAX_DEPTH {
                break;
            }
            cells.extend(cell.halves(bi)?);
        }
    }
    Err(SolidError::Unsupported {
        operation: OP,
        reason: "a section search past its limit of pieces",
    })
}

/// Wait face `f`'s patches that reach past the greatest value found, and their borders and
/// corners, where the surface may have a crease or end, so that the distance can be greatest
/// there without its derivatives being zero.
fn push_face(
    k: &Kernel,
    lb: &mut LazyBrep<'_>,
    f: FaceId,
    from: &Start,
    search: &mut Search,
) -> Result<()> {
    let p = from.p;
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
    // (the bounds take the coefficients as they are, `piece.err` is not for them: module docs)
    for piece in pieces {
        let seen = from.seen(&piece.h, &search.bi)?;
        let patch = Cell::new(Of::Face(f), &seen, piece.uv, size_of(p), zone, &search.bi)?;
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
            let [x, y, z, w] = &seen;
            let h = [of(x)?, of(y)?, of(z)?, of(w)?];
            let border = Cell::new(Of::Face(f), &h, uv, size_of(p), zone, &search.bi)?;
            for at in [[0.0, 0.0], [1.0, 1.0]] {
                let value = border.value(at[0], at[1]);
                if value > search.best.value + border.tol
                    && holds(k, lb, border.of, border.at(at), zone)?
                {
                    search.raise(value, Place::On(border.of, border.at(at)));
                }
            }
            search.push(border);
        }
        search.push(patch);
    }
    Ok(())
}

/// Search the blend face `f`, whose net lies within `slack` of its definition (module docs), and
/// raise the greatest value found to the definition's at the place the net's farthest leads to.
fn search_blend(
    k: &Kernel,
    lb: &mut LazyBrep<'_>,
    f: FaceId,
    slack: f64,
    p: Point3,
    search: &mut Search,
) -> Result<()> {
    let floor = (search.best.value.max(0.0).sqrt() - slack).max(0.0);
    let own = Best {
        value: floor * floor,
        place: Place::None,
    };
    let known = std::mem::replace(&mut search.best, own);
    push_face(k, lb, f, &Start { p, across: None }, search)?;
    search.run(k, lb)?;
    let found = std::mem::replace(&mut search.best, known);
    let Place::On(of, at) = found.place else {
        return Ok(());
    };
    let face = lb.get().face(f)?;
    let zone = zone_tol3d(k, face.tolerance) + slack;
    let Some(surface) = face.surface.as_ref() else {
        return Ok(());
    };
    let start = (surface.evaluate_point(k, at)? - p).length_squared();
    let (top, value) = climb(k, surface, &face.uv_domain, p, (at, start))?;
    search.raise(start, Place::On(of, at));
    if value > search.best.value && holds(k, lb, of, top, zone)? {
        search.raise(value, Place::On(of, top));
    }
    Ok(())
}

/// The most steps [`climb`] takes, and the most times it halves one.
const CLIMB_STEPS: usize = 16;

/// From the place `from` on `surface`, with its squared distance from `p`, up to where the
/// distance is greatest nearby, inside `domain`: Newton's steps on the squared distance of the
/// surface as it is evaluated, a blend's definition, each halved until it gains. Where the
/// distance is level one way (a ridge), the other way alone.
fn climb(
    k: &Kernel,
    surface: &Surface,
    domain: &Extent2d,
    p: Point3,
    from: (Point2, f64),
) -> Result<(Point2, f64)> {
    let (lo, hi) = (domain.min(), domain.max());
    let (mut at, mut value) = from;
    for _ in 0..CLIMB_STEPS {
        k.check_cancelled(OP)?;
        let [s, su, sv, suv, suu, svv] = surface.evaluate_2nd_derivatives(k, at, true, true)?;
        let d = s - Vec3::new(p.x, p.y, p.z);
        let (f, g) = (su.dot(d), sv.dot(d));
        let a = su.dot(su) + suu.dot(d);
        let b = su.dot(sv) + suv.dot(d);
        let c = sv.dot(sv) + svv.dot(d);
        let det = a * c - b * b;
        let step = if a < 0.0 && det > SINGULAR * a * c {
            Vec2::new((b * g - c * f) / det, (b * f - a * g) / det)
        } else {
            let one = |slope: f64, bend: f64| if bend < 0.0 { -slope / bend } else { 0.0 };
            Vec2::new(one(f, a), one(g, c))
        };
        let mut part = 1.0;
        let mut gained = false;
        for _ in 0..CLIMB_STEPS {
            let to = Point2::new(
                (at.x + part * step.x).max(lo.x).min(hi.x),
                (at.y + part * step.y).max(lo.y).min(hi.y),
            );
            let far = (surface.evaluate_point(k, to)? - p).length_squared();
            if far > value {
                (at, value, gained) = (to, far, true);
                break;
            }
            part *= 0.5;
        }
        if !gained {
            break;
        }
    }
    Ok((at, value))
}

/// The point of `brep` farthest from `p`: the farthest of its vertices, its edges over their
/// intervals and its faces as they are trimmed, to a relative 1e-13 of the squared distance and
/// the rounding of the coordinates; on a blend, to twice the bound of its net at worst (module
/// docs). Of places equally far, one of them.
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
    farthest(k, brep, &Start { p, across: None })
}

/// The point of `brep` farthest from the axis through `p` along `axis`, found as [`farthest_point`]
/// finds the one farthest from a point.
///
/// # Errors
///
/// Those of [`farthest_point`]; `InvalidInput` for an axis that is not finite or has no length;
/// `Unsupported` for a blend whose net is not its definition.
pub fn farthest_from_axis(
    k: &Kernel,
    brep: &mut Brep,
    p: Point3,
    axis: Vec3,
) -> Result<FarthestPoint> {
    let refused = || SolidError::invalid_input(OP, "an axis not finite or of no length");
    if !(p.x.is_finite() && p.y.is_finite() && p.z.is_finite()) {
        return Err(refused());
    }
    let [_, u, v] = axis.make_unit_ortho_vectors(None).map_err(|_| refused())?;
    if !(u.length_squared() + v.length_squared()).is_finite() {
        return Err(refused());
    }
    let across = Some([u, v]);
    farthest(k, brep, &Start { p, across })
}

fn farthest(k: &Kernel, brep: &mut Brep, from: &Start) -> Result<FarthestPoint> {
    let p = from.p;
    let mut search = Search {
        bi: Binomials::new(),
        heap: BinaryHeap::new(),
        made: 0,
        taken: 0,
        best: Best {
            value: -1.0,
            place: Place::None,
        },
        edges: -1.0,
    };
    for v in bp1::vertices(brep, None)? {
        let at = brep.vertex(v)?.point;
        search.raise(from.squared(at), Place::At(at));
    }
    for e in bp1::edges(brep, None)? {
        push_edge(k, brep, e, from, &mut search)?;
    }
    let faces = bp1::faces(brep, None)?;
    let mut lb = LazyBrep::from(brep);
    search.run(k, &mut lb)?;
    search.edges = search.best.value;
    let mut blends = Vec::new();
    for f in faces {
        let slack = lb.get().face(f)?.surface.as_ref().map(definition_bound);
        match slack {
            Some(slack) if slack > 0.0 && from.across.is_some() => {
                return Err(SolidError::Unsupported {
                    operation: OP,
                    reason: "a blend's distance from an axis",
                })
            }
            Some(slack) if slack > 0.0 => blends.push((f, slack)),
            _ => push_face(k, &mut lb, f, from, &mut search)?,
        }
    }
    search.run(k, &mut lb)?;
    for (f, slack) in blends {
        search_blend(k, &mut lb, f, slack, p, &mut search)?;
    }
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
        distance: match from.across {
            None => (point - p).length(),
            Some(_) => from.squared(point).sqrt(),
        },
        point,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::nurbs::b_spline_curve::BSplineCurve;
    use crate::nurbs::b_spline_surface::BSplineSurface;
    use crate::nurbs::crv_basic::Curve as Nurb;
    use crate::nurbs::math::{CPoint, NOW};
    use crate::nurbs::srf_basic::Surface as Net;
    use crate::surface::surface::Surface;
    use crate::topology::brep::sheet::sheet_on;

    #[test]
    fn a_section_radius_is_independent_of_its_height() {
        let k = Kernel::default();
        let bi = Binomials::default();
        for z in [0.0, 1e15] {
            // x = 1 + 2t(1-t), y = 2t-1. The radius is largest at t = 1/2.
            let points =
                [(1.0, -1.0), (2.0, 0.0), (1.0, 1.0)].map(|(x, y)| CPoint::new(x, y, z, NOW));
            let nurb = Nurb::new(points.to_vec(), 2, vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0]).unwrap();
            let curve = Curve::from(BSplineCurve::from_nurb(nurb, 3, false));
            let radius = farthest_radius_on_section(
                &k,
                &curve,
                &curve.natural_interval(),
                FaceId::from_index(0),
                &bi,
            )
            .unwrap();
            assert!((radius - 1.5).abs() < 1e-10, "{z}: {radius}");
        }
    }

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

    /// From an axis 20 under the same ridge, y along it and x across: along it the middle is 31
    /// away, wherever on the axis the given point lies. Across it, at y = 5, the ridge's height 11
    /// - y^2 / 12 gives the greatest (y - 5)^2 + (31 - y^2 / 12)^2, near y = -1.2.
    #[test]
    fn the_farthest_point_from_an_axis_leaves_out_the_way_along_it() {
        let mut k = Kernel::default();
        let mut sheet = tent(&mut k, [0.0, 1.0, 8.0, 1.0, 0.0], [0.0, 3.0, 3.0, 3.0, 0.0]);
        let from = Point3::new(0.0, 5.0, -20.0);
        let along = farthest_from_axis(&k, &mut sheet, from, Vec3::new(0.0, 2.0, 0.0)).unwrap();
        assert!((along.distance - 31.0).abs() <= 1e-11, "{along:?}");
        let across = farthest_from_axis(&k, &mut sheet, from, Vec3::new(-0.5, 0.0, 0.0)).unwrap();
        let ridge = (0..=60_000).map(|i| {
            let y = -6.0 + 1e-4 * f64::from(i);
            let up = 31.0 - y * y / 12.0;
            (y - 5.0) * (y - 5.0) + up * up
        });
        let want = ridge.fold(0.0, f64::max).sqrt();
        assert!((across.distance - want).abs() <= 1e-8, "{across:?} {want}");
        let refused = farthest_from_axis(&k, &mut sheet, from, Vec3::ZERO);
        assert!(matches!(refused, Err(SolidError::InvalidInput { .. })));
    }

    /// A net whose Bezier pieces need knots put in, 200000 out: the paraboloid
    /// z = 30 - (x^2 + y^2) / 20 over -8…8 both ways, of degree 2 with single knots at -3.1, 0.7
    /// and 5.3. From 50 under its top the squared distance is 2500 - 4 r^2 + r^4 / 400, so the top
    /// is the farthest (r^2 at most 128), and the knots' rounding hides it from no piece.
    #[test]
    fn knots_put_into_a_net_far_out_hide_no_farthest_point() {
        let mut k = Kernel::default();
        let knots = vec![-8.0, -8.0, -8.0, -3.1, 0.7, 5.3, 8.0, 8.0, 8.0];
        // the control points' places and squares: the blossoms of t and t^2
        let ends = knots.iter().skip(1).zip(knots.iter().skip(2)).take(6);
        let along: Vec<(f64, f64)> = ends.map(|(a, b)| (0.5 * (a + b), a * b)).collect();
        let o = [100_000.0, -200_000.0, 50_000.0];
        let rows = along
            .iter()
            .map(|(x, xx)| {
                let row = along.iter().map(|(y, yy)| {
                    let z = 30.0 - (xx + yy) / 20.0;
                    CPoint::new(o[0] + x, o[1] + y, o[2] + z, NOW)
                });
                row.collect()
            })
            .collect();
        let net = Net::new(rows, 2, 2, knots.clone(), knots).unwrap();
        let surface = Surface::from(BSplineSurface::from_gw_nurb(&net));
        let (mut sheet, _) = sheet_on(&mut k, surface, 1e-6).unwrap();
        let from = Point3::new(o[0], o[1], o[2] - 20.0);
        let found = farthest_point(&k, &mut sheet, from).unwrap();
        assert!((found.distance - 50.0).abs() <= 1e-9, "{found:?}");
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
