//! A developed face laid onto a plane of space by one of its points and one direction there.
//!
//! The flat of a face ([`develop_face`](crate::develop::face::develop_face),
//! [`develop_certified_face`](crate::develop::face::develop_certified_face)) lies in a frame of its
//! own. To lay it onto a given plane, one point of the face and one tangent direction there are
//! followed into the flat ([`stand`]), and the rigid motion ([`Stand::laid_at`]) puts them where
//! the caller wants them ([`Board::heading`]).
//!
//! On a plane, a cylinder and a cone the chart gives both in closed form. On a B-spline surface
//! certified flat the point is reached from the start of the first loop, where the development
//! begins, along the straight parameter segment to it, developed as an edge is
//! ([`read_edge`](crate::develop::edge::read_edge)). A development keeps angles, so a tangent
//! direction turns from a known one by the angle between the two about the normal ([`turn`]).
//!
//! Upstream: none (not in SMLib).
//!
//! References: M. P. do Carmo, *Differential Geometry of Curves and Surfaces* (1976), §4-2
//! (an isometry keeps the first fundamental form, so lengths and angles).
//!
//! | Rust                 | Upstream |
//! |----------------------|----------|
//! | [`Board`]            | (none)   |
//! | [`Board::heading`]   | (none)   |
//! | [`Stand`]            | (none)   |
//! | [`Stand::laid_at`]   | (none)   |
//! | [`stand`]            | (none)   |
//! | [`plane_of`]         | (none)   |
//! | [`joined`]           | (none)   |
//!
//! Deviations: no upstream counterpart. No recursion.
#![allow(clippy::neg_cmp_op_on_partial_ord)] // NaN-refusing comparisons, kept as written

use crate::blend::fillet_section::interval::Ivl;
use crate::blend::fillet_section::series::V3;
use crate::develop::chart::Chart;
use crate::develop::edge::{read_edge, turn, FlatSpan, Pose};
use crate::develop::flat::Flat;
use crate::develop::fold::fold_point;
use crate::develop::rigid::Rigid2;
use crate::develop::DevelopFailure;
use crate::eval::{Curve2, Surface, SurfaceEval};
use crate::kernel::Kernel;
use crate::math::{det, Point2, Point3, Vec2, Vec3, TWO_PI};
use crate::prism::profile::Seg2;
use crate::{Result, SolidError};

const OP: &str = "develop::onto";

/// The least part of a unit axis of the board in the tangent plane for the flat to be turned by
/// it: half, so an axis up to 60° off the tangent plane is used. Of two square axes at least one
/// is within 45° of any plane.
const LEAST_TANGENT_PART: f64 = 0.5;

/// The least sine between a direction and the surface's normal for the direction to have one in
/// the surface.
const LEAST_SINE: f64 = 1e-9;

/// The part of a turn past half a turn a point on a seam may stand off the middle of its loops.
const SEAM_SLACK: f64 = 1e-9;

fn fail(failure: DevelopFailure) -> SolidError {
    SolidError::develop(OP, failure)
}

/// The plane a flat is laid onto: a point of it and its two square unit axes.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Board {
    /// The point at the board's (0, 0).
    pub origin: Point3,
    /// The unit axis of the board's x.
    pub x: Vec3,
    /// The unit axis of the board's y, square to `x`.
    pub y: Vec3,
}

impl Board {
    /// The foot of `p` on the board, in its (x, y).
    #[must_use]
    pub fn foot(&self, p: Point3) -> Point2 {
        let d = p - self.origin;
        Vec2::new(d.dot(self.x), d.dot(self.y))
    }

    /// The direction of space that turns the flat, and the board direction it takes there, at a
    /// point of a surface with normal `normal`: `along`, where given, takes the board's +x; else the
    /// board's own x axis keeps its direction, or its y axis where x stands too steeply on the
    /// surface.
    ///
    /// # Errors
    ///
    /// `NoUnitDirection` for `along` or a normal with no direction, or `along` square to the surface.
    pub fn heading(&self, normal: Vec3, along: Option<Vec3>) -> Result<(Vec3, Vec2)> {
        let none = || fail(DevelopFailure::NoUnitDirection);
        let ln = normal.length();
        if !(ln > 0.0 && ln.is_finite()) {
            return Err(none());
        }
        // The length of `d`'s part in the tangent plane, over its own.
        let sine = |d: Vec3| normal.cross(d).length() / (ln * d.length());
        if let Some(d) = along {
            return if sine(d) > LEAST_SINE {
                Ok((d, Vec2::new(1.0, 0.0)))
            } else {
                Err(none())
            };
        }
        if sine(self.x) > LEAST_TANGENT_PART {
            Ok((self.x, Vec2::new(1.0, 0.0)))
        } else if sine(self.y) > LEAST_SINE {
            Ok((self.y, Vec2::new(0.0, 1.0)))
        } else {
            Err(none())
        }
    }
}

/// A point of a developed face and a tangent direction there, both in the flat's own frame.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Stand {
    /// The point's image.
    pub point: Point2,
    /// The direction's image, a unit vector.
    pub direction: Vec2,
}

impl Stand {
    /// The rigid motion that takes the flat (its mirror image `(x, -y)` where `mirrored`) so that
    /// this point comes to `to` and this direction to the direction of `heading`.
    #[must_use]
    pub fn laid_at(&self, mirrored: bool, to: Point2, heading: Vec2) -> Rigid2 {
        let flip = |v: Vec2| if mirrored { Vec2::new(v.x, -v.y) } else { v };
        let d = flip(self.direction);
        // The angle from `d` to `heading`, from their cross and dot products, so a quarter turn or
        // none is exact.
        let by = det::atan2(
            d.x * heading.y - d.y * heading.x,
            d.x * heading.x + d.y * heading.y,
        );
        let turned = Rigid2::turn(by);
        let at = turned.point(flip(self.point));
        turned.then(&Rigid2::shifted(to - at))
    }
}

/// How a face was developed: by its chart, or by the walk of its loops on a certified surface.
#[derive(Clone, Copy)]
pub enum By<'a> {
    /// A plane's, a cylinder's or a cone's chart.
    Chart(&'a Chart),
    /// A B-spline surface certified flat, developed at this depth within this target.
    Walk(&'a Flat, f64, f64),
}

/// The middle of the box of the control points of `loops`' curves.
fn middle(loops: &[Vec<Curve2>]) -> Option<[f64; 2]> {
    let mut lo = [f64::INFINITY; 2];
    let mut hi = [f64::NEG_INFINITY; 2];
    let mut take = |[u, v]: [f64; 2]| {
        lo = [lo[0].min(u), lo[1].min(v)];
        hi = [hi[0].max(u), hi[1].max(v)];
    };
    for c in loops.iter().flatten() {
        match c {
            Curve2::Spline { points, .. } => points.iter().for_each(|&p| take(p)),
            Curve2::RationalSpline { homogeneous, .. } => homogeneous
                .iter()
                .for_each(|&[u, v, w]| take([u / w, v / w])),
        }
    }
    let m = [0.5 * (lo[0] + hi[0]), 0.5 * (lo[1] + hi[1])];
    m.iter().all(|x| x.is_finite()).then_some(m)
}

/// The start of a curve and its knot range.
fn start_of(c: &Curve2) -> Option<([f64; 2], [f64; 2])> {
    let (knots, start) = match c {
        Curve2::Spline { knots, points } => (knots, *points.first()?),
        Curve2::RationalSpline { knots, homogeneous } => {
            let [u, v, w] = *homogeneous.first()?;
            (knots, [u / w, v / w])
        }
    };
    Some((start, [*knots.first()?, *knots.last()?]))
}

/// A vector of plain numbers as enclosures.
fn exact(v: Vec3) -> V3<Ivl> {
    V3 {
        x: Ivl::from(v.x),
        y: Ivl::from(v.y),
        z: Ivl::from(v.z),
    }
}

/// The middle of a pair of enclosures as a vector.
fn mid(x: [Ivl; 2]) -> Vec2 {
    let m = |i: Ivl| 0.5 * (i.lo + i.hi);
    Vec2::new(m(x[0]), m(x[1]))
}

/// `v` made unit.
fn unit(v: Vec2) -> Result<Vec2> {
    let l = v.length();
    if l > 0.0 && l.is_finite() {
        Ok(v / l)
    } else {
        Err(fail(DevelopFailure::NoUnitDirection))
    }
}

/// The point of `surface` nearest `at` followed into the flat of the face with the loops `loops`
/// (their pcurves, each in its loop's direction), with the direction there that `choose` gives from
/// the surface's point and natural normal; and what else `choose` gave.
///
/// # Errors
///
/// `NotFinite` for a point not finite; `NoLoops` for a face with no loop; `OffSurface` where the
/// surface has no point nearest `at` or the segment to it leaves the certified cells; `AtApex` at
/// a point with no tangent plane; `choose`'s; the refusals of the chart and of
/// [`read_edge`](crate::develop::edge::read_edge).
pub fn stand<T>(
    k: &Kernel,
    surface: &Surface,
    by: By<'_>,
    loops: &[Vec<Curve2>],
    at: Point3,
    choose: impl FnOnce(Point3, Vec3) -> Result<(Vec3, T)>,
) -> Result<(Stand, T)> {
    if !(at.x.is_finite() && at.y.is_finite() && at.z.is_finite()) {
        return Err(fail(DevelopFailure::NotFinite));
    }
    let first = loops
        .first()
        .and_then(|l| l.first())
        .ok_or_else(|| fail(DevelopFailure::NoLoops))?;
    let off = || fail(DevelopFailure::OffSurface { t: [0.0, 0.0] });
    let eval = SurfaceEval::new(surface).map_err(|_| off())?;
    let near = middle(loops);
    let [mut u, v] = eval.project(at, near, f64::INFINITY).ok_or_else(off)?;
    // The turn of a round face its loops lie in; a point on the seam keeps the end it has.
    if let (Surface::Cylinder { .. } | Surface::Cone { .. }, Some([mu, _])) = (surface, near) {
        let off = (mu - u) / TWO_PI;
        if off.abs() > 0.5 + SEAM_SLACK {
            u += off.round() * TWO_PI;
        }
    }
    let (p, su, sv) = eval.derivs(u, v).ok_or_else(off)?;
    let normal = su.cross(sv);
    if !(normal.length() > 0.0) {
        return Err(fail(DevelopFailure::AtApex));
    }
    let (along, chosen) = choose(p, normal)?;
    let sine = normal.cross(along);
    if !(sine.length() > 0.0) {
        return Err(fail(DevelopFailure::NoUnitDirection));
    }
    // `along`'s part in the tangent plane.
    let along = sine.cross(normal);

    let (point, known, known_flat, n) = match by {
        By::Chart(chart) => {
            // The rulings' direction: never zero, a cone's too.
            let [_, dv] = chart.jacobian([u, v])?;
            (chart.point([u, v])?, exact(sv), unit(dv)?, exact(normal))
        }
        By::Walk(flat, depth, target) => {
            let (from, range) = start_of(first).ok_or_else(|| fail(DevelopFailure::NotSpline))?;
            // The development begins at the first loop's start, heading +x.
            let origin = Pose {
                point: [Ivl::from(0.0), Ivl::from(0.0)],
                direction: [Ivl::from(1.0), Ivl::from(0.0)],
            };
            let [begin, _] = read_edge(k, flat, depth, first, range)?.frames()?;
            if from == [u, v] {
                (
                    Vec2::new(0.0, 0.0),
                    begin.tangent,
                    Vec2::new(1.0, 0.0),
                    begin.normal,
                )
            } else {
                let line = Curve2::Spline {
                    knots: vec![0.0, 0.0, 1.0, 1.0],
                    points: vec![from, [u, v]],
                };
                let way = read_edge(k, flat, depth, &line, [0.0, 1.0])?;
                let [leaves, reaches] = way.frames()?;
                let pose = origin.turned(turn(begin.tangent, leaves.tangent, begin.normal));
                let end = way.develop(k, &pose, target)?.end;
                (
                    mid(end.point),
                    reaches.tangent,
                    unit(mid(end.direction))?,
                    reaches.normal,
                )
            }
        }
    };
    let [cos, sin] = turn(known, exact(along), n);
    let t = mid([cos, sin]);
    let direction = unit(Vec2::new(
        known_flat.x * t.x - known_flat.y * t.y,
        known_flat.x * t.y + known_flat.y * t.x,
    ))?;
    Ok((Stand { point, direction }, chosen))
}

/// The board on which the plane of `chart` already lies as its flat, laid by `placement`, `mirrored` or
/// not: the point of space at the flat's origin and the directions its axes run in.
///
/// # Errors
///
/// `NotExactClass` for a chart of a curved surface; the refusals of
/// [`fold_point`](crate::develop::fold::fold_point).
pub fn plane_of(chart: &Chart, placement: &Rigid2, mirrored: bool) -> Result<Board> {
    if !matches!(
        chart.surface(),
        Surface::Plane { .. } | Surface::PlaneThrough { .. }
    ) {
        return Err(fail(DevelopFailure::NotExactClass));
    }
    let at = |x: f64, y: f64| fold_point(chart, placement, mirrored, Vec2::new(x, y), 0.0);
    let origin = at(0.0, 0.0)?;
    let axis = |p: Point3| {
        let d = p - origin;
        d / d.length()
    };
    Ok(Board {
        origin,
        x: axis(at(1.0, 0.0)?),
        y: axis(at(0.0, 1.0)?),
    })
}

/// A developed edge's spans as one curve.
#[derive(Clone, Debug, PartialEq)]
pub enum Joined {
    /// A straight line.
    Line(Seg2),
    /// The spans' cubics in one spline, the same curve.
    Spline(Curve2),
}

/// The spans of one edge, end to end, as one curve: the line of its ends where every control point
/// is within `bound`, the spans' own largest bound, of it, else one cubic spline. `None` for no span.
#[must_use]
pub fn joined(spans: &[FlatSpan], bound: f64) -> Option<Joined> {
    let (first, last) = (spans.first()?, spans.last()?);
    let mut points = vec![first.p[0]];
    let mut knots = vec![first.t[0]; 4];
    for (i, s) in spans.iter().enumerate() {
        let Seg2::Cubic { p1, p2, p3, .. } = s.seg() else {
            return None;
        };
        if let Some(before) = i.checked_sub(1).and_then(|j| spans.get(j)) {
            // Where the spans meet at one rate, the knot is double and the point between left out.
            let smooth = before.d[1] == s.d[0];
            knots.extend(std::iter::repeat_n(s.t[0], if smooth { 2 } else { 3 }));
            if !smooth {
                points.push(s.p[0]);
            }
        }
        points.push(p1);
        points.push(p2);
        if i + 1 == spans.len() {
            points.push(p3);
        }
    }
    knots.extend([last.t[1]; 4]);
    let (a, b) = (first.p[0], last.p[1]);
    let run = b - a;
    let length = run.length();
    let straight = length > 0.0
        && points.iter().all(|&p| {
            let d = p - a;
            let along = d.dot(run) / length;
            (run.x * d.y - run.y * d.x).abs() <= bound * length
                && along >= -bound
                && along <= length + bound
        });
    Some(if straight {
        Joined::Line(Seg2::Line { a, b })
    } else {
        Joined::Spline(Curve2::Spline {
            knots,
            points: points.iter().map(|p| [p.x, p.y]).collect(),
        })
    })
}
