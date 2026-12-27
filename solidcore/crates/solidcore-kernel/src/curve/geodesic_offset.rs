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
//!
//! What holds: at every station the offset passes through the end of the geodesic of length
//! `distance` (to the integration's tolerance); between stations its distance from the shot
//! geodesics' ends is measured at the span middles and returned ([`GeodesicOffset::worst`]).
//! Measured, not proved.
//!
//! [`geodesic_end`] gives one station's geodesic end and the curve's tangent carried to it (the
//! offset's own point and direction there), as the construction shoots them; [`geodesic_from`]
//! one geodesic from a point along a direction, as a curve, built the same way.

use crate::curve::curve::Curve;
pub use crate::curve::straight_offset::Measure;
use crate::curve::straight_offset::{straight_end, straight_faces, Faces, Shot};
use crate::error::SolidError;
use crate::geom::extent1d::Extent1d;
use crate::geom::extent2d::Extent2d;
use crate::kernel::Kernel;
use crate::math::{det, Point2, Point3, Vec3};
use crate::nurbs::b_spline_curve::BSplineCurve;
use crate::nurbs::b_spline_surface::SurfParamType;
use crate::nurbs::b_spline_surface_n_lib::p2::EvaluateFlags;
use crate::nurbs::crv_fit::p1::ParamMethod;
use crate::surface::surface::p4::NoObject;
use crate::surface::surface::p5::DropPointOptions;
use crate::surface::surface::Surface;

const OP: &str = "curve::geodesic_offset";

/// The most Runge-Kutta steps along one geodesic.
pub const MAX_STEPS: usize = 4096;
/// The most stations along the curve.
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

/// The most times [`geodesic_from`] runs a geodesic that stopped at a side short of half its
/// length again, twice as far as it got: each run at most halves the length, and 2^64 is past any
/// ratio of finite lengths a tolerance resolves.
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
    /// A geodesic runs out of the surface's parameter box, or off the faces it is carried on
    /// across; measured straight, the point the distance away lies off them.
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

    /// Whether the offset left the surface (or the faces it runs on across): a caller cuts it there.
    #[must_use]
    pub fn is_leaving(&self) -> bool {
        matches!(self, GeodesicError::Overrun(Overrun::Leaves))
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
    geodesic_offset_measured(
        k,
        surface,
        domain,
        curve,
        interval,
        distance,
        side,
        tolerance,
        Measure::Surface,
    )
}

/// [`geodesic_offset`] with the distance measured as `measure` says: along the surface, or in a
/// straight line ([`super::straight_offset`]: each point the end of the geodesic's first length
/// whose chord is the distance, polished onto the plane square to the curve). The fit and the
/// fold-over refusal are the same.
///
/// # Errors
/// As [`geodesic_offset`]; for [`Measure::Straight`] also a station with no point of the
/// surface the distance away in a straight line, or whose point lies off the parameter box.
#[allow(clippy::too_many_arguments)]
pub fn geodesic_offset_measured(
    k: &Kernel,
    surface: &Surface,
    domain: &Extent2d,
    curve: &Curve,
    interval: &Extent1d,
    distance: f64,
    side: Side,
    tolerance: f64,
    measure: Measure,
) -> Result<GeodesicOffset> {
    let stops = measure == Measure::Straight;
    let shoot = Shoot::new(
        k,
        surface,
        domain,
        Some(curve),
        stops,
        distance,
        side,
        tolerance,
    )?;
    let ivl = *interval;
    if !(ivl.min().is_finite() && ivl.max().is_finite() && ivl.min() < ivl.max()) {
        return Err(invalid("an interval of the curve finite and increasing"));
    }
    let one = [(surface, *domain)];
    let faces = straight_faces(k, &one, &ALONE, &anywhere, measure)?;
    let end_at = |t: f64| shoot.measured_end(t, faces.as_ref());
    fitted(
        k,
        |count| {
            let params = station_params(&ivl, count);
            let mut ends = Vec::new();
            let mut tangents = Vec::new();
            for &t in &params {
                let (end, tangent) = end_at(t)?;
                ends.push(end);
                tangents.push(tangent);
            }
            unfolded(&ends, &tangents)?;
            Ok((params, ends))
        },
        |t| Ok(end_at(t)?.0),
        tolerance,
    )
}

/// A surface alone, as the straight measure's polish reads its faces: joined to none, and read
/// everywhere in its parameter box (the caller cuts at the trims).
static ALONE: [Vec<usize>; 1] = [Vec::new()];

fn anywhere(_: usize, _: Point3) -> bool {
    true
}

/// Refused where neighbouring `ends` run back against the curve's direction carried to them
/// (`tangents`): past the curve's radius of curvature on the surface the geodesics cross and the
/// offset folds over itself. (Each chord against the carried tangents at its own ends, in the
/// tangent planes there: on a curved surface the source's tangent can point anywhere at the far
/// end.)
pub(crate) fn unfolded(ends: &[Point3], tangents: &[Vec3]) -> Result<()> {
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
    Ok(())
}

/// The parameters of `count` stations evenly spread over `ivl`, its ends included: where
/// [`geodesic_offset`] shoots its geodesics.
#[allow(clippy::cast_precision_loss)] // at most MAX_STATIONS
pub(crate) fn station_params(ivl: &Extent1d, count: usize) -> Vec<f64> {
    let steps = count.saturating_sub(1) as f64;
    (0..count).map(|i| ivl.evaluate(i as f64 / steps)).collect()
}

/// The farthest `offset` (what [`geodesic_offset`] made of `curve` over `interval` with these
/// arguments) lies from the ends of the geodesics shot at the quarter points of its spans
/// between stations: a second reading between the stations, either side of the middles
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
    interval: &Extent1d,
    offset: &GeodesicOffset,
    distance: f64,
    side: Side,
    tolerance: f64,
) -> Result<f64> {
    let shoot = Shoot::new(
        k,
        surface,
        domain,
        Some(curve),
        false,
        distance,
        side,
        tolerance,
    )?;
    let params = station_params(interval, offset.stations);
    gap_at_quarters(k, &offset.curve, &params, |t| Ok(shoot.end_at(t)?.0))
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
pub(crate) fn fitted(
    k: &Kernel,
    mut stations: impl FnMut(usize) -> Result<(Vec<f64>, Vec<Point3>)>,
    mut truth: impl FnMut(f64) -> Result<Point3>,
    tolerance: f64,
) -> Result<GeodesicOffset> {
    let mut count = FIRST_STATIONS;
    loop {
        let (params, points) = stations(count)?;
        let fit = Curve::from(
            BSplineCurve::create_interpolating_curve_with_params(
                ParamMethod::ChordLength,
                3,
                3,
                &points,
                &[],
                None,
                false,
                Some(&params),
            )
            .map_err(GeodesicError::Kernel)?,
        );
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
                stations: count,
            });
        }
        count = (2 * count - 1).min(MAX_STATIONS);
    }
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
    geodesic_end_measured(
        k,
        surface,
        domain,
        curve,
        t,
        distance,
        side,
        tolerance,
        Measure::Surface,
    )
}

/// [`geodesic_end`] with the distance measured as `measure` says: the point of
/// [`geodesic_offset_measured`]'s offset at `t`.
///
/// # Errors
/// As [`geodesic_offset_measured`]'s for one station.
#[allow(clippy::too_many_arguments)]
pub fn geodesic_end_measured(
    k: &Kernel,
    surface: &Surface,
    domain: &Extent2d,
    curve: &Curve,
    t: f64,
    distance: f64,
    side: Side,
    tolerance: f64,
    measure: Measure,
) -> Result<(Point3, Vec3)> {
    if !t.is_finite() {
        return Err(invalid("a parameter of the curve finite"));
    }
    let stops = measure == Measure::Straight;
    let shoot = Shoot::new(
        k,
        surface,
        domain,
        Some(curve),
        stops,
        distance,
        side,
        tolerance,
    )?;
    let one = [(surface, *domain)];
    let faces = straight_faces(k, &one, &ALONE, &anywhere, measure)?;
    shoot.measured_end(t, faces.as_ref())
}

/// The geodesic of [`geodesic_end`] of length `length`, or, where it runs out of the parameter box
/// before that, up to there: one shot of the straight measure's search on this one surface.
///
/// # Errors
/// As [`geodesic_offset`]'s for one station but a geodesic's leaving, save over a side of no
/// length (a pole), past which the surface gives no way on.
#[allow(clippy::too_many_arguments)]
pub(crate) fn geodesic_shot(
    k: &Kernel,
    surface: &Surface,
    domain: &Extent2d,
    curve: &Curve,
    t: f64,
    length: f64,
    side: Side,
    tolerance: f64,
) -> Result<Shot> {
    Shoot::new(
        k,
        surface,
        domain,
        Some(curve),
        true,
        length,
        side,
        tolerance,
    )?
    .shot(t, length)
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
/// a tenth of `tolerance`).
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
    let shoot = Shoot::new(
        k,
        surface,
        domain,
        None,
        true,
        length,
        Side::Left,
        tolerance,
    )?;
    let start = shoot.launch(from, direction)?;
    let run = shoot.reach(&start, length)?;
    // a station short of the side by no more than the settling is on the geodesic to it
    let on = |s: f64| -> Result<Point3> {
        let at = shoot.settled(&start, s)?;
        if at.stopped.is_some_and(|ran| s - ran > shoot.settle) {
            return Err(leaves());
        }
        Ok(at.p)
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
            Ok((params, points))
        },
        &on,
        tolerance,
    )
}

/// One leg of a geodesic carried on from face to face ([`geodesic_leg`]).
#[derive(Clone, Debug)]
pub(crate) struct GeodesicLeg {
    /// The length it ran: all of what was asked, or up to the side of the box it met.
    pub run: f64,
    /// Points along it at even steps of that length, the last one its end.
    pub along: Vec<Point3>,
    /// Its end.
    pub end: Point3,
    /// Its unit direction at its end.
    pub way: Vec3,
}

/// The geodesic of [`geodesic_from`] with no curve fitted to it: how far it ran, `samples`
/// points along it, its end and its unit direction there, each as integrated and settled. A
/// geodesic carried on from that end along another surface (#34046, `geodesic_across`) starts
/// along that direction (a fit's end derivative is only as near it as a position fit within
/// `tolerance` makes it), and reads only points of the leg, which one more integration in
/// steps no longer than the settled one's gives: a fit shoots the geodesic afresh to each of its
/// stations.
///
/// # Errors
/// As [`geodesic_from`]'s but the fit's; `InvalidInput` for a geodesic with no direction at its
/// end.
#[allow(clippy::too_many_arguments)]
pub(crate) fn geodesic_leg(
    k: &Kernel,
    surface: &Surface,
    domain: &Extent2d,
    from: Point3,
    direction: Vec3,
    length: f64,
    tolerance: f64,
    samples: usize,
) -> Result<GeodesicLeg> {
    let shoot = Shoot::new(
        k,
        surface,
        domain,
        None,
        true,
        length,
        Side::Left,
        tolerance,
    )?;
    let start = shoot.launch(from, direction)?;
    let run = shoot.reach(&start, length)?;
    let end = shoot.settled(&start, run)?;
    let way = end
        .way
        .unitize()
        .map_err(|_| invalid("a geodesic with no direction at its end"))?;
    let mut along = Vec::new();
    let mut state = start.state;
    let parts = samples.max(1);
    // the leg's steps shared among its parts, rounded up
    let steps = end
        .steps
        .checked_add(parts.saturating_sub(1))
        .and_then(|n| n.checked_div(parts))
        .unwrap_or(end.steps);
    #[allow(clippy::cast_precision_loss)] // a leg's samples are few
    let part = run / parts as f64;
    for _ in 1..samples {
        let (at, (a, b), stopped) = shoot.integrate_over(state, steps, part)?;
        along.push(shoot.derivs(at, (-a, -b))?.p);
        if stopped.is_some() {
            break; // at the side it ends on, a rounding early
        }
        state = [at.x, at.y, a, b];
    }
    along.push(end.p);
    Ok(GeodesicLeg {
        run,
        along,
        end: end.p,
        way,
    })
}

/// Where a geodesic from a point starts: its point, the surface's unit normal there, its unit
/// direction and its state.
struct Launch {
    p: Point3,
    n: Vec3,
    along: Vec3,
    state: [f64; 4],
}

/// Where a geodesic from a point is after some length, settled.
struct Settled {
    p: Point3,
    /// The surface's unit normal there; none where it is singular.
    n: Option<Vec3>,
    /// The direction it moves along there (`S_u a + S_v b`).
    way: Vec3,
    /// The length it ran where it stopped at a side of the box before that.
    stopped: Option<f64>,
    /// The steps it settled in.
    steps: usize,
}

impl Shoot<'_> {
    /// The start of the geodesic from `from` (its foot on the surface) along `direction` (taken
    /// into the tangent plane there).
    fn launch(&self, from: Point3, direction: Vec3) -> Result<Launch> {
        let foot = self
            .surface
            .drop_point::<NoObject>(self.k, from, self.domain, &DropPointOptions::default())
            .map_err(GeodesicError::Kernel)?;
        if !foot.success {
            return Err(invalid("a geodesic's start with no foot on the surface"));
        }
        let uv = foot.result_uv;
        let d = self.derivs(uv, (0.0, 0.0))?;
        let n =
            d.su.cross(d.sv)
                .unitize()
                .map_err(|_| invalid("a surface singular on the offset's way"))?;
        let along = (direction - n * direction.dot(n))
            .unitize()
            .map_err(|_| invalid("a geodesic's direction with no part along the surface"))?;
        let (a, b) = Shoot::parameter_direction(&d, along)?;
        Ok(Launch {
            p: d.p,
            n,
            along,
            state: [uv.x, uv.y, a, b],
        })
    }

    /// The point the geodesic reaches `s` along, settled: the steps doubled until two successive
    /// ends, and the lengths they stopped at, lie within the settling.
    fn settled(&self, start: &Launch, s: f64) -> Result<Settled> {
        if s <= 0.0 {
            return Ok(Settled {
                p: start.p,
                n: Some(start.n),
                way: start.along,
                stopped: None,
                steps: FIRST_STEPS,
            });
        }
        let mut steps = FIRST_STEPS;
        let (end, _, stopped) = self.integrate_over(start.state, steps, s)?;
        let mut last = (self.derivs(end, (0.0, 0.0))?.p, stopped);
        while steps < MAX_STEPS {
            steps *= 2;
            let (end, (a, b), stopped) = self.integrate_over(start.state, steps, s)?;
            let e = self.derivs(end, (-a, -b))?;
            let next = (e.p, stopped);
            let same_stop = match (next.1, last.1) {
                (None, None) => true,
                (Some(x), Some(y)) => (x - y).abs() <= self.settle,
                _ => false,
            };
            if next.0.distance(last.0) <= self.settle && same_stop {
                return Ok(Settled {
                    p: next.0,
                    n: e.su.cross(e.sv).unitize().ok(),
                    way: e.su * a + e.sv * b,
                    stopped: next.1,
                    steps,
                });
            }
            last = next;
        }
        Err(GeodesicError::Kernel(SolidError::NotConverged {
            operation: OP,
            iterations: u32::try_from(MAX_STEPS).unwrap_or(u32::MAX),
        }))
    }

    /// The length the geodesic runs on the surface: all of `length`, or up to the side it meets.
    /// A geodesic stopping short of half its length was integrated in steps longer than the part
    /// it ran (the last one cut at the side in a single step): it is run again only twice as far
    /// as it got, until it runs at least half the length asked (each run halves the length at
    /// least).
    fn reach(&self, start: &Launch, length: f64) -> Result<f64> {
        let mut ask = length;
        let mut stopped = self.settled(start, ask)?.stopped;
        let mut run = stopped.unwrap_or(ask);
        for _ in 0..EXIT_HALVINGS {
            if !(stopped.is_some() && run < 0.5 * ask) {
                break;
            }
            ask = 2.0 * run;
            stopped = self.settled(start, ask)?.stopped;
            run = stopped.unwrap_or(ask);
        }
        // stopped at a side within the settling of its start (a geodesic that ran all its length,
        // however short, did not leave)
        #[allow(clippy::neg_cmp_op_on_partial_ord)] // refuses NaN too
        if !(run > 0.0) || (stopped.is_some() && run <= self.settle) {
            return Err(invalid(
                "a geodesic leaving the parameter box at its start: it starts on a side moving out across it",
            ));
        }
        Ok(run)
    }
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
    let shoot = Shoot::new(
        k,
        surface,
        domain,
        None,
        true,
        radius,
        Side::Left,
        tolerance,
    )?;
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
        let start = Launch {
            p: d.p,
            n,
            along: w,
            state: [uv.x, uv.y, du, dv],
        };
        let at = shoot.settled(&start, radius)?;
        if at.stopped.is_some() {
            return Err(leaves());
        }
        Ok(at.p)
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
            Ok((params, points))
        },
        &end,
        tolerance,
    )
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
    /// Whether they stop where they leave the box ([`Shoot::stops_at_sides`]).
    stops: bool,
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
    /// each settled to a tenth of `tolerance`; `stops`: as [`Shoot::stops_at_sides`] says.
    #[allow(clippy::too_many_arguments)]
    fn new(
        k: &'a Kernel,
        surface: &'a Surface,
        domain: &'a Extent2d,
        curve: Option<&'a Curve>,
        stops: bool,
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
            if stops && period == 0.0 {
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
            stops,
            distance,
            side,
            settle: tolerance * 0.1,
        };
        Ok(shoot)
    }
}

impl Shoot<'_> {
    /// `uv` taken into the parameter box, across a periodic surface's seam where it runs over
    /// one; `None` where it lies outside the box (by more than `EFF_ZERO_DEG`, the tolerance
    /// [`Extent2d::contains_periodic_point`] reads a zero as).
    fn inside(&self, uv: Point2) -> Option<Point2> {
        let (inside, at) =
            self.domain
                .contains_periodic_point(uv, self.periods.0, self.periods.1, 0.0);
        inside.then_some(at)
    }

    /// Whether the geodesics stop where they leave the box, across a side that is not a
    /// periodic seam: one geodesic from a point does ([`geodesic_from`]: the part on the
    /// surface), and the shots the straight measure searches along do ([`Shoot::shot`]); an
    /// offset along the surface may not leave it ([`geodesic_offset`]: refused).
    fn stops_at_sides(&self) -> bool {
        self.stops
    }

    /// One step's poll of the caller's cancellation (the analytic evaluations a step makes
    /// take no kernel). A geodesic from a point spends the caller's fuel too, a poll a step; an
    /// offset's geodesics leave the fuel to the offset's callers, who account for it.
    fn poll(&self) -> Result<()> {
        let polled = if self.curve.is_none() {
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

    /// The parameters a step from state `s` holds where they are: for a geodesic that stops at the
    /// box ([`Shoot::stops_at_sides`]) that [`Shoot::leaving`] did not stop, the parameter across
    /// each side it lies on moving out (slower than that rule stops it, so it runs along the
    /// side: its drift out over the length left is within the settling). Its stages stay on the
    /// side rather than drift past the box's tolerance and be refused. The geodesics of an offset
    /// along the surface hold none (main's march).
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
    /// step from state `from`; `None` where the state lies outside the box. A step lives in one
    /// span (it is cut at knot lines): a stage rounded past a knot line from `from` is read on
    /// the line, on `from`'s side.
    fn rate(&self, s: [f64; 4], from: [f64; 4]) -> Result<Option<[f64; 4]>> {
        let [u, v, a, b] = s;
        let read = |x: f64, x0: f64, velocity: f64, knots: &[f64], period: f64| -> Result<_> {
            Ok(knot_on_way(x0, x, 1.0, knots, period)?
                .map_or((x, velocity), |(_, at)| (at, x0 - x)))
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

    /// The end of the geodesic of length `length` from state `start` in `steps` equal steps of
    /// the classical Runge-Kutta rule, and its parameter direction there; refused where it
    /// leaves the box.
    fn integrate(
        &self,
        start: [f64; 4],
        steps: usize,
        length: f64,
    ) -> Result<(Point2, (f64, f64))> {
        let (end, along, stopped) = self.integrate_over(start, steps, length)?;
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
        #[allow(clippy::cast_precision_loss)] // at most MAX_STEPS
        let h = distance / steps as f64;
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
            let Some(k1) = self.rate(s, s)? else {
                return Ok(None);
            };
            let Some(k2) = self.rate(pin(add(s, k1, 0.5 * h), hold), s)? else {
                return Ok(None);
            };
            let Some(k3) = self.rate(pin(add(s, k2, 0.5 * h), hold), s)? else {
                return Ok(None);
            };
            let Some(k4) = self.rate(pin(add(s, k3, h), hold), s)? else {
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
        let mut s = start;
        let mut left = distance;
        let mut ran = 0.0;
        let most = steps.saturating_mul(MAX_CUTS);
        for _ in 0..most {
            #[allow(clippy::neg_cmp_op_on_partial_ord)] // stops on NaN too
            if !(left > CUT_MARGIN * h) {
                break;
            }
            self.poll()?;
            // on a side of the box, moving out: a geodesic that stops there leaves the surface here
            // (moving out slower, its step holds it on the side: [`Shoot::held`])
            if self.stops_at_sides() && self.leaving(s, left)? {
                return self.stopped(s, ran);
            }
            let hh = h.min(left);
            // a step one of whose stages runs out of the box: the geodesic of an offset along the
            // surface leaves it (refused); one that stops there is cut where the state's own
            // direction meets the box's side (a knot line), or a knot before it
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
                let Some(mut part) = step(s, cut)? else {
                    return self.ran_out(s, ran);
                };
                for _ in 0..NEWTON_CUTS {
                    let (Some(x), Some(rate)) = (part.get(axis), part.get(axis + 2)) else {
                        break;
                    };
                    let fix = (at - x) / rate;
                    if !fix.is_finite() || fix == 0.0 {
                        break;
                    }
                    cut = (cut + fix).max(0.0).min(left);
                    let Some(next) = step(s, cut)? else {
                        return self.ran_out(s, ran);
                    };
                    part = next;
                }
                s = part;
                if let Some(x) = s.get_mut(axis) {
                    *x = at;
                }
                left -= cut;
                ran += cut;
            } else if out {
                return self.ran_out(s, ran);
            } else {
                s = next;
                left -= hh;
                ran += hh;
            }
        }
        if left > CUT_MARGIN * h {
            if self.stops_at_sides() && self.leaving(s, left)? {
                return self.stopped(s, ran);
            }
            let Some(next) = step(s, left)? else {
                return self.ran_out(s, ran);
            };
            s = next;
        }
        let [u, v, a, b] = s;
        Ok((
            self.inside(Point2::new(u, v)).ok_or_else(leaves)?,
            (a, b),
            None,
        ))
    }

    /// [`Shoot::integrate_over`]'s result for a geodesic stopped at state `s` on a side of the
    /// box, having run `ran`.
    fn stopped(&self, s: [f64; 4], ran: f64) -> Result<(Point2, (f64, f64), Option<f64>)> {
        let [u, v, a, b] = s;
        let end = self.inside(Point2::new(u, v)).ok_or_else(leaves)?;
        Ok((end, (a, b), Some(ran)))
    }

    /// [`Shoot::integrate_over`]'s result where a step from state `s`, having run `ran`, runs out of
    /// the box with no side ahead of `s` to cut it at (it lies on one and curves out across it):
    /// refused as leaving, but for the straight measure's shots, which stop there.
    fn ran_out(&self, s: [f64; 4], ran: f64) -> Result<(Point2, (f64, f64), Option<f64>)> {
        if self.stops && self.curve.is_some() {
            return self.stopped(s, ran);
        }
        Err(leaves())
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
        let start = self.station(t)?.state;
        let mut steps = FIRST_STEPS;
        let mut last = self
            .derivs(self.integrate(start, steps, self.distance)?.0, (0.0, 0.0))?
            .p;
        while steps < MAX_STEPS {
            steps *= 2;
            let (end, (a, b)) = self.integrate(start, steps, self.distance)?;
            // read on the spans the geodesic arrives from
            let d = self.derivs(end, (-a, -b))?;
            let next = d.p;
            if next.distance(last) <= self.settle {
                let n =
                    d.su.cross(d.sv)
                        .unitize()
                        .map_err(|_| invalid("a surface singular on the offset's way"))?;
                let w = d.su * a + d.sv * b;
                return Ok((next, self.carried(w, n)?));
            }
            last = next;
        }
        Err(GeodesicError::Kernel(SolidError::NotConverged {
            operation: OP,
            iterations: u32::try_from(MAX_STEPS).unwrap_or(u32::MAX),
        }))
    }

    /// [`Shoot::end_at`] with the distance measured along the surface, or, given the `faces` the
    /// straight measure's polish reads (the surface alone), in a straight line.
    fn measured_end(&self, t: f64, faces: Option<&Faces<'_>>) -> Result<(Point3, Vec3)> {
        let Some(faces) = faces else {
            return self.end_at(t);
        };
        let curve = self.curve.ok_or_else(|| invalid("a station of no curve"))?;
        let (p, carried, _) = straight_end(faces, curve, t, self.distance, self.settle, |s| {
            self.shot(t, s)
        })?;
        Ok((p, carried))
    }

    /// The geodesic of length `length` leaving the curve at `t` as [`Shoot::end_at`]'s does, or as
    /// far as the box goes ([`Shot`]): the straight measure's search runs it out to where its
    /// chord is the distance ([`super::straight_offset`]), and its leaving is no end of that
    /// search.
    fn shot(&self, t: f64, length: f64) -> Result<Shot> {
        if !(length.is_finite() && length > 0.0) {
            return Err(invalid("a distance finite and positive"));
        }
        let start = self.station(t)?;
        // one that stopped short of half the length was integrated in steps too long for the part
        // it ran: run again twice as far as it got, as [`Shoot::reach`] does
        let mut ask = length;
        let mut end = self.settled(&start, ask)?;
        for _ in 0..EXIT_HALVINGS {
            match end.stopped {
                Some(ran) if ran > self.settle && ran < 0.5 * ask => {
                    ask = 2.0 * ran;
                    end = self.settled(&start, ask)?;
                }
                _ => break,
            }
        }
        // asked for less than the length, it stopped before that however far this run got
        let off = end.stopped.is_some() || ask < length;
        // no tangent plane at the end: past a pole nothing goes on
        let singular = || {
            if off {
                leaves()
            } else {
                invalid("a surface singular on the offset's way")
            }
        };
        let n = end.n.ok_or_else(singular)?;
        let way = end.way.unitize().map_err(|_| singular())?;
        Ok(Shot {
            end: end.p,
            carried: self.carried(end.way, n).map_err(|_| singular())?,
            face: 0,
            off: off.then_some(way),
        })
    }

    /// The curve's direction carried along a geodesic to where it moves along `w`, about the
    /// surface's normal `n` there ([`Shoot::end_at`]).
    fn carried(&self, w: Vec3, n: Vec3) -> Result<Vec3> {
        match self.side {
            Side::Left => w.cross(n),
            Side::Right => n.cross(w),
        }
        .unitize()
        .map_err(|_| invalid("a surface singular on the offset's way"))
    }

    /// The start of the geodesic leaving the curve at its parameter `t` square to it, to the side
    /// asked.
    fn station(&self, t: f64) -> Result<Launch> {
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
        Ok(Launch {
            p: d.p,
            n,
            along: w,
            state: [uv.x, uv.y, a, b],
        })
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
