//! A curve on a surface offset along the surface: the curve whose points lie a given geodesic
//! distance from the curve, each reached by the geodesic that leaves the curve square to it in
//! the surface's tangent plane. A band of constant width on the surface, as a chamfer's or a
//! shoulder's boundary needs.
//!
//! Not upstream. The construction, every step the surface's own derivatives:
//! - Stations at even steps of the curve's interval asked, its ends included. At each, the
//!   curve's point dropped onto the surface (its foot `(u, v)`), the unit normal
//!   `n = S_u x S_v / |S_u x S_v|`, the curve's tangent taken into the tangent plane, and the
//!   direction square to it there, `w = n x t` (to the left about `n`) or `-w` (to the right).
//! - From the foot along `w`, the geodesic of length `distance`: in arc length `s`,
//!   `x'' = S_u u'' + S_v v'' + Q` with `Q = S_uu u'^2 + 2 S_uv u'v' + S_vv v'^2` normal to the
//!   surface, so `[E F; F G] (u'', v'') = -(S_u . Q, S_v . Q)` (`E`, `F`, `G` the first
//!   fundamental form; each derivative read on the spans the geodesic runs into, as a rational
//!   sphere's quarters differ at their knots), integrated by the classical fourth-order
//!   Runge-Kutta rule from
//!   `(u, v)` and the parameter direction of `w`, each step cut where it meets one of the
//!   surface's knot lines (its seam included) so that every step reads one span, where the
//!   equation is smooth (a rational circle's second derivatives jump at its quarters). The
//!   step count doubles from 16 until two
//!   successive end points lie within a tenth of the tolerance of each other (at most
//!   [`MAX_STEPS`]). A geodesic crosses a periodic surface's seam; one leaving the surface's
//!   parameter box elsewhere is refused, and so is one whose steps run more than 2^20 times
//!   round a periodic surface (past that a knot line's copy is not resolved).
//! - Where neighbouring ends run back against the curve's direction carried along the
//!   geodesics to them (the offset's own direction there), the offset folds over itself and is
//!   refused.
//! - The offset is the cubic B-spline interpolating the geodesics' end points at the stations'
//!   own parameters. It is measured at the middle of every span: the geodesic shot from the
//!   curve there against the spline's point there. While the worst is past the tolerance the
//!   stations double (from 17, at most [`MAX_STATIONS`]).
//! - An interpolating cubic is smooth to its second derivative, and across a place where the
//!   offset's own second derivative jumps it nears it only with the square of the stations'
//!   spacing. The offset's jumps where the curve's second or third does (the third, as the
//!   offset's speed turns on the curve's curvature): at a circle's quarters, a rational quadratic
//!   each, whose parameter speeds up and slows down within every quarter (#41333), where a line
//!   runs into an arc in one spline, at a cubic's knots. Each such [`Joint`] far enough from the
//!   next for the stations is made a station, and the cubics either side of it are fitted apart,
//!   to one direction there (the curve's tangent carried along the geodesic) and the speed the
//!   stations give: one speed where the offset has one, else each side its own. A curve with no
//!   joint is one cubic, as above.
//!
//! What holds: at every station the offset passes through the end of the geodesic of length
//! `distance` (to the integration's tolerance); between stations its distance from the shot
//! geodesics' ends is measured at the span middles and returned ([`GeodesicOffset::worst`]).
//! Measured, not proved.
//!
//! [`geodesic_end`] gives one station's geodesic end and the curve's tangent carried to it (the
//! offset's own point and direction there), as the construction shoots them; [`geodesic_from`]
//! one geodesic from a point along a direction, as a curve, built the same way, and
//! [`geodesic_run`] the same one read off one integration.

use std::cell::Cell;
use std::collections::BTreeMap;

use crate::curve::curve::p2::CurveKind;
use crate::curve::curve::Curve;
use crate::error::SolidError;
use crate::geom::extent1d::Extent1d;
use crate::geom::extent2d::Extent2d;
use crate::kernel::Kernel;
use crate::math::{det, Point2, Point3, Vec3, EFF_ZERO_DEG};
use crate::nurbs::b_spline_curve::BSplineCurve;
use crate::nurbs::b_spline_surface::SurfParamType;
use crate::nurbs::b_spline_surface_n_lib::p2::EvaluateFlags;
use crate::nurbs::crv_fit::p1::ParamMethod;
use crate::surface::implicit::AnalyticSupport;
use crate::surface::surface::p4::NoObject;
use crate::surface::surface::p5::DropPointOptions;
use crate::surface::surface::{Surface, SurfaceKind};

const OP: &str = "curve::geodesic_offset";

/// The most Runge-Kutta steps along one geodesic.
pub const MAX_STEPS: usize = 4096;
/// The most steps along a geodesic whose stations are read off one integration
/// ([`geodesic_run`]): a station's own integration ([`geodesic_from`]) has up to [`MAX_STEPS`] over
/// its own length, shorter than the whole, so the one that gives them all may take more.
const MOST_ALONG: usize = 4 * MAX_STEPS;
/// The most stations along the curve, beside those its joints add.
pub const MAX_STATIONS: usize = 1025;
/// The stations the construction starts from.
const FIRST_STATIONS: usize = 17;
/// The steps the integration starts from.
const FIRST_STEPS: usize = 16;
/// The most steps, cuts at knot lines included, per step asked.
const MAX_CUTS: usize = 8;
/// The Newton corrections of a step's length to land on a knot line.
const NEWTON_CUTS: usize = 3;
/// A knot line this small a fraction of a step from either end is not cut at.
const CUT_MARGIN: f64 = 1e-9;

/// The most lengths [`geodesic_from`] asks a geodesic that stops at a side for: each at most half
/// the one before, or at least twice the longest it has run whole, and 2^64 is past any ratio of
/// finite lengths a tolerance resolves.
const EXIT_HALVINGS: usize = 64;

/// The reason of an offset whose geodesics run out of the surface's parameter box ([`leaves`]).
const LEAVES: &str = "the offset leaves the surface: a geodesic runs out of its parameter box";
/// The reason of an offset past the curve's radius of curvature on the surface, whose ends run
/// back against the curve ([`geodesic_offset`]).
const FOLDS: &str =
    "the offset folds over itself: the distance is past the curve's radius of curvature on the surface";

/// A geodesic leaving the surface's parameter box.
fn leaves() -> GeodesicError {
    GeodesicError::Overrun(Overrun::Leaves)
}

/// How an offset ran too far for its surface: a shorter distance may not.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Overrun {
    /// The distance is past the curve's radius of curvature on the surface: the offset folds
    /// over itself.
    Folds,
    /// A geodesic runs out of the surface's parameter box.
    Leaves,
}

impl Overrun {
    /// The reason this module gives the overrun, in the kernel's words.
    #[must_use]
    pub const fn reason(self) -> &'static str {
        match self {
            Overrun::Folds => FOLDS,
            Overrun::Leaves => LEAVES,
        }
    }
}

/// The refusal of this module's offsets and geodesics: one of its own overruns, typed, so a
/// caller that extends by the distance names it as an extension too long
/// ([`crate::surface::extend::ExtendRefusal`]) by its variant; or any other of the kernel's. As
/// a [`SolidError`] an overrun is the `InvalidInput` of this module's operation with its reason
/// ([`Overrun::reason`], [`GeodesicError::into_solid_error`]), so it reads as it always did.
///
/// Neither way is a `From`: a kernel refusal becomes one by `map_err(GeodesicError::Kernel)`,
/// and one becomes a [`SolidError`] by [`GeodesicError::into_solid_error`]. Closures in the
/// crate that use `?` and end in `Ok(())` (`with_mark_lock`'s, for one) infer their error as
/// the one type `SolidError` converts both to and from; a second such type would leave them
/// none.
#[derive(Debug)]
pub enum GeodesicError {
    /// The distance too long for the surface.
    Overrun(Overrun),
    /// Any other refusal: bad input, a singular surface, no convergence, a cancelled run.
    Kernel(SolidError),
}

impl GeodesicError {
    /// The refusal as the kernel's: an overrun is the `InvalidInput` of this module's operation
    /// with its reason, any other the kernel's own.
    #[must_use]
    pub fn into_solid_error(self) -> SolidError {
        match self {
            GeodesicError::Overrun(o) => SolidError::invalid_input(OP, o.reason()),
            GeodesicError::Kernel(e) => e,
        }
    }
}

impl std::fmt::Display for GeodesicError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            GeodesicError::Overrun(o) => {
                std::fmt::Display::fmt(&SolidError::invalid_input(OP, o.reason()), f)
            }
            GeodesicError::Kernel(e) => std::fmt::Display::fmt(e, f),
        }
    }
}

impl std::error::Error for GeodesicError {}

/// The results of this module: its refusals typed ([`GeodesicError`]).
pub type Result<T> = std::result::Result<T, GeodesicError>;

fn invalid(reason: &'static str) -> GeodesicError {
    GeodesicError::Kernel(SolidError::invalid_input(OP, reason))
}

/// Which side of a curve on a surface the offset lies on, about the surface's own normal
/// (`S_u x S_v`): to the left of the curve's direction of travel (`n x t`), or to the right.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Side {
    /// `n x t`.
    Left,
    /// `-(n x t)`.
    Right,
}

/// A curve offset along a surface ([`geodesic_offset`]).
#[derive(Clone, Debug)]
pub struct GeodesicOffset {
    /// The offset, a cubic B-spline on the curve's own parameters.
    pub curve: Curve,
    /// The largest distance found, at the middle of each span, between the offset and the end
    /// of the geodesic shot from the curve there.
    pub worst: f64,
    /// The stations the offset was built through.
    pub stations: usize,
    /// The stations' parameters, in order.
    params: Vec<f64>,
}

/// A place inside the interval where the curve runs on in its own direction but one of its first
/// three derivatives jumps: the offset may be fitted apart either side of it.
#[derive(Clone, Copy, Debug)]
struct Joint {
    /// The curve's parameter there.
    at: f64,
    /// Whether the offset has one speed there: the curve's speed and its curvature do not jump
    /// (a circle's quarters; not where a line runs into an arc, whose offset is longer or
    /// shorter than it).
    even: bool,
}

/// A fit's stations: what [`fitted`] interpolates.
struct Stations {
    params: Vec<f64>,
    points: Vec<Point3>,
    /// The fit's direction at every station; read only where there are joints.
    tangents: Vec<Vec3>,
    /// The stations that are joints, in order, and whether each is even ([`Joint::even`]).
    joints: Vec<(usize, bool)>,
}

/// `curve` over `interval` of its parameter offset `distance` along `surface` (over its parameter box `domain`) to `side`,
/// within `tolerance` where the measure allows (module notes).
///
/// # Errors
/// [`GeodesicError::Overrun`] for a geodesic leaving the surface's parameter box
/// ([`Overrun::Leaves`]) or ends that run back against the curve (the distance past its radius
/// of curvature on the surface, where the offset folds over itself: [`Overrun::Folds`]); else
/// [`GeodesicError::Kernel`]: `InvalidInput` for a distance or a tolerance not finite and
/// positive, a station whose foot is not found or where the surface is singular, a curve with no
/// tangent at a station, or a geodesic winding more than 2^20 times round a periodic surface;
/// `NotConverged` when a geodesic's end does not settle within [`MAX_STEPS`] steps; those of the
/// evaluations, the drops and the fit.
pub fn geodesic_offset(
    k: &Kernel,
    surface: &Surface,
    domain: &Extent2d,
    curve: &Curve,
    interval: &Extent1d,
    distance: f64,
    side: Side,
    tolerance: f64,
) -> Result<GeodesicOffset> {
    let shoot = Shoot::new(k, surface, domain, Some(curve), distance, side, tolerance)?;
    let ivl = *interval;
    if !(ivl.min().is_finite() && ivl.max().is_finite() && ivl.min() < ivl.max()) {
        return Err(invalid("an interval of the curve finite and increasing"));
    }
    let joints = joints_of(k, curve, &ivl)?;
    // The geodesics shot, by their parameters' bits: the stations doubled hold those before them
    // and most of the middles read between those, each a geodesic settled once. (Between joints
    // not a whole number of steps apart few parameters come again; those are shot.)
    let shot: Cell<BTreeMap<u64, (Point3, Vec3)>> = Cell::new(BTreeMap::new());
    let end_at = |t: f64| -> Result<(Point3, Vec3)> {
        let mut ends = shot.take();
        let known = ends.get(&t.to_bits()).copied();
        let end = match known {
            Some(end) => end,
            None => shoot.end_at(t)?,
        };
        if known.is_none() {
            ends.extend([(t.to_bits(), end)]);
        }
        shot.set(ends);
        Ok(end)
    };
    fitted(
        k,
        |count| {
            let (params, joints) = stations_with(&ivl, count, &joints);
            let mut ends = Vec::new();
            let mut tangents = Vec::new();
            for &t in &params {
                let (end, tangent) = end_at(t)?;
                ends.push(end);
                tangents.push(tangent);
            }
            // Past the curve's radius of curvature on the surface the geodesics cross and the
            // ends run back against the curve's direction carried to them: the offset folds
            // over itself. (Each chord against the carried tangents at its own ends, in the
            // tangent planes there: on a curved surface the source's tangent can point anywhere
            // at the far end.)
            let back = ends
                .windows(2)
                .zip(tangents.windows(2))
                .any(|(e, t)| match (e, t) {
                    ([p, q], [a, b]) => {
                        let chord = *q - *p;
                        chord.dot(*a) < 0.0 || chord.dot(*b) < 0.0
                    }
                    _ => false,
                });
            if back {
                return Err(GeodesicError::Overrun(Overrun::Folds));
            }
            Ok(Stations {
                params,
                points: ends,
                tangents,
                joints,
            })
        },
        |t| Ok(end_at(t)?.0),
        tolerance,
    )
}

/// The parameters of `count` stations evenly spread over `ivl`, its ends included: where
/// [`geodesic_offset`] shoots its geodesics.
#[allow(clippy::cast_precision_loss)] // at most MAX_STATIONS
fn station_params(ivl: &Extent1d, count: usize) -> Vec<f64> {
    let steps = count.saturating_sub(1) as f64;
    (0..count).map(|i| ivl.evaluate(i as f64 / steps)).collect()
}

/// The even steps of [`station_params`]' `count` stations with the `joints` far enough apart for
/// them made stations too: from joint to joint, and to either end of `ivl`, at least
/// [`SPEED_STEPS`] of those steps, each stretch between cut into even steps no longer than them.
/// Beside the parameters, which of them are joints ([`Stations::joints`]). A joint passed over
/// is met where the stations are doubled.
#[allow(clippy::cast_precision_loss)] // at most MAX_STATIONS
fn stations_with(ivl: &Extent1d, count: usize, joints: &[Joint]) -> (Vec<f64>, Vec<(usize, bool)>) {
    let step = (ivl.max() - ivl.min()) / count.saturating_sub(1) as f64;
    // a stretch a rounding off a whole number of steps has that number
    let steps = |from: f64, to: f64| (to - from) / step;
    let least = SPEED_STEPS as f64 - 1e-9;
    let mut kept: Vec<Joint> = Vec::new();
    for j in joints {
        let before = kept.last().map_or_else(|| ivl.min(), |b| b.at);
        if steps(before, j.at) >= least && steps(j.at, ivl.max()) >= least {
            kept.push(*j);
        }
    }
    if kept.is_empty() {
        return (station_params(ivl, count), Vec::new());
    }
    let mut params = vec![ivl.min()];
    let mut at = Vec::new();
    let mut from = ivl.min();
    let ends = kept.iter().map(|j| (j.at, Some(j.even)));
    for (to, joint) in ends.chain([(ivl.max(), None)]) {
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)] // 4 to MAX_STATIONS
        let pieces = (steps(from, to) - 1e-9).ceil() as usize;
        for i in 1..pieces {
            params.push(from + (to - from) * (i as f64 / pieces as f64));
        }
        if let Some(even) = joint {
            at.push((params.len(), even));
        }
        params.push(to);
        from = to;
    }
    (params, at)
}

/// How near two one-sided derivatives are the same one, against their size: a circle's quarters
/// read from either side agree to rounding, and a curve written out in a file to its digits.
const SAME_DERIVATIVE: f64 = 1e-6;

/// The joints of `curve` inside `ivl` ([`Joint`]): the knots of its own form where one of its
/// first three derivatives jumps while its direction does not. A corner is none: the offset is
/// parted there.
fn joints_of(k: &Kernel, curve: &Curve, ivl: &Extent1d) -> Result<Vec<Joint>> {
    let mut joints = Vec::new();
    // the kinds that are a spline of their own; a line has no joints
    if !matches!(
        curve.kind(),
        CurveKind::BSpline(_)
            | CurveKind::Ellipse(_)
            | CurveKind::Hyperbola(_)
            | CurveKind::Parabola(_)
    ) {
        return Ok(joints);
    }
    let degree = curve.degree().map_err(GeodesicError::Kernel)?;
    let (knots, mults) = curve.knots(k, Some(ivl)).map_err(GeodesicError::Kernel)?;
    for (&at, &mult) in knots.iter().zip(&mults) {
        // a knot of so few copies leaves the first three derivatives whole
        if mult + 2 < degree || at <= ivl.min() || at >= ivl.max() {
            continue;
        }
        let read = |from_left: bool| {
            curve
                .evaluate(k, at, 3, from_left, false)
                .map_err(GeodesicError::Kernel)
        };
        let (left, right) = (read(true)?, read(false)?);
        let ([_, l1, l2, l3], [_, r1, r2, r3]) = (left.as_slice(), right.as_slice()) else {
            continue;
        };
        let (Ok(l), Ok(r)) = (l1.unitize(), r1.unitize()) else {
            continue;
        };
        let same =
            |a: Vec3, b: Vec3| (a - b).length() <= SAME_DERIVATIVE * a.length().max(b.length());
        // a corner, or a knot the curve does not turn on
        if !same(l, r) || (same(*l1, *r1) && same(*l2, *r2) && same(*l3, *r3)) {
            continue;
        }
        // the second derivatives' parts across the curve: its curvature, where the speeds are
        // the same
        let bends = (*l2 - l * l2.dot(l)) - (*r2 - r * r2.dot(r));
        let size = l2.length().max(r2.length());
        joints.push(Joint {
            at,
            even: same(*l1, *r1) && bends.length() <= SAME_DERIVATIVE * size,
        });
    }
    Ok(joints)
}

/// The farthest `offset` (what [`geodesic_offset`] made of `curve` with these arguments) lies
/// from the ends of the geodesics shot at the quarter points of its spans between stations: a second reading between the stations, either side of the middles
/// [`GeodesicOffset::worst`] reads, which a bulge of the fit away from the middles passes.
/// Measured, not proved.
///
/// # Errors
/// As [`geodesic_offset`]'s for one station.
#[allow(clippy::too_many_arguments)]
pub fn geodesic_offset_between(
    k: &Kernel,
    surface: &Surface,
    domain: &Extent2d,
    curve: &Curve,
    offset: &GeodesicOffset,
    distance: f64,
    side: Side,
    tolerance: f64,
) -> Result<f64> {
    let shoot = Shoot::new(k, surface, domain, Some(curve), distance, side, tolerance)?;
    gap_at_quarters(k, &offset.curve, &offset.params, |t| Ok(shoot.end_at(t)?.0))
}

/// The farthest `fit` lies from `truth` at the quarter points of the spans between `params`.
fn gap_at_quarters(
    k: &Kernel,
    fit: &Curve,
    params: &[f64],
    mut truth: impl FnMut(f64) -> Result<Point3>,
) -> Result<f64> {
    let mut worst = 0.0_f64;
    for (a, b) in params.iter().zip(params.iter().skip(1)) {
        for f in [0.25, 0.75] {
            let t = a + f * (b - a);
            worst = worst.max(
                fit.evaluate_point(k, t)
                    .map_err(GeodesicError::Kernel)?
                    .distance(truth(t)?),
            );
        }
    }
    Ok(worst)
}

/// The cubic B-spline through the points `stations(count)` gives at its parameters, measured at
/// the middle of every span against `truth` there, the stations doubled from
/// [`FIRST_STATIONS`] while the worst is past `tolerance` (at most [`MAX_STATIONS`]): the one
/// fit [`geodesic_offset`] and [`geodesic_from`] make.
fn fitted(
    k: &Kernel,
    mut stations: impl FnMut(usize) -> Result<Stations>,
    mut truth: impl FnMut(f64) -> Result<Point3>,
    tolerance: f64,
) -> Result<GeodesicOffset> {
    let mut count = FIRST_STATIONS;
    loop {
        let made = stations(count)?;
        let fit = through(&made, tolerance)?;
        let params = made.params;
        let mut worst = 0.0_f64;
        for (a, b) in params.iter().zip(params.iter().skip(1)) {
            let mid = 0.5 * (a + b);
            worst = worst.max(
                fit.evaluate_point(k, mid)
                    .map_err(GeodesicError::Kernel)?
                    .distance(truth(mid)?),
            );
        }
        if worst <= tolerance || count >= MAX_STATIONS {
            return Ok(GeodesicOffset {
                curve: fit,
                worst,
                stations: params.len(),
                params,
            });
        }
        count = (2 * count - 1).min(MAX_STATIONS);
    }
}

/// The stations from one joint, or end, to the next.
struct Stretch<'a> {
    points: &'a [Point3],
    params: &'a [f64],
    /// The parameter from one station to the next.
    step: f64,
    /// The direction at the first and the last station.
    along: [Vec3; 2],
    /// The speed there, as this stretch's own stations give it.
    speeds: [f64; 2],
}

/// The cubic B-spline through `made`'s points at their parameters; where it has joints, one
/// cubic between each two, all leaving and reaching their ends along the stations' directions
/// there at the speeds [`speed_from`] reads, joined end to end (at an even joint to one cubic with
/// a continuous first derivative, within a thousandth of `tolerance`).
fn through(made: &Stations, tolerance: f64) -> Result<Curve> {
    let cubic = |points: &[Point3], ends: &[Vec3], params: &[f64]| {
        BSplineCurve::create_interpolating_curve_with_params(
            ParamMethod::ChordLength,
            3,
            3,
            points,
            ends,
            None,
            false,
            Some(params),
        )
        .map_err(GeodesicError::Kernel)
    };
    let (params, points) = (&made.params, &made.points);
    if made.joints.is_empty() {
        return Ok(Curve::from(cubic(points, &[], params)?));
    }
    let mut stretches = Vec::new();
    let mut from = 0;
    let last = points.len().saturating_sub(1);
    for to in made.joints.iter().map(|j| j.0).chain([last]) {
        let short = || invalid("a stretch of no stations");
        let points = points.get(from..=to).ok_or_else(short)?;
        let params = params.get(from..=to).ok_or_else(short)?;
        let (Some(&t0), Some(&t1), Some(&ta), Some(&tb)) = (
            params.first(),
            params.get(1),
            made.tangents.get(from),
            made.tangents.get(to),
        ) else {
            return Err(short());
        };
        let step = t1 - t0;
        let start = speed_from(points.iter(), ta, step);
        // read back from the far end, against the direction there
        let end = speed_from(points.iter().rev(), -tb, step);
        stretches.push(Stretch {
            points,
            params,
            step,
            along: [ta, tb],
            speeds: [start, end],
        });
        from = to;
    }
    // at an even joint one speed: each side's by its step, as the noise of a speed read over
    // short steps is the greater
    let mut merged: Vec<Option<f64>> = Vec::new();
    for (w, (_, even)) in stretches.windows(2).zip(&made.joints) {
        merged.push(match w {
            [a, b] if *even => {
                Some((a.step * a.speeds[1] + b.step * b.speeds[0]) / (a.step + b.step))
            }
            _ => None,
        });
    }
    let mut pieces = Vec::new();
    for (i, s) in stretches.iter().enumerate() {
        let before = i
            .checked_sub(1)
            .and_then(|j| merged.get(j).copied().flatten());
        let after = merged.get(i).copied().flatten();
        let ends = [
            s.along[0] * before.unwrap_or(s.speeds[0]),
            s.along[1] * after.unwrap_or(s.speeds[1]),
        ];
        pieces.push(cubic(s.points, &ends, s.params)?);
    }
    let mut fit =
        BSplineCurve::create_by_joining(&mut pieces, None).map_err(GeodesicError::Kernel)?;
    for (i, even) in &made.joints {
        if let (true, Some(&at)) = (*even, params.get(*i)) {
            fit.remove_knot_certified(at, 1, 1e-3 * tolerance)
                .map_err(GeodesicError::Kernel)?;
        }
    }
    Ok(Curve::from(fit))
}

/// The steps [`speed_from`] reads a speed over.
const SPEED_STEPS: usize = 4;

/// The speed along the unit direction `along` at the first of `points`, `step` of parameter
/// apart: the one-sided difference over [`SPEED_STEPS`] of them, off by the fourth power of
/// `step`.
fn speed_from<'a>(points: impl Iterator<Item = &'a Point3>, along: Vec3, step: f64) -> f64 {
    const FACTORS: [f64; SPEED_STEPS + 1] = [-25.0 / 12.0, 4.0, -3.0, 4.0 / 3.0, -0.25];
    let mut first = None;
    let mut speed = 0.0;
    for (p, c) in points.zip(FACTORS) {
        // from the first point: the factors sum to nothing
        let origin = *first.get_or_insert(*p);
        speed += c * (*p - origin).dot(along);
    }
    speed / step
}

/// The end of the geodesic of length `distance` that leaves `curve` at its parameter `t` square
/// to it, to `side`, on `surface` (over its parameter box `domain`), and the curve's unit tangent
/// carried along the geodesic to that end: the point of `curve`'s offset along the surface at
/// `t` ([`geodesic_offset`]) and the offset's own direction there, each to the integration's
/// settling (a tenth of `tolerance`), not through the offset's fit.
///
/// # Errors
/// As [`geodesic_offset`]'s for one station.
#[allow(clippy::too_many_arguments)]
pub fn geodesic_end(
    k: &Kernel,
    surface: &Surface,
    domain: &Extent2d,
    curve: &Curve,
    t: f64,
    distance: f64,
    side: Side,
    tolerance: f64,
) -> Result<(Point3, Vec3)> {
    if !t.is_finite() {
        return Err(invalid("a parameter of the curve finite"));
    }
    Shoot::new(k, surface, domain, Some(curve), distance, side, tolerance)?.end_at(t)
}

/// The geodesic of length `length` that leaves `from` (its foot on `surface` over `domain`)
/// along `direction` (taken into the tangent plane there), as a cubic B-spline on its own arc
/// length from 0, up to where it first meets a side of the parameter box that is not a periodic
/// seam, if it does before `length` (the part on the surface: the curve's interval says how long
/// it is). Stations at even steps of that length, each the end of the geodesic of that length (as
/// [`geodesic_offset`] shoots them, settled to a tenth of `tolerance`), interpolated, the stations
/// doubled until the interpolant is within `tolerance` of the geodesic shot at every span's
/// middle (at most [`MAX_STATIONS`]; [`GeodesicOffset::worst`] says how near). On a plane a
/// straight line; on a cylinder a helix, its rulings and circles included.
///
/// Where it meets the box: the box's sides are among the knot lines a step is cut at, so the
/// geodesic is integrated up to the side and stops there, moving out across it; the length it
/// ran is settled as its end is (the step count doubled until two successive lengths lie within
/// a tenth of `tolerance`), over a length it runs at least half of, whatever `length` is.
///
/// # Errors
/// `InvalidInput` for a length or a tolerance not finite and positive, a point with no foot, a
/// direction with no part along the surface or pointing out of the box from its side, or a
/// surface singular on the way; `NotConverged` where a station or the length does not settle;
/// those of the fit (each [`GeodesicError::Kernel`]); [`Overrun::Leaves`] for a station past the
/// side the geodesic stops at.
pub fn geodesic_from(
    k: &Kernel,
    surface: &Surface,
    domain: &Extent2d,
    from: Point3,
    direction: Vec3,
    length: f64,
    tolerance: f64,
) -> Result<GeodesicOffset> {
    let of = (from, direction, length);
    geodesic_by(k, surface, domain, of, tolerance, Read::Each)
}

/// [`geodesic_from`] with its stations, and the points between them it is measured at, read off
/// one integration of the geodesic at each count of them, where that one integrates to each of
/// them from the start again: as many times fewer steps as there are stations, each point settled
/// by the same rule. The two agree within the settling, not to the last digit, so what is saved
/// with a curve of [`geodesic_from`]'s (a grown face) keeps to that.
///
/// # Errors
/// As [`geodesic_from`]'s.
pub fn geodesic_run(
    k: &Kernel,
    surface: &Surface,
    domain: &Extent2d,
    from: Point3,
    direction: Vec3,
    length: f64,
    tolerance: f64,
) -> Result<GeodesicOffset> {
    let of = (from, direction, length);
    geodesic_by(k, surface, domain, of, tolerance, Read::Together)
}

/// How a geodesic's stations are read: each by its own integration ([`geodesic_from`]), or all
/// off one ([`geodesic_run`]).
#[derive(Clone, Copy, PartialEq, Eq)]
enum Read {
    Each,
    Together,
}

/// [`geodesic_from`] of the start, the direction and the length given, its stations read as
/// `read` says.
fn geodesic_by(
    k: &Kernel,
    surface: &Surface,
    domain: &Extent2d,
    (from, direction, length): (Point3, Vec3, f64),
    tolerance: f64,
    read: Read,
) -> Result<GeodesicOffset> {
    let shoot = Shoot::new(k, surface, domain, None, length, Side::Left, tolerance)?;
    let foot = surface
        .drop_point::<NoObject>(k, from, domain, &DropPointOptions::default())
        .map_err(GeodesicError::Kernel)?;
    if !foot.success {
        return Err(invalid("a geodesic's start with no foot on the surface"));
    }
    let uv = foot.result_uv;
    let d = shoot.derivs(uv, (0.0, 0.0))?;
    let n =
        d.su.cross(d.sv)
            .unitize()
            .map_err(|_| invalid("a surface singular on the offset's way"))?;
    let along = (direction - n * direction.dot(n))
        .unitize()
        .map_err(|_| invalid("a geodesic's direction with no part along the surface"))?;
    let (a, b) = Shoot::parameter_direction(&d, along)?;
    let start = [uv.x, uv.y, a, b];
    // the point the geodesic reaches `s` along, settled; and the length it ran where it
    // stopped at a side of the box. One that stops short of half of `s` at two step counts in
    // turn is given as it is at the second, not settled: its steps are longer than the part it
    // runs is worth, and doubling them need not settle it. (Not where it stops short of
    // `clear`, which it is known to run: its steps are too long to tell.)
    let at = |s: f64, clear: f64| -> Result<(Point3, Option<f64>)> {
        if s <= 0.0 {
            return Ok((d.p, None));
        }
        let mut steps = FIRST_STEPS;
        let (end, _, stopped) = shoot.integrate_over(start, steps, s)?;
        let mut last = (shoot.derivs(end, (0.0, 0.0))?.p, stopped);
        while steps < MAX_STEPS {
            steps *= 2;
            let (end, (a, b), stopped) = shoot.integrate_over(start, steps, s)?;
            let next = (shoot.derivs(end, (-a, -b))?.p, stopped);
            let same_stop = match (next.1, last.1) {
                (None, None) => true,
                (Some(x), Some(y)) => (x - y).abs() <= shoot.settle,
                _ => false,
            };
            if next.0.distance(last.0) <= shoot.settle && same_stop {
                return Ok(next);
            }
            if let (Some(x), Some(y)) = (next.1, last.1) {
                if x.max(y) < 0.5 * s && x.min(y) > clear {
                    return Ok(next);
                }
            }
            last = next;
        }
        Err(GeodesicError::Kernel(SolidError::NotConverged {
            operation: OP,
            iterations: u32::try_from(MAX_STEPS).unwrap_or(u32::MAX),
        }))
    };
    // the length on the surface: all of it, or up to the side it meets. A geodesic stopping
    // short of half its length was integrated in steps longer than the part it ran (the last
    // one cut at the side in a single step): it is run again only twice as far as it got, until
    // it runs at least half the length asked. One that then runs all of that is run on, twice
    // as far at a time, up to `length` or the side; or no farther, where a longer one stops short
    // of what it has run (it drifts out across a side, within the settling so far)
    let mut ask = length;
    let mut clear = 0.0_f64;
    let mut found = None;
    for _ in 0..EXIT_HALVINGS {
        let stopped = at(ask, clear)?.1;
        ask = match stopped {
            Some(ran) if ran <= clear && clear > 0.0 => {
                found = Some((clear, None));
                break;
            }
            Some(ran) if ran > 0.0 && ran < 0.5 * ask => 2.0 * ran,
            None if ask < length => {
                clear = ask;
                (2.0 * ask).min(length)
            }
            _ => {
                found = Some((stopped.unwrap_or(ask), stopped));
                break;
            }
        };
    }
    let Some((run, stopped)) = found else {
        return Err(GeodesicError::Kernel(SolidError::NotConverged {
            operation: OP,
            iterations: u32::try_from(EXIT_HALVINGS).unwrap_or(u32::MAX),
        }));
    };
    // stopped at a side within the settling of its start (a geodesic that ran all its length,
    // however short, did not leave)
    #[allow(clippy::neg_cmp_op_on_partial_ord)] // refuses NaN too
    if !(run > 0.0) || (stopped.is_some() && run <= shoot.settle) {
        return Err(invalid(
            "a geodesic leaving the parameter box at its start: it starts on a side moving out across it",
        ));
    }
    if read == Read::Together {
        // the points at the middles, by their parameters' bits: read with the stations
        let middles: Cell<BTreeMap<u64, Point3>> = Cell::new(BTreeMap::new());
        return fitted(
            k,
            |count| {
                #[allow(clippy::cast_precision_loss)] // at most MAX_STATIONS
                let steps = (count - 1) as f64;
                #[allow(clippy::cast_precision_loss)] // at most MAX_STATIONS
                let params: Vec<f64> = (0..count).map(|i| run * (i as f64 / steps)).collect();
                // each middle and the station after it, as `fitted` reads them
                let at: Vec<f64> = params
                    .iter()
                    .zip(params.iter().skip(1))
                    .flat_map(|(a, b)| [0.5 * (a + b), *b])
                    .collect();
                let mut points = vec![d.p];
                let mut between = BTreeMap::new();
                for (i, (s, p)) in at.iter().zip(shoot.points_along(start, &at)?).enumerate() {
                    if i & 1 == 0 {
                        between.extend([(s.to_bits(), p)]);
                    } else {
                        points.push(p);
                    }
                }
                middles.set(between);
                Ok(Stations {
                    params,
                    points,
                    tangents: Vec::new(),
                    joints: Vec::new(),
                })
            },
            |s| {
                let known = middles.take();
                let p = known.get(&s.to_bits()).copied();
                middles.set(known);
                p.ok_or_else(|| invalid("a middle of a geodesic's stations"))
            },
            tolerance,
        );
    }
    // a station short of the side by no more than the settling is on the geodesic to it
    let on = |s: f64| -> Result<Point3> {
        let (p, stopped) = at(s, s)?;
        if stopped.is_some_and(|ran| s - ran > shoot.settle) {
            return Err(leaves());
        }
        Ok(p)
    };
    fitted(
        k,
        |count| {
            #[allow(clippy::cast_precision_loss)] // at most MAX_STATIONS
            let steps = (count - 1) as f64;
            #[allow(clippy::cast_precision_loss)] // at most MAX_STATIONS
            let params: Vec<f64> = (0..count).map(|i| run * (i as f64 / steps)).collect();
            let mut points = Vec::new();
            for &s in &params {
                points.push(on(s)?);
            }
            Ok(Stations {
                params,
                points,
                tangents: Vec::new(),
                joints: Vec::new(),
            })
        },
        &on,
        tolerance,
    )
}

/// The geodesic circle's arc of radius `radius` about `center` (its foot on `surface` over
/// `domain`): every point the end of the geodesic of that length leaving the centre, its
/// direction turning in the tangent plane there from `from` to `to` (each taken into the plane)
/// the short way round, as a cubic B-spline on the angle turned from 0. The points of a face a
/// given distance along it from a corner, as an inset's boundary rounds a corner the face turns
/// in at. On a plane the circle's arc; on a cylinder or a cone the arc of the unrolled circle.
///
/// Stations at even steps of the angle, each geodesic's end settled to a tenth of `tolerance`
/// as [`geodesic_offset`] settles its own, interpolated, the stations doubled until the fit is
/// within `tolerance` of the geodesic shot at every span's middle (at most [`MAX_STATIONS`];
/// [`GeodesicOffset::worst`] says how near).
///
/// A cylinder's arc is built on its continued support, including portions outside the face's
/// box: a caller trimming a corner arc to the face needs those portions to find its crossings.
/// A cylinder has no pole or apex, and a radius bounds every shot's change in height; a full
/// turn with that much more height at each end contains every shot.
///
/// # Errors
/// `InvalidInput` for a radius or a tolerance not finite and positive, a centre with no foot,
/// a direction with no part along the surface, directions the same or opposite (no short way
/// round), a surface singular on the way, or a geodesic leaving the surface's parameter box;
/// `NotConverged` where an end does not settle; those of the fit.
#[allow(clippy::too_many_arguments)]
pub fn geodesic_arc(
    k: &Kernel,
    surface: &Surface,
    domain: &Extent2d,
    center: Point3,
    from: Vec3,
    to: Vec3,
    radius: f64,
    tolerance: f64,
) -> Result<GeodesicOffset> {
    let support = cylinder_arc_support(k, surface, radius)?;
    let (surface, domain) = support
        .as_ref()
        .map_or((surface, domain), |(surface, domain)| (surface, domain));
    let shoot = Shoot::new(k, surface, domain, None, radius, Side::Left, tolerance)?;
    let foot = surface
        .drop_point::<NoObject>(k, center, domain, &DropPointOptions::default())
        .map_err(GeodesicError::Kernel)?;
    if !foot.success {
        return Err(invalid("an arc's centre with no foot on the surface"));
    }
    let uv = foot.result_uv;
    let d = shoot.derivs(uv, (0.0, 0.0))?;
    let n =
        d.su.cross(d.sv)
            .unitize()
            .map_err(|_| invalid("a surface singular on the offset's way"))?;
    let flat = |v: Vec3| {
        (v - n * v.dot(n))
            .unitize()
            .map_err(|_| invalid("an arc's direction with no part along the surface"))
    };
    let (a, b) = (flat(from)?, flat(to)?);
    let turn = det::acos(a.dot(b).clamp(-1.0, 1.0));
    // the direction square to `a` in the tangent plane toward `b`
    let toward = (b - a * a.dot(b))
        .unitize()
        .map_err(|_| invalid("an arc's directions the same or opposite: no short way round"))?;
    #[allow(clippy::neg_cmp_op_on_partial_ord)] // refuses NaN too
    if !(turn > 0.0 && turn < std::f64::consts::PI) {
        return Err(invalid(
            "an arc's directions the same or opposite: no short way round",
        ));
    }
    let end = |angle: f64| -> Result<Point3> {
        let w = a * det::cos(angle) + toward * det::sin(angle);
        let (du, dv) = Shoot::parameter_direction(&d, w)?;
        let start = [uv.x, uv.y, du, dv];
        let mut steps = FIRST_STEPS;
        let mut last = shoot
            .derivs(shoot.integrate(start, steps)?.0, (0.0, 0.0))?
            .p;
        while steps < MAX_STEPS {
            steps *= 2;
            let (at, (du, dv)) = shoot.integrate(start, steps)?;
            let next = shoot.derivs(at, (-du, -dv))?.p;
            if next.distance(last) <= shoot.settle {
                return Ok(next);
            }
            last = next;
        }
        Err(GeodesicError::Kernel(SolidError::NotConverged {
            operation: OP,
            iterations: u32::try_from(MAX_STEPS).unwrap_or(u32::MAX),
        }))
    };
    fitted(
        k,
        |count| {
            #[allow(clippy::cast_precision_loss)] // at most MAX_STATIONS
            let steps = (count - 1) as f64;
            #[allow(clippy::cast_precision_loss)] // at most MAX_STATIONS
            let params: Vec<f64> = (0..count).map(|i| turn * (i as f64 / steps)).collect();
            let mut points = Vec::new();
            for &t in &params {
                points.push(end(t)?);
            }
            Ok(Stations {
                params,
                points,
                tangents: Vec::new(),
                joints: Vec::new(),
            })
        },
        &end,
        tolerance,
    )
}

/// A cylinder's exact support for a corner arc, before the caller clips it to its face.
/// Other kinds keep their original support: their continuation can meet a pole or apex.
fn cylinder_arc_support(
    k: &Kernel,
    surface: &Surface,
    radius: f64,
) -> Result<Option<(Surface, Extent2d)>> {
    let SurfaceKind::Cone(cylinder) = surface.kind() else {
        return Ok(None);
    };
    // `is_cylinder` also accepts a small nonzero semi-angle. The continuation here requires
    // an actual cylinder: its radius is constant and its support has no apex.
    if cylinder.semi_angle_deg() != 0.0 {
        return Ok(None);
    }
    if !(radius.is_finite() && radius > 0.0) {
        return Err(invalid("a distance finite and positive"));
    }
    // A label whose form does not prove the cylinder is not this exact class. Its arc still
    // uses the original surface, as for an unlabelled spline; only a stop aborts classification.
    match AnalyticSupport::check(k, surface) {
        Ok(_) => {}
        Err(e) if e.is_cancelled() => return Err(GeodesicError::Kernel(e)),
        Err(_) => return Ok(None),
    }
    let step = surface
        .step_uv_domain_with_nurb(k)
        .map_err(GeodesicError::Kernel)?;
    let (lo, hi) = (step.min().y - radius, step.max().y + radius);
    if !(lo.is_finite() && hi.is_finite()) {
        return Ok(None);
    }
    let mut cylinder = cylinder.as_ref().clone();
    cylinder
        .adjust_step_uv_domain(k, &Extent2d::from_bounds(0.0, lo, 360.0, hi))
        .map_err(GeodesicError::Kernel)?;
    let surface = Surface::from(cylinder);
    AnalyticSupport::check(k, &surface).map_err(GeodesicError::Kernel)?;
    let domain = surface
        .natural_uv_domain_with_nurb(k)
        .map_err(GeodesicError::Kernel)?;
    Ok(Some((surface, domain)))
}

/// The most whole periods a periodic parameter's way may lie from a knot (2^20): past it a
/// knot's copy `kn + m * period` is no longer resolved well (and at 2^53 periods `m + 1` is `m`),
/// so the lookup refuses the way rather than cut on the wrong copy.
const MAX_TURNS: f64 = 1_048_576.0;

/// The copies of one knot looked at from `x0` on, the one at or behind `x0` included: the first
/// past the sliver at `x0` is the knot's first crossing.
const KNOT_COPIES: u32 = 4;

/// The fraction of the way from `x0` to `x1` (up to `reach` times the way, past a sliver at
/// `x0`) where the first of `knots` lies, and its value there: on a periodic parameter
/// (`period` more than 0) the knots' copies a whole period on count too, each knot's copies
/// taken from `x0` on in the direction of travel.
///
/// # Errors
/// `InvalidInput` on a periodic parameter whose way lies more than [`MAX_TURNS`] periods from a
/// knot (a geodesic winding that often round the surface).
fn knot_on_way(
    x0: f64,
    x1: f64,
    reach: f64,
    knots: &[f64],
    period: f64,
) -> Result<Option<(f64, f64)>> {
    let dx = x1 - x0;
    if dx == 0.0 || !dx.is_finite() {
        return Ok(None);
    }
    let far = x0 + reach * dx;
    let mut best: Option<(f64, f64)> = None;
    let mut take = |at: f64| {
        let f = (at - x0) / dx;
        if f > CUT_MARGIN && f <= reach && best.is_none_or(|(b, _)| f < b) {
            best = Some((f, at));
        }
        f > CUT_MARGIN
    };
    for &kn in knots {
        if period > 0.0 {
            let (from, to) = ((x0 - kn) / period, (far - kn) / period);
            #[allow(clippy::neg_cmp_op_on_partial_ord)] // refuses NaN too
            if !(from.abs() <= MAX_TURNS && to.abs() <= MAX_TURNS) {
                return Err(invalid(
                    "a geodesic winding more than 2^20 times round a periodic surface: the distance is too long for the surface's period",
                ));
            }
            // the copy at or behind x0, then on toward x1
            let (start, step) = if dx > 0.0 {
                (from.floor(), 1.0)
            } else {
                (from.ceil(), -1.0)
            };
            for i in 0..KNOT_COPIES {
                if take(kn + (start + step * f64::from(i)) * period) {
                    break;
                }
            }
        } else {
            take(kn);
        }
    }
    Ok(best)
}

/// The knot of `knots` that `at` is a copy of, whole periods away on a periodic parameter
/// (`period` more than 0): where the surface is read for `at`. Taken back into the box by
/// subtracting the periods instead, it can come out a rounding short of the knot, on the span
/// behind it.
fn base_knot(at: f64, knots: &[f64], period: f64) -> f64 {
    if period > 0.0 && !knots.contains(&at) {
        for &kn in knots {
            let turns = ((at - kn) / period).round();
            if kn + turns * period == at {
                return kn;
            }
        }
    }
    at
}

/// The knot of `knots` (or a copy of it, a whole number of `period`s on) that `x` lies on, within
/// [`CUT_MARGIN`] of the step whose first-order `way` it is: too near for the step to be cut there
/// ([`knot_on_way`]). `None` where there is none, and for no way.
fn knot_at(x: f64, way: f64, knots: &[f64], period: f64) -> Option<f64> {
    if knots.contains(&x) {
        return Some(x);
    }
    let near = CUT_MARGIN * way.abs();
    knots.iter().copied().find(|&kn| {
        let turns = if period > 0.0 {
            ((x - kn) / period).round()
        } else {
            0.0
        };
        (kn + turns * period - x).abs() <= near
    })
}

/// One offset's geodesics: what each shot needs.
struct Shoot<'a> {
    k: &'a Kernel,
    surface: &'a Surface,
    domain: &'a Extent2d,
    /// The surface's period along u and v over `domain` (0: not periodic).
    periods: (f64, f64),
    /// The surface's distinct knots along u and v, its ends included.
    knots: (Vec<f64>, Vec<f64>),
    /// The curve the geodesics leave (none for one geodesic from a point: [`geodesic_from`]).
    curve: Option<&'a Curve>,
    distance: f64,
    side: Side,
    /// How close two successive end points must lie for the integration to have settled.
    settle: f64,
}

/// The surface's derivatives to second order at a point.
struct Derivs {
    p: Point3,
    su: Vec3,
    sv: Vec3,
    suu: Vec3,
    suv: Vec3,
    svv: Vec3,
}

impl<'a> Shoot<'a> {
    /// The geodesics of `curve`'s offset by `distance` to `side` along `surface` over `domain`,
    /// each settled to a tenth of `tolerance`.
    fn new(
        k: &'a Kernel,
        surface: &'a Surface,
        domain: &'a Extent2d,
        curve: Option<&'a Curve>,
        distance: f64,
        side: Side,
        tolerance: f64,
    ) -> Result<Self> {
        if !(distance.is_finite() && distance > 0.0) {
            return Err(invalid("a distance finite and positive"));
        }
        if !(tolerance.is_finite() && tolerance > 0.0) {
            return Err(invalid("a tolerance finite and positive"));
        }
        let period = |along: SurfParamType| -> Result<f64> {
            let side = if along == SurfParamType::U {
                domain.u_interval()
            } else {
                domain.v_interval()
            };
            Ok(
                if surface
                    .is_periodic(k, domain, along)
                    .map_err(GeodesicError::Kernel)?
                {
                    side.length()
                } else {
                    0.0
                },
            )
        };
        // the knot lines (a surface with none to read is integrated without cuts), and, for a
        // geodesic that stops at the box ([`Shoot::stops_at_sides`]), the box's sides where the
        // surface does not run on across them: it is cut there and stops
        // (`Shoot::integrate_over`)
        let periods = (period(SurfParamType::U)?, period(SurfParamType::V)?);
        let knots = |along: SurfParamType, period: f64| -> Vec<f64> {
            let mut knots = surface
                .knots_with_nurb(k, along, None)
                .map(|(knots, _)| knots)
                .unwrap_or_default();
            if curve.is_none() && period == 0.0 {
                let side = if along == SurfParamType::U {
                    domain.u_interval()
                } else {
                    domain.v_interval()
                };
                for end in [side.min(), side.max()] {
                    if !knots.contains(&end) {
                        knots.push(end);
                    }
                }
            }
            knots
        };
        let shoot = Shoot {
            k,
            surface,
            domain,
            periods,
            knots: (
                knots(SurfParamType::U, periods.0),
                knots(SurfParamType::V, periods.1),
            ),
            curve,
            distance,
            side,
            settle: tolerance * 0.1,
        };
        Ok(shoot)
    }
}

impl Shoot<'_> {
    /// `uv` taken into the parameter box: across a periodic surface's seam by whole periods
    /// wherever it runs over one, however little (left past the box it would be read on the seam
    /// itself, so far off as it lies past it, at every step count); `None` where it lies outside
    /// the box across a side that is not a seam, by more than `EFF_ZERO_DEG` (nearer, the surface
    /// is read on the side).
    fn inside(&self, uv: Point2) -> Option<Point2> {
        let within = |x: f64, side: Extent1d, period: f64| {
            if period > 0.0 {
                let (lo, hi) = (side.min(), side.max());
                if lo <= x && x <= hi {
                    return Some(x);
                }
                let turned = x - ((x - lo) / period).floor() * period;
                return (turned <= hi + EFF_ZERO_DEG).then(|| turned.max(lo).min(hi));
            }
            side.contains_value(x, EFF_ZERO_DEG).then_some(x)
        };
        Some(Point2::new(
            within(uv.x, self.domain.u_interval(), self.periods.0)?,
            within(uv.y, self.domain.v_interval(), self.periods.1)?,
        ))
    }

    /// Whether the geodesics stop where they leave the box, across a side that is not a
    /// periodic seam: one geodesic from a point does ([`geodesic_from`]: the part on the
    /// surface); an offset's may not leave it ([`geodesic_offset`]: refused).
    fn stops_at_sides(&self) -> bool {
        self.curve.is_none()
    }

    /// One step's poll of the caller's cancellation (the analytic evaluations a step makes
    /// take no kernel). A geodesic from a point spends the caller's fuel too, a poll a step; an
    /// offset's geodesics leave the fuel to the offset's callers, who account for it.
    fn poll(&self) -> Result<()> {
        let polled = if self.stops_at_sides() {
            self.k.check_cancelled(OP)
        } else {
            self.k.check_real_cancelled(OP)
        };
        polled.map_err(GeodesicError::Kernel)
    }

    /// Whether state `s`, `left` short of its geodesic's end, leaves the box here: it lies on
    /// (or past) a side that is not a periodic seam (a step was cut there, its parameter put
    /// on the side), moving out across it fast enough to pass the side by more than the
    /// settling over the length left. (A state moving out slower than that runs along the side
    /// to the integration's resolution, as a ruling or a circle on a box's side does, its rate
    /// across the side a rounding off zero: it is not stopped, and its steps hold it on the
    /// side, [`Shoot::held`].) The distance from a side of
    /// constant u grows at `|du/ds| |S_u x S_v| / |S_v|` (the parallelogram's height over the
    /// side), and from one of constant v at `|dv/ds| |S_u x S_v| / |S_u|`.
    fn leaving(&self, s: [f64; 4], left: f64) -> Result<bool> {
        let [u, v, a, b] = s;
        let [across_u, across_v] = self.sides_out(s);
        if across_u.is_none() && across_v.is_none() {
            return Ok(false);
        }
        // past the box's own tolerance: already off the surface
        let Some(at) = self.inside(Point2::new(u, v)) else {
            return Ok(true);
        };
        let d = self.derivs(at, (a, b))?;
        let area = d.su.cross(d.sv).length();
        let height =
            |rate: Option<f64>, along: Vec3| rate.map_or(0.0, |r| r * area / along.length());
        let speed = height(across_u, d.sv).max(height(across_v, d.su));
        // NaN (a side of no length) counts as leaving
        #[allow(clippy::neg_cmp_op_on_partial_ord)]
        Ok(!(speed * left <= self.settle))
    }

    /// For u and for v, the rate across a side of the box that state `s` lies on (or past),
    /// moving out across it, where the side is not a periodic seam.
    fn sides_out(&self, s: [f64; 4]) -> [Option<f64>; 2] {
        let [u, v, a, b] = s;
        let out = |x: f64, rate: f64, side: Extent1d, period: f64| {
            (period == 0.0 && ((x <= side.min() && rate < 0.0) || (x >= side.max() && rate > 0.0)))
                .then_some(rate.abs())
        };
        [
            out(u, a, self.domain.u_interval(), self.periods.0),
            out(v, b, self.domain.v_interval(), self.periods.1),
        ]
    }

    /// The parameters a step from state `s` holds where they are: for a geodesic from a point
    /// ([`Shoot::stops_at_sides`]) that [`Shoot::leaving`] did not stop, the parameter across
    /// each side it lies on moving out (slower than that rule stops it, so it runs along the
    /// side: its drift out over the length left is within the settling). Its stages stay on the
    /// side rather than drift past the box's tolerance and be refused. An offset's geodesics
    /// hold none (main's march).
    fn held(&self, s: [f64; 4]) -> [Option<f64>; 2] {
        if !self.stops_at_sides() {
            return [None, None];
        }
        let [across_u, across_v] = self.sides_out(s);
        [across_u.map(|_| s[0]), across_v.map(|_| s[1])]
    }

    /// The derivatives at `uv`, read on the spans a line moving along `(a, b)` runs into (at
    /// a knot a surface's derivatives differ from one span to the next, as a rational
    /// circle's quarters do).
    fn derivs(&self, uv: Point2, (a, b): (f64, f64)) -> Result<Derivs> {
        // On a periodic surface's seam, moving out of the box: read the spans across the seam
        // (past the box's end there is no span to read).
        let across = |x: f64, d: f64, lo: f64, hi: f64, period: f64| {
            if period > 0.0 && d < 0.0 && x <= lo {
                x + period
            } else if period > 0.0 && d > 0.0 && x >= hi {
                x - period
            } else {
                x
            }
        };
        let (ui, vi) = (self.domain.u_interval(), self.domain.v_interval());
        let uv = Point2::new(
            across(uv.x, a, ui.min(), ui.max(), self.periods.0),
            across(uv.y, b, vi.min(), vi.max(), self.periods.1),
        );
        let side = |d: f64| {
            if d < 0.0 {
                crate::nurbs::knots::Side::Right
            } else {
                crate::nurbs::knots::Side::Left
            }
        };
        let d = self
            .surface
            .evaluate(
                self.k,
                uv,
                2,
                2,
                EvaluateFlags {
                    u_side: side(a),
                    v_side: side(b),
                    non_zero_tangents: false,
                    ..EvaluateFlags::default()
                },
            )
            .map_err(GeodesicError::Kernel)?;
        let at = |i: usize, j: usize| -> Result<Vec3> {
            d.get(i)
                .and_then(|r| r.get(j))
                .copied()
                .ok_or_else(|| invalid("a surface's derivatives"))
        };
        Ok(Derivs {
            p: at(0, 0)?,
            su: at(1, 0)?,
            sv: at(0, 1)?,
            suu: at(2, 0)?,
            suv: at(1, 1)?,
            svv: at(0, 2)?,
        })
    }

    /// The parameter direction `(a, b)` with `S_u a + S_v b = w`, by its normal equations.
    fn parameter_direction(d: &Derivs, w: Vec3) -> Result<(f64, f64)> {
        let (e, f, g) = (d.su.dot(d.su), d.su.dot(d.sv), d.sv.dot(d.sv));
        let det = e * g - f * f;
        #[allow(clippy::neg_cmp_op_on_partial_ord)] // refuses NaN too
        if !(det > 0.0) {
            return Err(invalid("a surface singular on the offset's way"));
        }
        let (wu, wv) = (w.dot(d.su), w.dot(d.sv));
        Ok(((g * wu - f * wv) / det, (e * wv - f * wu) / det))
    }

    /// The geodesic equation's right-hand side at state `(u, v, a, b)`: `(a, b, a', b')`, for a
    /// step of length `h` from state `from`; `None` where the state lies outside the box. A step
    /// lives in one span (it is cut at knot lines): a stage rounded past a knot line from `from` is
    /// read on the line, on `from`'s side; and the step's first stage, where it starts on a knot
    /// line or a rounding short of one (a foot dropped there, a seam met again a turn later), on
    /// the line, on the side it runs into. Read on the span behind, that one stage would leave the
    /// rule first order there, and the steps' doubling would not settle.
    fn rate(&self, s: [f64; 4], from: [f64; 4], h: f64) -> Result<Option<[f64; 4]>> {
        let [u, v, a, b] = s;
        let read = |x: f64, x0: f64, velocity: f64, knots: &[f64], period: f64| -> Result<_> {
            if x == x0 {
                let at = knot_at(x, velocity * h, knots, period).unwrap_or(x);
                return Ok((at, velocity));
            }
            Ok(
                knot_on_way(x0, x, 1.0, knots, period)?.map_or((x, velocity), |(_, at)| {
                    (base_knot(at, knots, period), x0 - x)
                }),
            )
        };
        let (ue, ua) = read(u, from[0], a, &self.knots.0, self.periods.0)?;
        let (ve, vb) = read(v, from[1], b, &self.knots.1, self.periods.1)?;
        let Some(at) = self.inside(Point2::new(ue, ve)) else {
            return Ok(None);
        };
        let d = self.derivs(at, (ua, vb))?;
        let q = d.suu * (a * a) + d.suv * (2.0 * a * b) + d.svv * (b * b);
        // [E F; F G] (a', b') = -(S_u . Q, S_v . Q)
        let (e, f, g) = (d.su.dot(d.su), d.su.dot(d.sv), d.sv.dot(d.sv));
        let det = e * g - f * f;
        #[allow(clippy::neg_cmp_op_on_partial_ord)] // refuses NaN too
        if !(det > 0.0) {
            return Err(invalid("a surface singular on the offset's way"));
        }
        let (ru, rv) = (-d.su.dot(q), -d.sv.dot(q));
        Ok(Some([
            a,
            b,
            (g * ru - f * rv) / det,
            (e * rv - f * ru) / det,
        ]))
    }

    /// The end of the geodesic of length `distance` from state `start` in `steps` equal steps of
    /// the classical Runge-Kutta rule, and its parameter direction there; refused where it
    /// leaves the box.
    fn integrate(&self, start: [f64; 4], steps: usize) -> Result<(Point2, (f64, f64))> {
        let (end, along, stopped) = self.integrate_over(start, steps, self.distance)?;
        if stopped.is_some() {
            return Err(leaves());
        }
        Ok((end, along))
    }

    /// [`Shoot::integrate`] for a geodesic of length `distance`, stopped where it leaves the box
    /// across a side that is not a periodic seam: its end there, its direction, and the length
    /// it ran where it stopped there (`None` where it ran all of `distance`). The length run is
    /// added up step by step, not read as `distance` less what is left: a short run of a long
    /// length would round away.
    fn integrate_over(
        &self,
        start: [f64; 4],
        steps: usize,
        distance: f64,
    ) -> Result<(Point2, (f64, f64), Option<f64>)> {
        let (reached, stopped) = self.march(start, steps, &[distance])?;
        if let Some((s, ran)) = stopped {
            return self.stopped(s, ran);
        }
        let Some(&[u, v, a, b]) = reached.last() else {
            return Err(invalid("a geodesic of no length"));
        };
        Ok((
            self.inside(Point2::new(u, v)).ok_or_else(leaves)?,
            (a, b),
            None,
        ))
    }

    /// The states of the geodesic from state `start` at the lengths `at` along it (more than 0,
    /// increasing), by one integration of `steps` equal steps from each to the next; and, where
    /// it stops at a side of the box before the last ([`Shoot::integrate_over`]), its state there
    /// and the length it ran, the states then those of the lengths reached before it.
    #[allow(clippy::type_complexity)] // a state and a length
    fn march(
        &self,
        start: [f64; 4],
        steps: usize,
        at: &[f64],
    ) -> Result<(Vec<[f64; 4]>, Option<([f64; 4], f64)>)> {
        let add = |s: [f64; 4], r: [f64; 4], f: f64| {
            let mut out = s;
            for (x, r) in out.iter_mut().zip(r) {
                *x += r * f;
            }
            out
        };
        // the state with the parameters `hold` names put back where they are held
        let pin = |mut s: [f64; 4], hold: [Option<f64>; 2]| {
            for (x, at) in s.iter_mut().zip(hold) {
                if let Some(at) = at {
                    *x = at;
                }
            }
            s
        };
        // one step, its stages and end holding the parameters [`Shoot::held`] names; `None`
        // where a stage lies outside the box
        let step = |s: [f64; 4], h: f64| -> Result<Option<[f64; 4]>> {
            let hold = self.held(s);
            let Some(k1) = self.rate(s, s, h)? else {
                return Ok(None);
            };
            let Some(k2) = self.rate(pin(add(s, k1, 0.5 * h), hold), s, h)? else {
                return Ok(None);
            };
            let Some(k3) = self.rate(pin(add(s, k2, 0.5 * h), hold), s, h)? else {
                return Ok(None);
            };
            let Some(k4) = self.rate(pin(add(s, k3, h), hold), s, h)? else {
                return Ok(None);
            };
            let mut next = s;
            for (((x, a), (b, c)), d) in next.iter_mut().zip(k1).zip(k2.into_iter().zip(k3)).zip(k4)
            {
                *x += h / 6.0 * (a + 2.0 * b + 2.0 * c + d);
            }
            Ok(Some(pin(next, hold)))
        };
        // A step across a knot line (where the surface's second derivatives jump, as at a
        // rational circle's quarters and a periodic surface's seam) is cut there and the state
        // put on the line itself, so every step reads the derivatives of one span only: the
        // rule's order holds only where the geodesic equation is smooth over the step. A knot
        // just past a step's end (up to half a step on) is reached in one longer step, so no
        // step ends a rounding's width short of a knot and reads the span behind it.
        let whole = at.last().copied().unwrap_or(0.0);
        let mut s = start;
        let mut ran = 0.0;
        let mut from = 0.0;
        let mut reached = Vec::new();
        let most = steps.saturating_mul(MAX_CUTS);
        for &to in at {
            #[allow(clippy::cast_precision_loss)] // at most MAX_STEPS
            let h = (to - from) / steps as f64;
            // short of `to`, and of the geodesic's end past it
            let mut left = to - from;
            let beyond = whole - to;
            for _ in 0..most {
                #[allow(clippy::neg_cmp_op_on_partial_ord)] // stops on NaN too
                if !(left > CUT_MARGIN * h) {
                    break;
                }
                self.poll()?;
                // on a side of the box, moving out: a geodesic from a point leaves the surface here
                // (moving out slower, its step holds it on the side: [`Shoot::held`])
                if self.stops_at_sides() && self.leaving(s, left + beyond)? {
                    return Ok((reached, Some((s, ran))));
                }
                let hh = h.min(left);
                // a step one of whose stages runs out of the box: an offset's geodesic leaves the
                // surface (refused); one from a point is cut where the state's own direction meets
                // the box's side (a knot line), or a knot before it
                let (next, out) = match step(s, hh)? {
                    Some(next) => (next, false),
                    None if !self.stops_at_sides() => return Err(leaves()),
                    None => {
                        let [u, v, a, b] = s;
                        (pin([u + hh * a, v + hh * b, a, b], self.held(s)), true)
                    }
                };
                let mut knot = self.first_knot(s, next, (left / hh).min(1.5))?;
                if out {
                    // the side the step runs out across, where it comes before the first knot: one
                    // nearer than the knots' margin (a sliver of a long step) is still cut at, as
                    // only a state on the side moving out ends the geodesic
                    if let Some(side) = self.side_on_way(s, next) {
                        if knot.is_none_or(|(f, _, _)| side.0 < f) {
                            knot = Some(side);
                        }
                    }
                }
                if let Some((f, axis, at)) = knot {
                    // where the step meets the knot: Newton's rule on the parameter along the
                    // geodesic, its rate the state's own (du/ds, dv/ds)
                    let mut cut = (f * hh).min(left);
                    let mut part = step(s, cut)?.ok_or_else(leaves)?;
                    for _ in 0..NEWTON_CUTS {
                        let (Some(x), Some(rate)) = (part.get(axis), part.get(axis + 2)) else {
                            break;
                        };
                        let fix = (at - x) / rate;
                        if !fix.is_finite() || fix == 0.0 {
                            break;
                        }
                        cut = (cut + fix).max(0.0).min(left);
                        part = step(s, cut)?.ok_or_else(leaves)?;
                    }
                    s = part;
                    if let Some(x) = s.get_mut(axis) {
                        *x = at;
                    }
                    left -= cut;
                    ran += cut;
                } else if out {
                    return Err(leaves());
                } else {
                    s = next;
                    left -= hh;
                    ran += hh;
                }
            }
            if left > CUT_MARGIN * h {
                if self.stops_at_sides() && self.leaving(s, left + beyond)? {
                    return Ok((reached, Some((s, ran))));
                }
                s = step(s, left)?.ok_or_else(leaves)?;
                ran += left;
            }
            reached.push(s);
            from = to;
        }
        Ok((reached, None))
    }

    /// The points of the geodesic from state `start` at the lengths `at` along it (more than 0,
    /// increasing), off one integration of it ([`Shoot::march`]): its steps doubled until every
    /// point lies within the settling of the one before, and the length it ran too where it stops
    /// at a side of the box, as one point is settled ([`Shoot::end_at`]). A length past that side
    /// by no more than the settling is the point on the side; one farther past it is refused.
    fn points_along(&self, start: [f64; 4], at: &[f64]) -> Result<Vec<Point3>> {
        let point = |[u, v, a, b]: [f64; 4]| -> Result<Point3> {
            let on = self.inside(Point2::new(u, v)).ok_or_else(leaves)?;
            // read on the spans the geodesic arrives from
            Ok(self.derivs(on, (-a, -b))?.p)
        };
        let read = |steps: usize| -> Result<(Vec<Point3>, Option<f64>)> {
            let (reached, stopped) = self.march(start, steps, at)?;
            let mut points = reached
                .into_iter()
                .map(&point)
                .collect::<Result<Vec<Point3>>>()?;
            if let Some((s, _)) = stopped {
                points.resize(at.len(), point(s)?);
            }
            Ok((points, stopped.map(|(_, ran)| ran)))
        };
        let mut steps = 1;
        let mut last = read(steps)?;
        while steps.saturating_mul(at.len()) < MOST_ALONG {
            steps *= 2;
            let next = read(steps)?;
            let same_stop = match (next.1, last.1) {
                (None, None) => true,
                (Some(x), Some(y)) => (x - y).abs() <= self.settle,
                _ => false,
            };
            let mut pairs = next.0.iter().zip(&last.0);
            if same_stop && pairs.all(|(p, q)| p.distance(*q) <= self.settle) {
                let past = |ran: f64| at.iter().any(|s| s - ran > self.settle);
                if next.1.is_some_and(past) {
                    return Err(leaves());
                }
                return Ok(next.0);
            }
            last = next;
        }
        Err(GeodesicError::Kernel(SolidError::NotConverged {
            operation: OP,
            iterations: u32::try_from(MOST_ALONG).unwrap_or(u32::MAX),
        }))
    }

    /// [`Shoot::integrate_over`]'s result for a geodesic stopped at state `s` on a side of the
    /// box, having run `ran`.
    fn stopped(&self, s: [f64; 4], ran: f64) -> Result<(Point2, (f64, f64), Option<f64>)> {
        let [u, v, a, b] = s;
        let end = self.inside(Point2::new(u, v)).ok_or_else(leaves)?;
        Ok((end, (a, b), Some(ran)))
    }

    /// The fraction of the way from state `s` to state `next` (by the parameters, linearly, at
    /// most the whole way, more than 0) where it first meets a side of the box that is not a
    /// periodic seam, moving out across it, with the side's parameter (0: u, 1: v) and value:
    /// the side a step whose stage ran out of the box crosses, however near `s` (the knots'
    /// [`CUT_MARGIN`] not applied).
    fn side_on_way(&self, s: [f64; 4], next: [f64; 4]) -> Option<(f64, usize, f64)> {
        let [u0, v0, _, _] = s;
        let [u1, v1, _, _] = next;
        let side = |x0: f64, x1: f64, ivl: Extent1d, period: f64| -> Option<(f64, f64)> {
            let dx = x1 - x0;
            if period > 0.0 || dx == 0.0 || !dx.is_finite() {
                return None;
            }
            let at = if dx > 0.0 { ivl.max() } else { ivl.min() };
            let f = (at - x0) / dx;
            (f > 0.0 && f <= 1.0).then_some((f, at))
        };
        let u = side(u0, u1, self.domain.u_interval(), self.periods.0).map(|(f, at)| (f, 0, at));
        let v = side(v0, v1, self.domain.v_interval(), self.periods.1).map(|(f, at)| (f, 1, at));
        match (u, v) {
            (Some(a), Some(b)) => Some(if b.0 < a.0 { b } else { a }),
            (a, b) => a.or(b),
        }
    }

    /// The fraction of the way from state `s` to state `next` (by the parameters, linearly, up
    /// to `reach` times the way) where the first knot line after `s` lies, if any, with its
    /// parameter (0: u, 1: v) and its value on the way (a periodic surface's knot a whole
    /// period on as needed); refused as [`knot_on_way`] refuses.
    fn first_knot(
        &self,
        s: [f64; 4],
        next: [f64; 4],
        reach: f64,
    ) -> Result<Option<(f64, usize, f64)>> {
        let [u0, v0, _, _] = s;
        let [u1, v1, _, _] = next;
        let u =
            knot_on_way(u0, u1, reach, &self.knots.0, self.periods.0)?.map(|(f, at)| (f, 0, at));
        let v =
            knot_on_way(v0, v1, reach, &self.knots.1, self.periods.1)?.map(|(f, at)| (f, 1, at));
        Ok(match (u, v) {
            (Some(a), Some(b)) => Some(if b.0 < a.0 { b } else { a }),
            (a, b) => a.or(b),
        })
    }

    /// The end of the geodesic of length `distance` leaving the curve at its parameter `t`,
    /// square to it, to the side asked, and the curve's unit tangent in the surface carried
    /// along the geodesic to that end (the offset's own direction there, in the tangent plane at
    /// the end). The tangent leaves as `w x n` to the left (`-(w x n)` to the right) of the
    /// geodesic's direction `w`; carried along a geodesic it keeps that angle to the geodesic's
    /// direction, so at the end it is the same expression in the end's `w` and `n`.
    fn end_at(&self, t: f64) -> Result<(Point3, Vec3)> {
        let k = self.k;
        let curve = self.curve.ok_or_else(|| invalid("a station of no curve"))?;
        let c = curve
            .evaluate(k, t, 1, false, true)
            .map_err(GeodesicError::Kernel)?;
        let (Some(&p), Some(&tangent)) = (c.first(), c.get(1)) else {
            return Err(invalid("a curve's derivatives"));
        };
        let foot = self
            .surface
            .drop_point::<NoObject>(k, p, self.domain, &DropPointOptions::default())
            .map_err(GeodesicError::Kernel)?;
        if !foot.success {
            return Err(invalid(
                "a station of the curve with no foot on the surface",
            ));
        }
        let uv = foot.result_uv;
        let d = self.derivs(uv, (0.0, 0.0))?;
        let n =
            d.su.cross(d.sv)
                .unitize()
                .map_err(|_| invalid("a surface singular on the offset's way"))?;
        let along = (tangent - n * tangent.dot(n))
            .unitize()
            .map_err(|_| invalid("a curve with no tangent along the surface at a station"))?;
        let across = n
            .cross(along)
            .unitize()
            .map_err(|_| invalid("a curve with no tangent along the surface at a station"))?;
        let w = match self.side {
            Side::Left => across,
            Side::Right => -across,
        };
        let (a, b) = Self::parameter_direction(&d, w)?;
        let start = [uv.x, uv.y, a, b];
        let mut steps = FIRST_STEPS;
        let mut last = self.derivs(self.integrate(start, steps)?.0, (0.0, 0.0))?.p;
        while steps < MAX_STEPS {
            steps *= 2;
            let (end, (a, b)) = self.integrate(start, steps)?;
            // read on the spans the geodesic arrives from
            let d = self.derivs(end, (-a, -b))?;
            let next = d.p;
            if next.distance(last) <= self.settle {
                let n =
                    d.su.cross(d.sv)
                        .unitize()
                        .map_err(|_| invalid("a surface singular on the offset's way"))?;
                let w = d.su * a + d.sv * b;
                let carried = match self.side {
                    Side::Left => w.cross(n),
                    Side::Right => n.cross(w),
                }
                .unitize()
                .map_err(|_| invalid("a surface singular on the offset's way"))?;
                return Ok((next, carried));
            }
            last = next;
        }
        Err(GeodesicError::Kernel(SolidError::NotConverged {
            operation: OP,
            iterations: u32::try_from(MAX_STEPS).unwrap_or(u32::MAX),
        }))
    }
}

/// How a face's boundary turns where one edge meets the next, for rounding an inset of it about
/// the corner: the normal it turns about, the directions square to each edge into the face (each
/// edge's inset leaves its end along these), and the angle between them.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CornerTurn {
    /// The unit normal the face's loop turns about (the face lies to its left about it).
    pub normal: Vec3,
    /// Unit, square to the incoming edge into the face.
    pub from: Vec3,
    /// Unit, square to the outgoing edge into the face.
    pub to: Vec3,
    /// Unit, square to `from` and `normal`, the way `from` turns to `to`: at angle t of the turn
    /// the direction is `cos t * from + sin t * toward`.
    pub toward: Vec3,
    /// The angle from `from` to `to`, turning right about `normal`, in (0, π].
    pub sweep: f64,
}

/// The turn at a corner where the face turns in (re-entrant), or `None` where it turns out, runs
/// straight on within `smooth` radians, or the inputs are degenerate. `incoming` and `outgoing`
/// are the loop's unit directions into and out of `corner`; `inward` is any point off `corner`
/// on the face's side of the incoming edge (the end of its inset there), which fixes the normal:
/// the face lies to the left of its loop about it. Turning right about it the face turns in.
#[must_use]
pub fn reentrant_corner_turn(
    corner: Vec3,
    inward: Vec3,
    incoming: Vec3,
    outgoing: Vec3,
    smooth: f64,
) -> Option<CornerTurn> {
    let chord = (inward - corner).unitize().ok()?;
    let normal = incoming.cross(chord).unitize().ok()?;
    if incoming.cross(outgoing).dot(normal) >= 0.0 {
        return None;
    }
    let from = normal.cross(incoming).unitize().ok()?;
    let to = normal.cross(outgoing).unitize().ok()?;
    let sweep = det::acos(from.dot(to).clamp(-1.0, 1.0));
    (sweep > smooth).then_some(CornerTurn {
        normal,
        from,
        to,
        toward: from.cross(normal),
        sweep,
    })
}

/// Whether a path running along unit direction `a` and on along unit direction `b` runs
/// straight on within `angle` radians.
#[must_use]
pub fn runs_straight_on(a: Vec3, b: Vec3, angle: f64) -> bool {
    a.dot(b) >= det::cos(angle)
}

#[cfg(test)]
mod tests;
