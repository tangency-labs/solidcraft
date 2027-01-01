//! Faces that wind round their axis more than a turn (a thread's flank: a cylinder face bounded
//! by two helices that go round it several times). The face is on its form (`form::surface_within`)
//! run on from quarter to quarter, which does not close on itself: the same point of the surface
//! is a point of the form once a turn, four parameters apart. SMLib's trims do not take such a
//! form for a face's: a closest point on it may be on any of its sheets, and a trim made that way
//! hops between them. A use's pcurve here is the 3D edge's own angle about the axis, followed
//! continuously (so the turns it makes are counted), and its height, as a cubic Hermite spline in
//! the form's parameters through exact values and slopes, halved until a bound on its lift's
//! distance from the surface point the edge's curve is over, over the whole piece, is within a
//! tenth of the tolerance (see [`lift_bound`]). Each loop's uses
//! are then moved by whole turns (four parameters each) so that every one starts where the one
//! before it ends and the loop lies on the form.

use std::f64::consts::{FRAC_PI_2, FRAC_PI_8, TAU};

use crate::kernel::{CurveEval, form};
use crate::vec::Vec3Geom as _;
use solidcore::blend::fillet_section::certificate::{NurbsCurve, curve_derivs_over};
use solidcore::blend::fillet_section::interval::Ivl;
use solidcore::blend::fillet_section::series::V3;
use solidcore_record::Vec3;
use solidcore_record::brep::{Curve as BCurve, Curve2, Surface as BSurface};

use super::{R, unsupported};
use solidcore::math::det;

/// A turn round the axis in the parameter of a form on the quarter grid.
const FORM_TURN: f64 = 4.0;
/// How far, in that parameter, a loop's range may lie off its form's range and still be on it:
/// a boundary lies off its surface by its edges' tolerances, far under a turn.
const FORM_SLACK: f64 = 0.5;
/// A pcurve's lift is accepted when its error bound is within this fraction of the tolerance.
pub(super) const LIFT: f64 = 0.1;
/// How far (radians) a piece's angle range may lie past a quarter of a turn's boundary before the
/// boundary counts as inside it: the form's parameter is only once differentiable there.
const KINK_SLACK: f64 = 1e-9;
/// The pcurve takes one slope for both sides of a joint of the edge's curve where that moves the
/// lift by at most this fraction of what a piece's may be off by.
const JOINT: f64 = 0.01;
/// A safety factor on the bound for the rounding of its last, plain floating-point steps.
const BOUND_ROUNDING: f64 = 1.000_001;
/// Pieces one pcurve may have, counted over a whole edge before `split_long_wound_edges` cuts it
/// into edges whose pcurves each fit in a spline: a helix takes about 64 a quarter at a file's
/// 1e-5 mm, so one that winds round all of a form of [`form::MAX_WOUND_QUARTERS`] fits.
const MAX_PIECES: usize = 1 << 17;
// The piece count's least bound (`hermite_pieces`) is at most its greatest.
const _: () = assert!(16 <= MAX_PIECES / 4);
/// Times a piece may be halved.
const MAX_HALVINGS: u32 = 30;
/// Cells of a use's parameter in which a crossing of a ray is looked for, and the bisections that
/// place it.
const CROSSING_CELLS: usize = 64;
const BISECTIONS: u32 = 60;

/// The angle about the axis, the height along it, and their first derivatives in the curve's
/// parameter, at `t`.
struct Spot {
    theta: f64,
    height: f64,
    d_theta: f64,
    d_height: f64,
}

/// The axis of a cylinder or cone: where it starts, its x and y, its direction, and its radius at
/// height `h`.
struct Axis {
    origin: Vec3,
    x: Vec3,
    y: Vec3,
    z: Vec3,
    radius: Box<dyn Fn(f64) -> f64>,
}

fn axis(label: &BSurface) -> R<Axis> {
    let frame = form::frame_of(label).ok_or_else(|| unsupported("a face that winds round a surface with no axis"))?;
    let (origin, x, y) = (Vec3::from(frame.origin), Vec3::from(frame.x_axis), Vec3::from(frame.y_axis));
    let radius: Box<dyn Fn(f64) -> f64> = match label {
        BSurface::Cylinder { radius, .. } => {
            let r = *radius;
            Box::new(move |_| r)
        }
        BSurface::Cone { radius_at_origin, half_angle, .. } => {
            let (r, slope) = (*radius_at_origin, det::tan(*half_angle));
            Box::new(move |h| r + h * slope)
        }
        _ => {
            return Err(unsupported("a face that winds round a surface that is not a cylinder or a cone"));
        }
    };
    let z = x.cross(y).normalized().ok_or("a degenerate frame")?;
    Ok(Axis { origin, x, y, z, radius })
}

impl Axis {
    fn spot(&self, c: &CurveEval, t: f64) -> R<Spot> {
        let (p, d) = c.derivs(t).ok_or("an edge point")?;
        let r = p - self.origin;
        let (x, y) = (r.dot(self.x), r.dot(self.y));
        let round = x * x + y * y;
        if !(round > 1e-18) {
            return Err(unsupported("an edge of a face that winds round its axis on the axis"));
        }
        Ok(Spot { theta: det::atan2(y, x), height: r.dot(self.z), d_theta: (x * d.dot(self.y) - y * d.dot(self.x)) / round, d_height: d.dot(self.z) })
    }
}

/// The form parameter at the angle `theta` and its derivative in the angle.
fn along(theta: f64) -> (f64, f64) {
    let q = (theta / FRAC_PI_2).floor();
    let psi = (theta - q * FRAC_PI_2).clamp(0.0, FRAC_PI_2);
    let eighth = FRAC_PI_8;
    let t = det::tan(0.5 * psi - eighth);
    (form::param(theta), 0.25 * (1.0 + t * t) / det::tan(eighth))
}

/// A piece of the pcurve: its parameters, and at each end the angle followed from the start (not
/// wrapped), the height, and the derivatives of the form parameter and the height.
#[derive(Clone, Copy)]
struct End {
    t: f64,
    theta: f64,
    u: f64,
    v: f64,
    du: f64,
    dv: f64,
    d_theta: f64,
    /// The derivatives of the form parameter and the height the piece that ends here has at its
    /// end, where they are not `du` and `dv`: at a joint of the edge's curve its speed may step
    /// ([`Corner::Step`]).
    before: Option<[f64; 2]>,
    /// How far, per unit of their lengths, the slopes shared at a joint move the lift of the piece
    /// before it and of the one after ([`Corner::Shared`]); 0 off the joints.
    shared: [f64; 2],
}

/// What the edge's curve does at a joint of its pieces.
enum Corner {
    /// The pcurve takes one slope there, as its two one-sided slopes are one but for so much that
    /// it hardly moves the pieces' lifts.
    Shared {
        /// The slopes of the form parameter and the height, where they are not those after the
        /// joint: those before it, where the piece after it is so short that they serve it too.
        slopes: Option<[f64; 2]>,
        /// How far the lift of the piece before the joint and of the one after moves for it, per
        /// unit of their lengths.
        moved: [f64; 2],
    },
    /// Its speed steps, as where a quarter arc meets a shorter one of the same knot distance to
    /// the turn: the slopes of the form parameter and the height before it.
    Step([f64; 2]),
}

/// The cubic Hermite value at `s` in `[0, 1]` from values `p` and slopes `m` (per unit of `s`).
fn hermite(p: [f64; 2], m: [f64; 2], s: f64) -> f64 {
    let (s2, s3) = (s * s, s * s * s);
    (2.0 * s3 - 3.0 * s2 + 1.0) * p[0] + (s3 - 2.0 * s2 + s) * m[0] + (-2.0 * s3 + 3.0 * s2) * p[1] + (s3 - s2) * m[1]
}

/// `theta` (wrapped) moved by whole turns to the one nearest `near`.
fn nearest(theta: f64, near: f64) -> f64 {
    theta + ((near - theta) / TAU).round() * TAU
}

impl Axis {
    fn end(&self, c: &CurveEval, t: f64, near: Option<f64>) -> R<End> {
        let s = self.spot(c, t)?;
        let theta = near.map_or(s.theta, |n| nearest(s.theta, n));
        let (u, scale) = along(theta);
        Ok(End { t, theta, u, v: s.height, du: scale * s.d_theta, dv: s.d_height, d_theta: s.d_theta, before: None, shared: [0.0; 2] })
    }

    /// What the edge's curve `source` does at its joint `at`, a stop of the pcurve's pieces that
    /// lies on the joints from `joint` to `last` (one knot, or some a rounding apart taken as one
    /// stop); the stops' pieces there are `before` and `after` long, and `target` is what a
    /// piece's lift may be off by.
    ///
    /// The slope before the joint is the curve's over the last units in the last place up to
    /// `joint`, the span's that ends there ([`curve_derivs_over`]); the one after is taken so
    /// over the first from `last`. A cubic with one of its end slopes off by `d` is off by at
    /// most `4/27 h |d|`.
    fn corner(&self, source: &Source, at: &End, [joint, last]: [f64; 2], [before, after]: [f64; 2], target: f64) -> R<Corner> {
        let ulp = |t: f64| (t.abs() * f64::EPSILON).max(f64::MIN_POSITIVE);
        let slopes = |lo: f64, hi: f64| -> R<[f64; 2]> {
            let d = source.derivs(lo, hi)?;
            let (Some(p), Some(d)) = (d.first(), d.get(1)) else { return Err("an edge curve's derivatives".into()) };
            let middle = |v: Ivl| 0.5 * (v.lo + v.hi);
            let (x, y) = (middle(dot(p, self.x)) - self.origin.dot(self.x), middle(dot(p, self.y)) - self.origin.dot(self.y));
            let turn = (x * middle(dot(d, self.y)) - y * middle(dot(d, self.x))) / (x * x + y * y);
            Ok([along(at.theta).1 * turn, middle(dot(d, self.z))])
        };
        let left = slopes(joint - ulp(joint), joint)?;
        let right = slopes(last, last)?;
        let step = [right[0] - left[0], right[1] - left[1]];
        // The lift's move: the radius times the angle's (at most `4 tan(pi/8)` of the form
        // parameter's), and the height's along the ruling, as in [`lift_bound`].
        let climb = det::hypot((self.radius)(1.0) - (self.radius)(0.0), 1.0);
        let moved = (self.radius)(at.v).abs() * 4.0 * det::tan(FRAC_PI_8) * step[0].abs() + climb * step[1].abs();
        let shared = 4.0 / 27.0 * moved;
        let serves = |length: f64| shared * length <= JOINT * target;
        Ok(if serves(before.max(after)) {
            Corner::Shared { slopes: None, moved: [shared; 2] }
        } else if serves(after) {
            Corner::Shared { slopes: Some(left), moved: [0.0, shared] }
        } else if serves(before) {
            Corner::Shared { slopes: None, moved: [shared, 0.0] }
        } else {
            Corner::Step(left)
        })
    }
}

/// The knots of a spline `curve` in `(a, b]` (none for any other curve).
fn knots_within(curve: &BCurve, a: f64, b: f64) -> Vec<f64> {
    match curve {
        BCurve::Spline { knots, .. } | BCurve::RationalSpline { knots, .. } => knots.iter().copied().filter(|k| *k > a && *k <= b).collect(),
        _ => Vec::new(),
    }
}

/// The pcurve of the edge on `curve` over `interval` in the form's parameters, at `tol`.
///
/// # Errors
/// An edge on the axis, one whose curve cannot be evaluated, or more pieces than a pcurve takes.
pub(super) fn pcurve(label: &BSurface, curve: &BCurve, interval: [f64; 2], tol: f64) -> R<Curve2> {
    let [a, b] = interval;
    let (first, done) = hermite_pieces(label, curve, interval, tol)?;
    // A cubic from each Hermite piece. Two pieces share their end's value and slope in the
    // curve's parameter, so the pieces join with a continuous first derivative, and each interior
    // knot is twofold: the shared end is then where the spline passes between its neighbouring
    // control points (`h2 (q - h1 q'/3) + h1 (q + h2 q'/3)` over `h1 + h2` is `q`), the same curve
    // with two control points a piece rather than three ([`points_of`]). Where the edge's speed
    // steps at a joint of its curve, the pcurve's does too: the shared end is a control point,
    // its knot threefold.
    let mut knots = vec![a; 4];
    let mut points = vec![[first.u, first.v]];
    for (k, [p, q]) in done.iter().enumerate() {
        let h = q.t - p.t;
        points.push([p.u + h * p.du / 3.0, p.v + h * p.dv / 3.0]);
        let [du, dv] = q.before.unwrap_or([q.du, q.dv]);
        points.push([q.u - h * du / 3.0, q.v - h * dv / 3.0]);
        if k + 1 < done.len() {
            knots.extend([q.t; 2]);
            if q.before.is_some() {
                knots.push(q.t);
                points.push([q.u, q.v]);
            }
        } else {
            points.push([q.u, q.v]);
        }
    }
    knots.extend([b; 4]);
    if points.len() > super::MAX_SPLINE_POINTS {
        return Err(unsupported(format!(
            "an edge of a face that winds round its axis, whose pcurve takes {} control points, past the {} a spline takes",
            points.len(),
            super::MAX_SPLINE_POINTS
        )));
    }
    Ok(Curve2::Spline { knots, points })
}

/// The parameters where the pcurve of the edge on `curve` over `interval` ([`pcurve`]) has its
/// pieces' ends: one more than its pieces.
///
/// # Errors
/// As [`pcurve`].
pub(super) fn piece_ends(label: &BSurface, curve: &BCurve, interval: [f64; 2], tol: f64) -> R<Vec<f64>> {
    let (first, done) = hermite_pieces(label, curve, interval, tol)?;
    Ok(std::iter::once(first.t).chain(done.iter().map(|[_, q]| q.t)).collect())
}

/// The control points of a pcurve of `pieces` pieces ([`pcurve`]): two a piece, and both ends. A
/// joint its edge's speed steps at takes one more, at most one a piece: a part cut to
/// [`super::WOUND_PCURVE_PART`] of these runs half over it at most, far under what a spline takes.
pub(super) fn points_of(pieces: usize) -> usize {
    pieces.saturating_mul(2).saturating_add(2)
}

/// The Hermite pieces of [`pcurve`], in order, and the first one's start.
fn hermite_pieces(label: &BSurface, curve: &BCurve, [a, b]: [f64; 2], tol: f64) -> R<(End, Vec<[End; 2]>)> {
    let ax = axis(label)?;
    let c = CurveEval::new(curve)?;
    let first = ax.end(&c, a, None)?;
    // The pieces, in order: enough that none turns more than an eighth of a turn, as the
    // derivative says (so a wrap is never taken for a turn).
    let mut total = 0.0;
    let mut last = ax.spot(&c, a)?.d_theta;
    for i in 1..=64 {
        let now = ax.spot(&c, a + (b - a) * f64::from(i) / 64.0)?.d_theta;
        total += 0.5 * (last.abs() + now.abs()) * (b - a) / 64.0;
        last = now;
    }
    let n = ((total / FRAC_PI_8).ceil() as usize).clamp(16, MAX_PIECES / 4);
    // ... and each knot span of the edge's curve its own pieces (a short span between two grid
    // points would otherwise lie wholly between a piece's probes).
    // Each stop with the first and the last of the knots it lies on, if any.
    let mut stops: Vec<(f64, Option<[f64; 2]>)> = (1..=n).map(|i| (a + (b - a) * i as f64 / n as f64, None)).collect();
    if a < b {
        stops.extend(knots_within(curve, a, b).into_iter().map(|k| (k, Some([k; 2]))));
        stops.sort_by(|x, y| x.0.total_cmp(&y.0));
        stops.dedup_by(|x, y| {
            let one = (x.0 - y.0).abs() <= 1e-12 * (b - a);
            if one && let Some([low, high]) = x.1 {
                y.1 = Some([y.1.map_or(low, |k| k[0]), high]);
            }
            one
        });
        if let Some(last) = stops.last_mut() {
            last.0 = b;
        }
    }
    if stops.len() > MAX_PIECES / 4 {
        return Err(unsupported("an edge of a face that winds round its axis, whose curve has too many knot spans"));
    }
    let target = LIFT * tol;
    let source = Source::of(curve)?;
    let mut ends = vec![first];
    for (i, &(t, joints)) in stops.iter().enumerate() {
        let prev = ends.last().copied().ok_or("pcurve ends")?;
        let guess = prev.theta + 0.5 * (t - prev.t) * (prev.d_theta + ax.spot(&c, t)?.d_theta);
        let mut end = ax.end(&c, t, Some(guess))?;
        if let Some(joints) = joints {
            let lengths = [t - prev.t, stops.get(i + 1).map_or(0.0, |next| next.0 - t)];
            match ax.corner(&source, &end, joints, lengths, target)? {
                Corner::Shared { slopes, moved } => {
                    [end.du, end.dv] = slopes.unwrap_or([end.du, end.dv]);
                    end.shared = moved;
                }
                Corner::Step(before) => end.before = Some(before),
            }
        }
        ends.push(end);
    }
    let mut pieces: Vec<[End; 2]> = ends
        .windows(2)
        .filter_map(|w| match w {
            [a, b] => Some([*a, *b]),
            _ => None,
        })
        .collect();
    let mut done: Vec<[End; 2]> = Vec::new();
    let mut halvings = vec![0u32; pieces.len()];
    pieces.reverse();
    halvings.reverse();
    while let Some([p, q]) = pieces.pop() {
        let depth = halvings.pop().unwrap_or(0);
        let h = q.t - p.t;
        let verdict = if (q.theta - p.theta).abs() > FRAC_PI_8 { Verdict::Unbounded } else { lift_bound(&ax, &source, [p, q])? };
        if let Verdict::Within(bound) = verdict
            && (bound + (p.shared[1] + q.shared[0]) * h) * BOUND_ROUNDING <= target
        {
            done.push([p, q]);
            continue;
        }
        if depth >= MAX_HALVINGS || done.len() + pieces.len() >= MAX_PIECES {
            return Err(unsupported(format!("an edge of a face that winds round its axis, whose pcurve takes more than {MAX_PIECES} pieces")));
        }
        // A piece over a boundary of the form's quarters is cut at the boundary, any other in half.
        let mid = match verdict {
            // The cut lands a rounding to one side of its boundary, so the piece up to it may
            // still be judged to hold the boundary (where the angle's rate is enclosed too widely
            // to give its range from its ends). A boundary a piece ends on is not inside it:
            // cutting there again gives the same piece, so such a piece is halved like any other.
            Verdict::Kink(boundary)
                if (p.theta < boundary) != (q.theta < boundary)
                    && (p.theta - boundary).abs() > KINK_SLACK
                    && (q.theta - boundary).abs() > KINK_SLACK =>
            {
                crossing(&ax, &c, [p, q], boundary)?
            }
            _ => {
                let at = p.t + 0.5 * h;
                // (only which turn the angle is on hangs on this guess, so `q`'s angular speed is
                // taken as it is after `q` even where it steps there)
                let guess = hermite([p.theta, q.theta], [h * p.d_theta, h * q.d_theta], 0.5);
                ax.end(&c, at, Some(guess))?
            }
        };
        pieces.push([mid, q]);
        halvings.push(depth + 1);
        pieces.push([p, mid]);
        halvings.push(depth + 1);
    }
    Ok((first, done))
}

/// What a piece's lift bound came to.
enum Verdict {
    /// The lift of the piece's Hermite spline is within this distance of the surface point the
    /// edge's curve is over, everywhere on the piece.
    Within(f64),
    /// The piece's angle range holds this boundary of the form's quarters inside it.
    Kink(f64),
    /// Nothing is proved (a derivative enclosure too wide, or one that could not be made).
    Unbounded,
}

/// The enclosures of an edge's curve and its first four derivatives over a parameter range.
enum Source {
    Nurbs(NurbsCurve),
    Line {
        start: [f64; 3],
        direction: [f64; 3],
    },
    /// A circle or ellipse: each coordinate of each derivative within `reach` of nothing (of
    /// `origin` for the point itself).
    Round {
        origin: [f64; 3],
        reach: [f64; 3],
    },
}

impl Source {
    fn of(curve: &BCurve) -> R<Self> {
        let flat = |h: &[[f64; 4]]| h.iter().flatten().copied().collect::<Vec<f64>>();
        let spline = |knots: &[f64], n: usize, pw: Vec<f64>| -> R<Self> {
            let p = knots.len().checked_sub(n + 1).filter(|p| *p >= 1).ok_or("an edge curve whose knots and points disagree")?;
            Ok(Self::Nurbs(NurbsCurve { p, n, u: knots.to_vec(), pw }))
        };
        match curve {
            BCurve::Spline { knots, points } => {
                let h: Vec<[f64; 4]> = points.iter().map(|p| [p[0], p[1], p[2], 1.0]).collect();
                spline(knots, points.len(), flat(&h))
            }
            BCurve::RationalSpline { knots, homogeneous } => spline(knots, homogeneous.len(), flat(homogeneous)),
            BCurve::Line { start, end } => Ok(Self::Line {
                start: *start,
                direction: std::array::from_fn(|i| end.get(i).copied().unwrap_or(0.0) - start.get(i).copied().unwrap_or(0.0)),
            }),
            BCurve::Circle { frame, radius } => Ok(Self::Round {
                origin: frame.origin,
                reach: std::array::from_fn(|i| {
                    radius.abs() * (frame.x_axis.get(i).copied().unwrap_or(0.0).abs() + frame.y_axis.get(i).copied().unwrap_or(0.0).abs())
                }),
            }),
            BCurve::Ellipse { frame, radii } => Ok(Self::Round {
                origin: frame.origin,
                reach: std::array::from_fn(|i| {
                    radii[0].abs() * frame.x_axis.get(i).copied().unwrap_or(0.0).abs()
                        + radii[1].abs() * frame.y_axis.get(i).copied().unwrap_or(0.0).abs()
                }),
            }),
            _ => Err(unsupported("an edge of a face that winds round its axis, whose curve is a polyline or a traced intersection")),
        }
    }

    /// The point and its derivatives 1 to 4, each enclosed over `[lo, hi]`.
    fn derivs(&self, lo: f64, hi: f64) -> R<Vec<V3<Ivl>>> {
        let at = |a: [f64; 3]| V3 { x: Ivl::from(a[0]), y: Ivl::from(a[1]), z: Ivl::from(a[2]) };
        match self {
            Self::Nurbs(n) => curve_derivs_over(n, Ivl::new(lo, hi), 4, None).map_err(|e| format!("an edge curve's derivatives: {e}")),
            Self::Line { start, direction } => {
                let t = Ivl::new(lo, hi);
                let point = |i: usize| Ivl::from(start.get(i).copied().unwrap_or(0.0)) + t * Ivl::from(direction.get(i).copied().unwrap_or(0.0));
                Ok(vec![V3 { x: point(0), y: point(1), z: point(2) }, at(*direction), at([0.0; 3]), at([0.0; 3]), at([0.0; 3])])
            }
            Self::Round { origin, reach } => {
                let around = |c: [f64; 3], r: [f64; 3]| V3 {
                    x: Ivl::new(c[0] - r[0], c[0] + r[0]),
                    y: Ivl::new(c[1] - r[1], c[1] + r[1]),
                    z: Ivl::new(c[2] - r[2], c[2] + r[2]),
                };
                let d = around([0.0; 3], *reach);
                Ok(vec![around(*origin, *reach), d, d, d, d])
            }
        }
    }
}

/// `a * b` of enclosures summed: the dot product of an enclosed vector with a plain one.
fn dot(d: &V3<Ivl>, v: Vec3) -> Ivl {
    d.x * Ivl::from(v.x) + d.y * Ivl::from(v.y) + d.z * Ivl::from(v.z)
}

/// The square of an enclosure (never below 0, which `a * a` is not told).
fn square(a: Ivl) -> Ivl {
    let (l, h) = (a.lo * a.lo, a.hi * a.hi);
    if a.lo <= 0.0 && a.hi >= 0.0 { Ivl::new(0.0, l.max(h)) } else { Ivl::new(l.min(h), l.max(h)) }
}

/// Truncated power series of enclosures, coefficient `k` the enclosure of f^(k)(t)/k! over the
/// piece (so each is valid at every t of it).
type Series = [Ivl; 4];

fn series_mul(a: &Series, b: &Series) -> Series {
    std::array::from_fn(|k| {
        let mut sum = Ivl::from(0.0);
        for (i, x) in a.iter().enumerate().take(k + 1) {
            if let Some(y) = b.get(k - i) {
                sum = sum + *x * *y;
            }
        }
        sum
    })
}

/// A bound on the distance, over the piece `[p, q]`, between the lift of its Hermite spline
/// (cubic in the form's parameters through the exact values and slopes at both ends) and the
/// surface point the edge's curve is over.
///
/// The Hermite remainder of a function with four derivatives is at most h^4/384 of the largest
/// fourth derivative on the piece (it vanishes with its slope at both ends). That bounds the
/// error of the form parameter `u` and of the height `v`; the lift moves by at most the radius
/// times the angle's error, and the angle by at most `4 tan(pi/8)` times the parameter's (the
/// parameter runs along the angle at least `tan(pi/8)/4` per radian), plus the height's error
/// times `sqrt(1 + slope^2)`. The fourth derivatives are enclosed in interval arithmetic
/// (solidcore's `curve_derivs_over` for the curve, then the angle's and the parameter's chain
/// rule on series of enclosures), with the quarter's tangent in [-tan(pi/8), tan(pi/8)].
/// The parameter is smooth only inside a quarter of a turn, so a piece whose angle range holds
/// a boundary of the quarters is a `Kink` (to be cut there), not bounded.
fn lift_bound(ax: &Axis, source: &Source, [p, q]: [End; 2]) -> R<Verdict> {
    let h = q.t - p.t;
    let span = Ivl::new(0.0_f64.min(h), 0.0_f64.max(h));
    let d = source.derivs(p.t.min(q.t), p.t.max(q.t))?;
    let (x_axis, y_axis) = (ax.x, ax.y);
    let series_of = |axis: Vec3| -> Option<[Ivl; 5]> {
        let mut out = [Ivl::from(0.0); 5];
        let mut factorial = 1.0;
        for (k, (slot, dk)) in out.iter_mut().zip(&d).enumerate() {
            if k > 0 {
                factorial *= k as f64;
            }
            let mut v = dot(dk, axis);
            if k == 0 {
                v = v - Ivl::from(ax.origin.dot(axis));
            }
            *slot = v / Ivl::from(factorial);
        }
        Some(out)
    };
    let (Some(xs), Some(ys)) = (series_of(x_axis), series_of(y_axis)) else {
        return Ok(Verdict::Unbounded);
    };
    // The height's fourth derivative (D4 . z, the plain derivative: 24 times its coefficient).
    let v4 = d.get(4).map_or(Ivl::whole(), |d4| dot(d4, ax.z)).mag();
    let v1 = d.get(1).map_or(Ivl::whole(), |d1| dot(d1, ax.z));
    let head = |s: &[Ivl; 5]| -> Series { std::array::from_fn(|k| s.get(k).copied().unwrap_or_default()) };
    let derivative = |s: &[Ivl; 5]| -> Series { std::array::from_fn(|k| s.get(k + 1).copied().unwrap_or_default() * Ivl::from((k + 1) as f64)) };
    let (x, y) = (head(&xs), head(&ys));
    let (dx, dy) = (derivative(&xs), derivative(&ys));
    let (a, b) = (series_mul(&x, &dy), series_mul(&y, &dx));
    let numerator: Series = std::array::from_fn(|k| a.get(k).copied().unwrap_or_default() - b.get(k).copied().unwrap_or_default());
    let (xx, yy) = (series_mul(&x, &x), series_mul(&y, &y));
    let mut den: Series = std::array::from_fn(|k| xx.get(k).copied().unwrap_or_default() + yy.get(k).copied().unwrap_or_default());
    let den0 = square(x[0]) + square(y[0]);
    if !(den0.lo > 0.0) {
        return Ok(Verdict::Unbounded);
    }
    den[0] = den0;
    // The angle's derivative, as a series: numerator / denominator.
    let mut rate: Series = [Ivl::from(0.0); 4];
    for k in 0..4 {
        let mut v = numerator.get(k).copied().unwrap_or_default();
        for j in 1..=k {
            v = v - den.get(j).copied().unwrap_or_default() * rate.get(k - j).copied().unwrap_or_default();
        }
        if let Some(r) = rate.get_mut(k) {
            *r = v / den0;
        }
    }
    let rate0 = rate[0];
    // The angle's range over the piece, and the boundaries of the quarters inside it.
    let range =
        if rate0.lo > 0.0 || rate0.hi < 0.0 { Ivl::new(p.theta.min(q.theta), p.theta.max(q.theta)) } else { Ivl::from(p.theta) + span * rate0 };
    if !(range.lo - KINK_SLACK..=range.hi + KINK_SLACK).contains(&q.theta) {
        return Ok(Verdict::Unbounded);
    }
    if let Some(verdict) = quarter_boundary(range) {
        return Ok(verdict);
    }
    // t = tan(psi/2 - pi/8) runs in [-tan(pi/8), tan(pi/8)] inside a quarter, with
    // dt/dtheta = (1 + t^2)/2, and du/dtheta = c (1 + t^2) for c = 1/(4 tan(pi/8)).
    let reach = det::tan(FRAC_PI_8);
    let mut tangent: Series = [Ivl::from(0.0); 4];
    tangent[0] = Ivl::new(-reach, reach);
    for k in 0..3 {
        let square_t = series_mul(&tangent, &tangent);
        let mut one_plus: Series = square_t;
        one_plus[0] = one_plus[0] + Ivl::from(1.0);
        let m = series_mul(&one_plus, &rate);
        if let Some(t) = tangent.get_mut(k + 1) {
            *t = m.get(k).copied().unwrap_or_default() * Ivl::from(0.5) / Ivl::from((k + 1) as f64);
        }
    }
    let mut g = series_mul(&tangent, &tangent);
    g[0] = g[0] + Ivl::from(1.0);
    let c = Ivl::from(0.25) / Ivl::from(reach);
    let g: Series = std::array::from_fn(|k| g.get(k).copied().unwrap_or_default() * c);
    // u' = g(theta) * theta'; its third coefficient is u/4! * 4 = u / 6.
    let slope = series_mul(&g, &rate);
    let u4 = 6.0 * slope[3].mag();
    let factor = det::powi(h.abs(), 4) / 384.0;
    let (eu, ev) = (factor * u4, factor * v4);
    // The radius over the heights the spline can be at.
    let heights = Ivl::from(p.v) + span * v1;
    let radius = (ax.radius)(heights.lo - ev).abs().max((ax.radius)(heights.hi + ev).abs());
    let climb = det::hypot((ax.radius)(1.0) - (ax.radius)(0.0), 1.0);
    let bound = radius * 4.0 * reach * eu + climb * ev;
    Ok(if bound.is_finite() { Verdict::Within(bound) } else { Verdict::Unbounded })
}

/// `Kink` at the first boundary of the form's quarters inside the angle range, `Unbounded` if the
/// range starts too far out to step to one, `None` if none is inside.
fn quarter_boundary(range: Ivl) -> Option<Verdict> {
    let first = (range.lo / FRAC_PI_2).floor();
    // Past 2^53 an f64 counter stops moving; a range starting that far off holds no useful boundary.
    if !(first.abs() < 1e15) {
        return Some(Verdict::Unbounded);
    }
    let last = (range.hi / FRAC_PI_2).ceil();
    let mut k = first;
    while k <= last {
        let boundary = k * FRAC_PI_2;
        if (range.lo + KINK_SLACK..range.hi - KINK_SLACK).contains(&boundary) {
            return Some(Verdict::Kink(boundary));
        }
        k += 1.0;
    }
    None
}

/// The point of the piece `[p, q]` where the angle is `boundary` (bisected on the angle followed
/// from the piece's own ends).
fn crossing(ax: &Axis, c: &CurveEval, [p, q]: [End; 2], boundary: f64) -> R<End> {
    let (mut lo, mut hi) = (p.t, q.t);
    let below = p.theta < boundary;
    let guess = |t: f64| p.theta + (q.theta - p.theta) * (t - p.t) / (q.t - p.t);
    for _ in 0..BISECTIONS {
        let m = 0.5 * (lo + hi);
        let e = ax.end(c, m, Some(guess(m)))?;
        if (e.theta < boundary) == below {
            lo = m;
        } else {
            hi = m;
        }
    }
    let m = 0.5 * (lo + hi);
    ax.end(c, m, Some(guess(m)))
}

/// The loops of a face that winds round its axis on a form that does not close on itself: each
/// use's pcurve moved by whole turns so that it starts where the one before it ends, the loop
/// then moved by whole turns to start on the form's range `range` in u. A pcurve moved a turn is
/// moved four parameters: the form's control points are the same on each. A loop that does not
/// close once unwrapped, or that runs further than the form does, is refused. The loop that runs
/// furthest (the outer) is put on the form's first turn; each other loop (a hole) goes on the turn
/// of the form where it is inside the outer, and is refused where that is no turn or more than one.
pub(super) fn unwind(edge_loops: &[Vec<(u32, bool)>], pcs: &mut [Vec<Curve2>], range: [f64; 2]) -> R<()> {
    let at = |c: &Curve2, end: bool| -> R<[f64; 2]> {
        let [a, b] = c.interval().ok_or("pcurve interval")?;
        solidcore_ops::pcurve::eval(c, if end { b } else { a }).ok_or_else(|| "pcurve end".to_string())
    };
    // Each loop on its own: its uses' moves to run on from one another, and its extent in u.
    let mut moves_of = Vec::new();
    let mut extent_of = Vec::new();
    for (l, loop_pcs) in edge_loops.iter().zip(pcs.iter()) {
        let mut previous: Option<f64> = None;
        let mut first = 0.0;
        let mut moves = Vec::new();
        for (&(_, forward), c) in l.iter().zip(loop_pcs.iter()) {
            let (s, e) = (at(c, false)?[0], at(c, true)?[0]);
            let (start, end) = if forward { (s, e) } else { (e, s) };
            let by = previous.map_or(0.0, |p| ((p - start) / FORM_TURN).round() * FORM_TURN);
            if previous.is_none() {
                first = start;
            }
            previous = Some(end + by);
            moves.push(by);
        }
        // The last use ends where the first starts, to within a turn's fraction.
        if let Some(p) = previous
            && (p - first).abs() > 0.5 * FORM_TURN
        {
            return Err(unsupported(format!("a loop that winds {:.1} turns about its axis and does not close", (p - first) / FORM_TURN)));
        }
        // The loop's extent in u, from the points each pcurve passes through.
        let (mut lo, mut hi) = (f64::INFINITY, f64::NEG_INFINITY);
        for (c, by) in loop_pcs.iter().zip(&moves) {
            let [a, b] = c.interval().ok_or("pcurve interval")?;
            for k in 0..=32 {
                let q = solidcore_ops::pcurve::eval(c, a + (b - a) * f64::from(k) / 32.0).ok_or("pcurve point")?;
                lo = lo.min(q[0] + by);
                hi = hi.max(q[0] + by);
            }
        }
        moves_of.push(moves);
        extent_of.push((lo, hi));
    }
    // The outer loop is the one that runs furthest in u (a hole lies inside it): it is moved to
    // the form's first turn. Each other loop is a closed curve that goes round no turn, so it
    // may lie on any turn of the form: it goes on the turn where it is inside the outer loop.
    let outer = (0..extent_of.len()).max_by(|&i, &j| {
        let width = |k: usize| extent_of.get(k).map_or(0.0, |(lo, hi)| hi - lo);
        width(i).total_cmp(&width(j)).then(j.cmp(&i))
    });
    let Some(outer) = outer else { return Ok(()) };
    let (lo, hi) = *extent_of.get(outer).ok_or("loop extent")?;
    let outer_whole = ((range[0] - FORM_SLACK - lo) / FORM_TURN).ceil() * FORM_TURN;
    if !(hi + outer_whole <= range[1] + FORM_SLACK) {
        return Err(unsupported("a loop that winds further round its axis than its face's form"));
    }
    let outer_moves: Vec<f64> = moves_of.get(outer).ok_or("loop moves")?.iter().map(|by| by + outer_whole).collect();
    let mut whole_of = vec![outer_whole; pcs.len()];
    for k in (0..pcs.len()).filter(|&k| k != outer) {
        let (lo, hi) = *extent_of.get(k).ok_or("loop extent")?;
        let first = ((range[0] - FORM_SLACK - lo) / FORM_TURN).ceil() * FORM_TURN;
        if !(hi + first <= range[1] + FORM_SLACK) {
            return Err(unsupported("a loop that winds further round its axis than its face's form"));
        }
        // Where the loop's first use starts, on each turn the form has room for.
        let start = {
            let c = pcs.get(k).and_then(|l| l.first()).ok_or("loop pcurves")?;
            let by = moves_of.get(k).and_then(|m| m.first()).ok_or("loop moves")?;
            let q = at(c, false)?;
            [q[0] + by, q[1]]
        };
        let outer_pcs = pcs.get(outer).ok_or("loop pcurves")?;
        let mut on = None;
        let mut turn = 0.0;
        while hi + first + turn <= range[1] + FORM_SLACK {
            if inside(outer_pcs, &outer_moves, [start[0] + first + turn, start[1]])? {
                if on.is_some() {
                    return Err(unsupported("a loop inside the face's outer loop on more than one turn of its form"));
                }
                on = Some(first + turn);
            }
            turn += FORM_TURN;
        }
        *whole_of.get_mut(k).ok_or("loop turn")? =
            on.ok_or_else(|| unsupported("a loop that is inside the face's outer loop on no turn of its form"))?;
    }
    for ((loop_pcs, moves), whole) in pcs.iter_mut().zip(moves_of).zip(whole_of) {
        for (c, by) in loop_pcs.iter_mut().zip(moves) {
            shift_u(c, by + whole);
        }
    }
    Ok(())
}

/// Whether the point `q` of the form's (u, v) is inside the loop whose uses are `loop_pcs`, each
/// moved along u by the matching entry of `moves`: the parity of the loop's crossings of the ray
/// from `q` up the v direction. Each use is cut into [`CROSSING_CELLS`] cells of its parameter;
/// a cell whose ends lie either side of `q`'s u holds a crossing, which is bisected on the
/// pcurve itself for its v.
fn inside(loop_pcs: &[Curve2], moves: &[f64], q: [f64; 2]) -> R<bool> {
    let mut crossings = 0_usize;
    for (c, by) in loop_pcs.iter().zip(moves) {
        let [a, b] = c.interval().ok_or("pcurve interval")?;
        let point = |t: f64| solidcore_ops::pcurve::eval(c, t).ok_or("pcurve point");
        let mut t0 = a;
        let mut left = point(t0)?[0] + by < q[0];
        for i in 1..=CROSSING_CELLS {
            let t1 = if i == CROSSING_CELLS { b } else { a + (b - a) * i as f64 / CROSSING_CELLS as f64 };
            let now = point(t1)?[0] + by < q[0];
            if now != left {
                let (mut lo, mut hi) = (t0, t1);
                for _ in 0..BISECTIONS {
                    let mid = 0.5 * (lo + hi);
                    if (point(mid)?[0] + by < q[0]) == left {
                        lo = mid;
                    } else {
                        hi = mid;
                    }
                }
                if point(0.5 * (lo + hi))?[1] > q[1] {
                    crossings += 1;
                }
            }
            t0 = t1;
            left = now;
        }
    }
    Ok(crossings % 2 == 1)
}

/// `c` moved by `by` along u.
fn shift_u(c: &mut Curve2, by: f64) {
    match c {
        Curve2::Spline { points, .. } => points.iter_mut().for_each(|p| p[0] += by),
        Curve2::RationalSpline { homogeneous, .. } => {
            for h in homogeneous {
                let w = h[2];
                h[0] += by * w;
            }
        }
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::indexing_slicing)]
mod tests {
    use super::*;

    /// A straight pcurve from `a` to `b` in the form's (u, v).
    fn line(a: [f64; 2], b: [f64; 2]) -> Curve2 {
        Curve2::Spline { knots: vec![0.0, 0.0, 1.0, 1.0], points: vec![a, b] }
    }

    fn polygon(corners: &[[f64; 2]]) -> Vec<Curve2> {
        (0..corners.len()).map(|i| line(corners[i], corners[(i + 1) % corners.len()])).collect()
    }

    /// A two-turn strip (a thread's flank: the band between two helices, v rising by 1 a turn) with
    /// a hole in its second turn. The hole's pcurves come in the first turn's u, as an angle does;
    /// it goes where the strip is: at the height it has, the strip is there on the second turn
    /// only, not on the first.
    #[test]
    fn a_hole_goes_on_the_turn_of_the_strip_it_is_inside() {
        let strip = polygon(&[[0.0, 0.0], [8.0, 2.0], [8.0, 3.0], [0.0, 1.0]]);
        let hole = polygon(&[[0.5, 1.4], [0.75, 1.4], [0.75, 1.6], [0.5, 1.6]]);
        let loops = vec![vec![(0, true), (1, true), (2, true), (3, true)], vec![(4, true), (5, true), (6, true), (7, true)]];
        let mut pcs = vec![strip, hole];
        unwind(&loops, &mut pcs, [0.0, 8.0]).unwrap();
        let start = solidcore_ops::pcurve::eval(&pcs[1][0], 0.0).unwrap();
        assert!((start[0] - 4.5).abs() < 1e-12 && (start[1] - 1.4).abs() < 1e-12, "{start:?}");
        let outer = solidcore_ops::pcurve::eval(&pcs[0][0], 0.0).unwrap();
        assert!(outer[0].abs() < 1e-12, "{outer:?}");
    }

    /// A frame that lies along no coordinate axis, as a part's holes do: its origin and its
    /// x, y and z axes.
    fn oblique() -> [Vec3; 4] {
        let z = Vec3::new(-0.384, 0.923, 0.02).normalized().unwrap();
        let x = Vec3::new(0.3, 0.1, 1.0).cross(z).normalized().unwrap();
        [Vec3::new(141.1, 21.6, 20.6), x, z.cross(x), z]
    }

    /// A helix as CAD systems write one: rational quadratic arcs of a sixth of a turn each (a
    /// circle's arc seen along the axis, the height rising evenly through the control points),
    /// `spans` of them over the parameter 0 to 1, about the z axis of `frame`.
    fn helix([o, x, y, z]: [Vec3; 4], radius: f64, pitch: f64, spans: usize) -> BCurve {
        let step = TAU / 6.0;
        let weight = det::cos(0.5 * step);
        let at = |turn: f64, r: f64, w: f64| {
            let p = o + x * (r * det::cos(turn)) + y * (r * det::sin(turn)) + z * (pitch * turn / TAU);
            [w * p.x, w * p.y, w * p.z, w]
        };
        let mut knots = vec![0.0; 3];
        let mut homogeneous = vec![at(0.0, radius, 1.0)];
        for i in 0..spans {
            let start = step * i as f64;
            homogeneous.push(at(start + 0.5 * step, radius / weight, weight));
            homogeneous.push(at(start + step, radius, 1.0));
            let knot = if i + 1 == spans { 1.0 } else { (i + 1) as f64 / spans as f64 };
            knots.extend([knot, knot]);
        }
        knots.push(1.0);
        BCurve::RationalSpline { knots, homogeneous }
    }

    /// A thread's helix on its cylinder, over most of its eleven turns. A piece that holds a
    /// boundary of the form's quarters is cut there, and the cut lands a rounding to one side of
    /// the boundary. Where the enclosure of the angle's rate over the piece up to the cut is too
    /// wide to say the angle runs one way (it is, about an axis along no coordinate axis), that
    /// piece was judged to hold the boundary again and cut at the same place, thirty times, and
    /// the face was refused ("takes more than 4000 pieces"). It is halved instead, and the
    /// pcurve is made.
    #[test]
    fn a_piece_cut_at_a_quarter_boundary_is_not_cut_there_again() {
        let (radius, pitch, spans) = (4.2, 1.25, 66);
        let frame = oblique();
        let [o, x, y, z] = frame;
        let label = BSurface::Cylinder { frame: solidcore_record::brep::Frame { origin: o.into(), x_axis: x.into(), y_axis: y.into() }, radius };
        let curve = helix(frame, radius, pitch, spans);
        let on = CurveEval::new(&curve).unwrap();
        // The angle the helix is at, counting its turns, and its height.
        let place = |t: f64| {
            let d = on.point(t).unwrap() - o;
            assert!((det::hypot(d.dot(x), d.dot(y)) - radius).abs() < 1e-9, "off the cylinder at {t}");
            let about = spans as f64 / 6.0 * TAU * t;
            let angle = det::atan2(d.dot(y), d.dot(x));
            (angle + TAU * ((about - angle) / TAU).round(), d.dot(z))
        };
        for interval in [[0.0176, 0.7958], [0.0855, 0.877], [0.0, 1.0]] {
            let pc = pcurve(&label, &curve, interval, 0.02).unwrap_or_else(|e| panic!("{interval:?}: {e}"));
            let [a, b] = pc.interval().unwrap();
            let (start, end) = (solidcore_ops::pcurve::eval(&pc, a).unwrap(), solidcore_ops::pcurve::eval(&pc, b).unwrap());
            let ((from, low), (to, high)) = (place(interval[0]), place(interval[1]));
            // It runs the turns the helix does, and rises as it does.
            assert!(((end[0] - start[0]) - (form::param(to) - form::param(from))).abs() < 1e-9, "{interval:?}: {start:?} to {end:?}");
            assert!(((end[1] - start[1]) - (high - low)).abs() < 1e-9, "{interval:?}: {start:?} to {end:?}");
        }
    }

    /// The same hole low in the strip is on its first turn.
    #[test]
    fn a_hole_low_in_the_strip_stays_on_the_first_turn() {
        let strip = polygon(&[[0.0, 0.0], [8.0, 2.0], [8.0, 3.0], [0.0, 1.0]]);
        let hole = polygon(&[[0.5, 0.4], [0.75, 0.4], [0.75, 0.6], [0.5, 0.6]]);
        let loops = vec![vec![(0, true), (1, true), (2, true), (3, true)], vec![(4, true), (5, true), (6, true), (7, true)]];
        let mut pcs = vec![strip, hole];
        unwind(&loops, &mut pcs, [0.0, 8.0]).unwrap();
        let start = solidcore_ops::pcurve::eval(&pcs[1][0], 0.0).unwrap();
        assert!((start[0] - 0.5).abs() < 1e-12, "{start:?}");
    }

    /// #21750: a piece that starts a hair (1e-15) off the axis has its angle's rate enclosed
    /// within about ±5e29, so its angle range spans more quarters than an f64 counter can step.
    #[test]
    fn a_piece_whose_angle_range_spans_more_quarters_than_a_float_can_count_is_unbounded() {
        let (send, receive) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let ax = Axis {
                origin: Vec3::new(0.0, 0.0, 0.0),
                x: Vec3::new(1.0, 0.0, 0.0),
                y: Vec3::new(0.0, 1.0, 0.0),
                z: Vec3::new(0.0, 0.0, 1.0),
                radius: Box::new(|_| 1.0),
            };
            for i in 0..32 {
                let gap = 1e-15 * (1.0 + f64::from(i) / 32.0);
                let source = Source::Line { start: [gap, gap, 0.0], direction: [1.0, 1.0, 0.0] };
                let end = |t: f64| End {
                    t,
                    theta: det::atan2(gap + t, gap + t),
                    u: 0.0,
                    v: 0.0,
                    du: 0.0,
                    dv: 0.0,
                    d_theta: 0.0,
                    before: None,
                    shared: [0.0; 2],
                };
                let verdict = match lift_bound(&ax, &source, [end(0.0), end(1.0)]) {
                    Ok(Verdict::Unbounded) => "unbounded".to_string(),
                    Ok(Verdict::Kink(at)) => format!("a kink at {at}"),
                    Ok(Verdict::Within(bound)) => format!("within {bound}"),
                    Err(e) => e,
                };
                send.send((gap, verdict)).unwrap();
            }
        });
        for _ in 0..32 {
            let (gap, verdict) = receive.recv_timeout(std::time::Duration::from_secs(20)).expect("lift_bound did not return within 20 s");
            assert_eq!(verdict, "unbounded", "gap {gap}");
        }
    }

    /// A range that starts near its piece and only ends past the counter (a rate enclosed
    /// lopsidedly) still gives the first boundary inside it, as on main.
    #[test]
    fn a_range_that_only_ends_past_the_float_counter_still_gives_its_first_quarter_boundary() {
        let kink = |lo: f64, hi: f64| match quarter_boundary(Ivl::new(lo, hi)) {
            Some(Verdict::Kink(at)) => Some(at),
            _ => None,
        };
        assert_eq!(kink(-3.0, 1e30), Some(-FRAC_PI_2));
        assert_eq!(kink(-3.0, f64::INFINITY), Some(-FRAC_PI_2));
        assert_eq!(kink(0.1, 2e16), Some(FRAC_PI_2));
        assert!(matches!(quarter_boundary(Ivl::new(-1e30, -3.0)), Some(Verdict::Unbounded)));
    }
}
