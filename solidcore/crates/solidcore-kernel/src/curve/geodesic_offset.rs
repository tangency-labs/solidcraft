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
//!   equation is smooth (a rational circle's second derivatives jump at its quarters). How a
//!   line beside a step's start is read, the caller says ([`KnotLines`]). The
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
//!   stations double (from 17, at most [`MAX_STATIONS`]). The middles alone do not tell all: where
//!   the ends begin to lie across a knot line of the surface their curve is less smooth, and the
//!   spline can cross it near a span's middle and stray four times as far beside it.
//!   [`geodesic_offset_to_quarters`] reads the quarter points of the spans too, by the same rule,
//!   and where even stations run out goes on in the spans that are off alone (`closer_where_off`):
//!   beside such a place, or one where the surface itself is less smooth, the fit gains only by the
//!   square of the spacing, or by the spacing, and the rest of the curve needs none of it. With the
//!   lines passed by ([`KnotLines::PassedBy`]) no stations are added for the quarter points.
//!
//! What holds: at every station the offset passes through the end of the geodesic of length
//! `distance` (to the integration's tolerance); between stations its distance from the shot
//! geodesics' ends is measured at the span middles (and quarter points, where asked) and returned
//! ([`GeodesicOffset::worst`]).
//! Measured, not proved.
//!
//! [`geodesic_end`] gives one station's geodesic end and the curve's tangent carried to it (the
//! offset's own point and direction there), as the construction shoots them; [`geodesic_from`]
//! one geodesic from a point along a direction, as a curve, built the same way.

use crate::curve::curve::Curve;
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
/// The most stations once they are put only where the fit is off ([`closer_where_off`]): one more in
/// every span of the closest even spacing.
const MOST_STATIONS: usize = 2 * MAX_STATIONS - 1;
/// The shortest span halved there, in tolerances: a station is known to a tenth of the tolerance
/// (its geodesic's settling), a thousandth of the span's length, so that its ends still tell which
/// way the offset runs ([`runs_back`]) and the fit follows the offset, not the stations' errors.
const SHORTEST_SPAN: f64 = 100.0;
/// The shortest part of the parameters a span halved there may take, ten halvings past even
/// spacing's shortest: the ends of a span across a jump of the offset stay apart however short it is.
const SHORTEST_PART: f64 = 1.0 / 1_048_576.0;
/// The stations the construction starts from.
const FIRST_STATIONS: usize = 17;
/// The steps the integration starts from.
const FIRST_STEPS: usize = 16;
/// The most steps, cuts at knot lines included, per step asked.
const MAX_CUTS: usize = 8;
/// The Newton corrections of a step's length to land on a knot line, where the lines beside a
/// start are passed by ([`KnotLines::PassedBy`]).
const PASSED_BY_CUTS: usize = 3;
/// The Newton corrections of a step's length to land on a knot line, before it is halved in on.
const NEWTON_CUTS: usize = 8;
/// The most tries of a step's length to land on a knot line: the corrections, then a halving for
/// each bit of an `f64`'s fraction, past which no length lies between the two sides.
const MOST_CUTS: usize = NEWTON_CUTS + f64::MANTISSA_DIGITS as usize;
/// A length left this small a fraction of a step is none, and a stage's way past a knot line this
/// near its start is read past the line, not on it.
const CUT_MARGIN: f64 = 1e-9;
/// How many roundings of the largest parameter there is ([`rounding`]) a parameter and a knot
/// line may lie apart and be the same number: half of one each for the sum the parameter comes
/// from, for the knot, and for the period, the product and the sum that make a periodic knot's
/// copy, two and a half; the next power of two, so that the product with it is exact.
const ROUNDINGS: f64 = 4.0;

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

/// How a geodesic reads the knot lines of its surface beside a step's start, and how an offset made
/// of such geodesics is held to its tolerance ([`geodesic_offset_to_quarters`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum KnotLines {
    /// A parameter within its own rounding (`rounding`) of a line it moves towards is on that
    /// line (a foot dropped on a knot line comes back either side of it): the step from it reads
    /// the span it runs into, and the line is not met again. Every other line is cut at, however
    /// near, and where a step meets it is searched for within that step, so a geodesic running
    /// along a line cannot cross it a long way off.
    Met,
    /// As releases to 0.75.0 read them, for what was made with one: a line nearer than
    /// `CUT_MARGIN` of the step is passed by, and the search for where a step meets one can run on
    /// for all the length left. A geodesic that starts a rounding before a line reads the span
    /// behind it, and may never settle.
    ///
    /// `solidcore/AGENTS.md` (4b) asks for no switch that keeps an old behaviour. This one is here so
    /// that a design saved with one of those releases keeps its shape where it is opened, rebuilt,
    /// edited or undone: a line read otherwise moves an extension's side, an inset or an offset curve
    /// on a face. It is for those only, never for a new one, and no default of a caller's.
    PassedBy,
}

/// A curve offset along a surface ([`geodesic_offset`]).
#[derive(Clone, Debug)]
pub struct GeodesicOffset {
    /// The offset, a cubic B-spline on the curve's own parameters.
    pub curve: Curve,
    /// The largest distance found, at the middle of each span (and its quarter points:
    /// [`geodesic_offset_to_quarters`]), between the offset and the end of the geodesic shot from the
    /// curve there.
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
    lines: KnotLines,
) -> Result<GeodesicOffset> {
    let shoot = Shoot::new(k, surface, domain, Some(curve), distance, side, tolerance)?;
    offset_by(&shoot.reading(lines), interval, Read::Middles, tolerance)
}

/// [`geodesic_offset`] measured at the quarter points of every span as well as the middles, and
/// given stations until both are within `tolerance`, for an offset that has to be held to the
/// tolerance all along: evenly up to [`MAX_STATIONS`], then only in the spans still off.
/// `curve` may be smooth over `interval` and its offset not: it bends less
/// smoothly where the geodesics' ends begin to lie across a knot line of the surface, and turns
/// where the curve crosses a line the surface's curvature jumps across.
///
/// # Errors
/// As [`geodesic_offset`].
pub fn geodesic_offset_to_quarters(
    k: &Kernel,
    surface: &Surface,
    domain: &Extent2d,
    curve: &Curve,
    interval: &Extent1d,
    distance: f64,
    side: Side,
    tolerance: f64,
    lines: KnotLines,
) -> Result<GeodesicOffset> {
    let shoot = Shoot::new(k, surface, domain, Some(curve), distance, side, tolerance)?;
    offset_to_quarters(&shoot.reading(lines), interval, tolerance)
}

/// [`geodesic_offset_to_quarters`] by `shoot`, made for its curve and its distance (or for the step
/// the curve moves by instead: [`Shoot::stepping`]). Where the knot lines are passed by
/// ([`KnotLines::PassedBy`]) the quarter points are read and told in [`GeodesicOffset::worst`], but no
/// stations are added for them: an offset refused by them then is refused still.
///
/// # Errors
/// As [`geodesic_offset`].
pub(crate) fn offset_to_quarters(
    shoot: &Shoot<'_>,
    interval: &Extent1d,
    tolerance: f64,
) -> Result<GeodesicOffset> {
    if shoot.lines == KnotLines::PassedBy {
        let mut offset = offset_by(shoot, interval, Read::Middles, tolerance)?;
        let params = station_params(interval, offset.stations);
        let between = gap_at_quarters(shoot.k, &offset.curve, &params, |t| Ok(shoot.end_at(t)?.0))?;
        offset.worst = offset.worst.max(between);
        return Ok(offset);
    }
    let even = offset_by(shoot, interval, Read::Quarters, tolerance)?;
    if even.worst <= tolerance {
        return Ok(even);
    }
    let at = |t: f64| -> Result<Station> {
        let (end, along) = shoot.end_at(t)?;
        Ok(Station { t, end, along })
    };
    let params = station_params(interval, even.stations);
    closer_where_off(shoot.k, &params, at, tolerance)
}

/// The offset `shoot`'s geodesics make of its curve over `interval`, measured at `read`.
fn offset_by(
    shoot: &Shoot<'_>,
    interval: &Extent1d,
    read: Read,
    tolerance: f64,
) -> Result<GeodesicOffset> {
    let k = shoot.k;
    let ivl = *interval;
    if !(ivl.min().is_finite() && ivl.max().is_finite() && ivl.min() < ivl.max()) {
        return Err(invalid("an interval of the curve finite and increasing"));
    }
    fitted(
        k,
        |count| {
            let params = station_params(&ivl, count);
            let mut ends = Vec::new();
            let mut tangents = Vec::new();
            for &t in &params {
                let (end, tangent) = shoot.end_at(t)?;
                ends.push(end);
                tangents.push(tangent);
            }
            let back = ends
                .windows(2)
                .zip(tangents.windows(2))
                .any(|(e, t)| match (e, t) {
                    ([p, q], [a, b]) => runs_back((*p, *a), (*q, *b)),
                    _ => false,
                });
            if back {
                return Err(GeodesicError::Overrun(Overrun::Folds));
            }
            Ok((params, ends))
        },
        |t| Ok(shoot.end_at(t)?.0),
        read,
        tolerance,
    )
}

/// Whether the offset runs back against the curve between two neighbouring ends, each with the
/// curve's direction carried to it: past the curve's radius of curvature on the surface the
/// geodesics cross, and the offset folds over itself. (The chord against the carried tangents at
/// its own ends, in the tangent planes there: on a curved surface the source's tangent can point
/// anywhere at the far end.)
fn runs_back((p, a): (Point3, Vec3), (q, b): (Point3, Vec3)) -> bool {
    let chord = q - p;
    chord.dot(a) < 0.0 || chord.dot(b) < 0.0
}

/// A point of an offset: its parameter, the end of the geodesic shot there and the curve's unit
/// direction carried to it.
#[derive(Clone, Copy, Debug)]
struct Station {
    t: f64,
    end: Point3,
    along: Vec3,
}

/// The cubic B-spline through the offset's points (`at`) at the parameters `params`, stations added
/// only where it is off: each span off by more than `tolerance` at its middle or a quarter point is
/// halved, and all of them measured again, until none is.
///
/// Even spacing ([`fitted`]) resolves an offset that is as smooth everywhere. One that is smooth but
/// at a few points gains there only by the square of the spacing (its second derivative jumps), or
/// by the spacing (it turns), and evenly spread stations run out while a span or two are still off.
/// Halving those alone gives each such point a spacing as fine as it needs for one station a halving
/// or so, by the same measure and to the same tolerance.
///
/// Stops with the worst past the tolerance ([`GeodesicOffset::worst`] says so, for the caller to
/// refuse) before it would pass [`MOST_STATIONS`], or where every span still off is too short to halve
/// ([`SHORTEST_SPAN`], [`SHORTEST_PART`]): an offset that turns sharply there, or jumps.
///
/// # Errors
/// [`Overrun::Folds`] where the stations added show the offset to run back between them; those of
/// `at` and of the fit.
fn closer_where_off(
    k: &Kernel,
    params: &[f64],
    mut at: impl FnMut(f64) -> Result<Station>,
    tolerance: f64,
) -> Result<GeodesicOffset> {
    let mut stations = Vec::new();
    for &t in params {
        stations.push(at(t)?);
    }
    let least = match (params.first(), params.last()) {
        (Some(a), Some(b)) => (b - a) * SHORTEST_PART,
        _ => return Err(invalid("an offset of no stations")),
    };
    // what a span is measured against: the offset at its quarter, middle and other quarter
    let mut across = |a: Station, b: Station| -> Result<[Station; 3]> {
        let part = |f: f64| a.t + f * (b.t - a.t);
        Ok([at(part(0.25))?, at(part(0.5))?, at(part(0.75))?])
    };
    let mut spans = Vec::new();
    for (a, b) in stations.iter().zip(stations.iter().skip(1)) {
        spans.push(across(*a, *b)?);
    }
    loop {
        let points: Vec<Point3> = stations.iter().map(|s| s.end).collect();
        let at_params: Vec<f64> = stations.iter().map(|s| s.t).collect();
        let curve = spline_through(&at_params, &points)?;
        let mut worst = 0.0_f64;
        let mut halved = Vec::new();
        let ends = stations.iter().zip(stations.iter().skip(1));
        for ((p, q), span) in ends.zip(&spans) {
            let mut gap = 0.0_f64;
            for read in span {
                let on = curve
                    .evaluate_point(k, read.t)
                    .map_err(GeodesicError::Kernel)?;
                gap = gap.max(on.distance(read.end));
            }
            worst = worst.max(gap);
            let long = q.t - p.t > least && p.end.distance(q.end) > SHORTEST_SPAN * tolerance;
            halved.push(gap > tolerance && long);
        }
        let more = halved.iter().filter(|h| **h).count();
        if worst <= tolerance || more == 0 || stations.len() + more > MOST_STATIONS {
            return Ok(GeodesicOffset {
                curve,
                worst,
                stations: stations.len(),
            });
        }
        let (mut closer, mut parts) = (Vec::new(), Vec::new());
        let ends = stations.iter().zip(stations.iter().skip(1));
        for ((&p, &q), (&span, halved)) in ends.zip(spans.iter().zip(halved)) {
            closer.push(p);
            if !halved {
                parts.push(span);
                continue;
            }
            let [_, middle, _] = span;
            for (a, b) in [(p, middle), (middle, q)] {
                if runs_back((a.end, a.along), (b.end, b.along)) {
                    return Err(GeodesicError::Overrun(Overrun::Folds));
                }
                parts.push(across(a, b)?);
            }
            closer.push(middle);
        }
        closer.extend(stations.last());
        (stations, spans) = (closer, parts);
    }
}

/// The cubic B-spline through `points` at the parameters `params`, one each.
fn spline_through(params: &[f64], points: &[Point3]) -> Result<Curve> {
    let made = BSplineCurve::create_interpolating_curve_with_params(
        ParamMethod::ChordLength,
        3,
        3,
        points,
        &[],
        None,
        false,
        Some(params),
    );
    Ok(Curve::from(made.map_err(GeodesicError::Kernel)?))
}

/// Where a fit is measured, on each span between its stations ([`fitted`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Read {
    /// At the middle.
    Middles,
    /// At the middle and both quarter points.
    Quarters,
}

/// The parameters of `count` stations evenly spread over `ivl`, its ends included: where
/// [`geodesic_offset`] shoots its geodesics.
#[allow(clippy::cast_precision_loss)] // at most MAX_STATIONS
fn station_params(ivl: &Extent1d, count: usize) -> Vec<f64> {
    let steps = count.saturating_sub(1) as f64;
    (0..count).map(|i| ivl.evaluate(i as f64 / steps)).collect()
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
/// `read` on every span against `truth` there, the stations doubled from [`FIRST_STATIONS`] while
/// the worst is past `tolerance` (at most [`MAX_STATIONS`]): the one fit [`geodesic_offset`],
/// [`geodesic_offset_to_quarters`], [`geodesic_from`] and [`geodesic_arc`] make. (The quarter
/// points are read once the middles are within it, or no more stations are to come.)
fn fitted(
    k: &Kernel,
    mut stations: impl FnMut(usize) -> Result<(Vec<f64>, Vec<Point3>)>,
    mut truth: impl FnMut(f64) -> Result<Point3>,
    read: Read,
    tolerance: f64,
) -> Result<GeodesicOffset> {
    let mut count = FIRST_STATIONS;
    loop {
        let (params, points) = stations(count)?;
        let fit = spline_through(&params, &points)?;
        let mut worst = 0.0_f64;
        for (a, b) in params.iter().zip(params.iter().skip(1)) {
            let mid = 0.5 * (a + b);
            worst = worst.max(
                fit.evaluate_point(k, mid)
                    .map_err(GeodesicError::Kernel)?
                    .distance(truth(mid)?),
            );
        }
        if read == Read::Quarters && (worst <= tolerance || count >= MAX_STATIONS) {
            worst = worst.max(gap_at_quarters(k, &fit, &params, &mut truth)?);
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
    lines: KnotLines,
) -> Result<(Point3, Vec3)> {
    if !t.is_finite() {
        return Err(invalid("a parameter of the curve finite"));
    }
    Shoot::new(k, surface, domain, Some(curve), distance, side, tolerance)?
        .reading(lines)
        .end_at(t)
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
    lines: KnotLines,
) -> Result<GeodesicOffset> {
    let shoot = Shoot::new(k, surface, domain, None, length, Side::Left, tolerance)?.reading(lines);
    from_point(&shoot, from, direction, tolerance)
}

/// [`geodesic_from`] by `shoot`, made for no curve and the length asked.
///
/// # Errors
/// As [`geodesic_from`].
pub(crate) fn from_point(
    shoot: &Shoot<'_>,
    from: Point3,
    direction: Vec3,
    tolerance: f64,
) -> Result<GeodesicOffset> {
    let (k, length) = (shoot.k, shoot.distance);
    let foot = shoot
        .surface
        .drop_point::<NoObject>(k, from, shoot.domain, &DropPointOptions::default())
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
    // stopped at a side of the box
    let at = |s: f64| -> Result<(Point3, Option<f64>)> {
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
    // it runs at least half the length asked (each run halves the length at least)
    let mut ask = length;
    let mut stopped = at(ask)?.1;
    let mut run = stopped.unwrap_or(ask);
    for _ in 0..EXIT_HALVINGS {
        if !(stopped.is_some() && run < 0.5 * ask) {
            break;
        }
        ask = 2.0 * run;
        stopped = at(ask)?.1;
        run = stopped.unwrap_or(ask);
    }
    // stopped at a side within the settling of its start (a geodesic that ran all its length,
    // however short, did not leave)
    #[allow(clippy::neg_cmp_op_on_partial_ord)] // refuses NaN too
    if !(run > 0.0) || (stopped.is_some() && run <= shoot.settle) {
        return Err(invalid(
            "a geodesic leaving the parameter box at its start: it starts on a side moving out across it",
        ));
    }
    // a station short of the side by no more than the settling is on the geodesic to it
    let on = |s: f64| -> Result<Point3> {
        let (p, stopped) = at(s)?;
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
            Ok((params, points))
        },
        &on,
        Read::Middles,
        tolerance,
    )
}

/// The curve on `shoot`'s surface that leaves `from` (its foot) along `direction` and keeps the angle
/// it has there to the parameter lines along which `across` changes, until `across` is `to`: a
/// parameter line itself where the direction is that line's, on a cylinder a helix, on a sphere a
/// rhumb line. Unlike a geodesic it never turns back from the lines it crosses, so it comes to any
/// line `across` = `to` the surface reaches. Whatever the speed of the parameters, a knot line
/// included, it turns nowhere the surface does not.
///
/// The rate of the other parameter by `across` is integrated by the classical Runge-Kutta rule, cut at
/// the knot lines of both, once along all the stations, in twice as many steps until every one of them
/// settles as a geodesic's end does. (Where a knot line of `across` lies is known; where the curve
/// comes to one of the other parameter, as to a joint of a cylinder's circle, is searched for within
/// the step that crosses it: [`meets`].) The curve is fitted as a geodesic is, on the length run from
/// 0: by how far `across` has changed it would be no smoother than the parameters are, and across a
/// knot line where their speed bends the fit would gain only by the square of the stations' spacing.
/// The stations are even in `across`, and measured at the one between each two.
///
/// # Errors
/// `InvalidInput` for a point with no foot, a direction that does not run towards `to` or lies
/// along the other parameter lines on the way, a surface singular there; [`Overrun::Leaves`] past
/// the box; `NotConverged` where an end does not settle; those of the fit.
pub(crate) fn at_constant_angle(
    shoot: &Shoot<'_>,
    from: Point3,
    direction: Vec3,
    across: SurfParamType,
    to: f64,
    tolerance: f64,
) -> Result<GeodesicOffset> {
    let k = shoot.k;
    let foot = shoot
        .surface
        .drop_point::<NoObject>(k, from, shoot.domain, &DropPointOptions::default())
        .map_err(GeodesicError::Kernel)?;
    if !foot.success {
        return Err(invalid("a start with no foot on the surface"));
    }
    let on_u = across == SurfParamType::U;
    let (start, other) = if on_u {
        (foot.result_uv.x, foot.result_uv.y)
    } else {
        (foot.result_uv.y, foot.result_uv.x)
    };
    // the knots of `across`, and those of the other parameter with its period
    let (knots, (others, period)) = if on_u {
        (&shoot.knots.0, (&shoot.knots.1, shoot.periods.1))
    } else {
        (&shoot.knots.1, (&shoot.knots.0, shoot.periods.0))
    };
    let length = (to - start).abs();
    if !(length.is_finite() && length > 0.0) {
        return Err(invalid("a parameter line the start lies on"));
    }
    let sign = if to > start { 1.0 } else { -1.0 };
    // the unit direction of the lines crossed, towards `to`, and the one square to it, at `x` of
    // `across` and `y` of the other, read on the span ahead or the one behind, and on the span `y`
    // runs into moving by `toward`
    let frame = |x: f64, y: f64, ahead: bool, toward: f64| -> Result<(Derivs, Vec3, Vec3)> {
        let way = if ahead { sign } else { -sign };
        let (uv, way) = if on_u {
            (Point2::new(x, y), (way, toward))
        } else {
            (Point2::new(y, x), (toward, way))
        };
        let d = shoot.derivs(shoot.inside(uv).ok_or_else(leaves)?, way)?;
        let singular = |_| invalid("a surface singular on the way");
        let n = d.su.cross(d.sv).unitize().map_err(singular)?;
        let e = if on_u { d.su } else { d.sv };
        let e = (e * sign).unitize().map_err(singular)?;
        Ok((d, e, n.cross(e)))
    };
    let (first, e, f) = frame(start, other, true, 0.0)?;
    let (with, square) = (direction.dot(e), direction.dot(f));
    if !(with.is_finite() && square.is_finite() && with > 0.0) {
        return Err(invalid("a direction that does not run towards the line"));
    }
    // how fast the other parameter changes, and the length of the curve grows, as `across` changes
    let rate = |t: f64, y: f64, ahead: bool, toward: f64| -> Result<[f64; 2]> {
        let (d, e, f) = frame(start + sign * t, y, ahead, toward)?;
        let (a, b) = Shoot::parameter_direction(&d, e * with + f * square)?;
        let (along, beside) = if on_u { (a, b) } else { (b, a) };
        #[allow(clippy::neg_cmp_op_on_partial_ord)] // refuses NaN too
        if !(along * sign > 0.0) {
            return Err(invalid(
                "a direction along the parameter lines it is to come to",
            ));
        }
        Ok([beside / (along * sign), 1.0 / (along * sign)])
    };
    let mut cuts: Vec<f64> = knots
        .iter()
        .map(|kn| (kn - start) * sign)
        .filter(|t| *t > CUT_MARGIN * length && *t < length)
        .collect();
    cuts.sort_by(f64::total_cmp);
    // one step of `h` from `y` at `t`, `y` moving by `toward`: its end, the length it runs and the rate
    // of `y` at its end. A stage past `line`, the knot line of `y` the step is cut at, is read on it,
    // on the step's side.
    let step = |t: f64, y: f64, h: f64, toward: f64, line: Option<f64>| -> Result<[f64; 3]> {
        let read = |t: f64, at: f64, ahead: bool| match line {
            Some(line) if (at - line) * toward >= 0.0 => rate(t, line, ahead, -toward),
            _ => rate(t, at, ahead, toward),
        };
        let [k1, l1] = rate(t, y, true, toward)?;
        let [k2, l2] = read(t + 0.5 * h, y + 0.5 * h * k1, true)?;
        let [k3, l3] = read(t + 0.5 * h, y + 0.5 * h * k2, true)?;
        // (the last step's end is the knot line, read from this side of it)
        let [k4, l4] = read(t + h, y + h * k3, false)?;
        let mean = |a: f64, b: f64, c: f64, d: f64| h / 6.0 * (a + 2.0 * b + 2.0 * c + d);
        Ok([y + mean(k1, k2, k3, k4), mean(l1, l2, l3, l4), k4])
    };
    let [setting_out, _] = rate(0.0, other, true, 0.0)?;
    // the length run and the point where `across` has changed by each of `marks` (growing, from past
    // 0), in `steps` steps from each to the next, or to a knot line of `across` between them
    let march = |marks: &[f64], steps: usize| -> Result<Vec<(f64, Point3)>> {
        let (mut y, mut toward, mut ran, mut at) = (other, setting_out, 0.0, 0.0);
        // past so many cuts a step is taken whole: it then differs from the finer steps, and the
        // doubling goes on
        let mut most = steps.saturating_mul(marks.len()).saturating_mul(MAX_CUTS);
        let mut out = Vec::new();
        for &mark in marks {
            let from = at;
            for end in cuts
                .iter()
                .copied()
                .filter(|cut| *cut > from && *cut < mark)
                .chain(std::iter::once(mark))
            {
                #[allow(clippy::cast_precision_loss)] // at most MAX_STEPS
                let h = (end - at) / steps as f64;
                for i in 0..steps {
                    #[allow(clippy::cast_precision_loss)] // at most MAX_STEPS
                    let mut x = at + h * i as f64;
                    let mut left = h;
                    while left > CUT_MARGIN * h {
                        shoot.poll()?;
                        y = onto_line(y, toward, others, period);
                        let [end, long, turned] = step(x, y, left, toward, None)?;
                        let same = rounding(y, others, period);
                        let knot = if most == 0 {
                            None
                        } else {
                            knot_ahead(y, end, 1.0, (0.0, same), others, period)?
                        };
                        let met = match knot {
                            Some((f, line)) => {
                                let way = line - y;
                                let to = |cut: f64| -> Result<Option<[f64; 4]>> {
                                    let [y, long, rate] = step(x, y, cut, way, Some(line))?;
                                    Ok(Some([y, long, rate, 0.0]))
                                };
                                let line = Line {
                                    axis: 0,
                                    from: y,
                                    at: line,
                                    same,
                                };
                                meets(to, line, f * left, left, false)?
                                    .map(|(cut, [_, long, ..])| (cut, long, line.at))
                            }
                            None => None,
                        };
                        let Some((cut, long, line)) = met else {
                            (y, toward) = (end, turned);
                            ran += long;
                            break;
                        };
                        most -= 1;
                        toward = line - y;
                        y = line;
                        ran += long;
                        x += cut;
                        left -= cut;
                    }
                }
                at = end;
            }
            out.push((ran, frame(start + sign * mark, y, false, 0.0)?.0.p));
        }
        Ok(out)
    };
    let settled = |marks: &[f64]| -> Result<Vec<(f64, Point3)>> {
        let mut steps = 1;
        let mut last = march(marks, steps)?;
        while steps * marks.len() < MAX_STEPS {
            steps *= 2;
            let next = march(marks, steps)?;
            let near = |((s, p), (t, q)): (&(f64, Point3), &(f64, Point3))| {
                (s - t).abs() <= shoot.settle && p.distance(*q) <= shoot.settle
            };
            if last.iter().zip(&next).all(near) {
                return Ok(next);
            }
            last = next;
        }
        Err(GeodesicError::Kernel(SolidError::NotConverged {
            operation: OP,
            iterations: u32::try_from(MAX_STEPS).unwrap_or(u32::MAX),
        }))
    };
    let mut count = FIRST_STATIONS;
    loop {
        // the stations, and one to measure at between each two
        let marks = station_params(&Extent1d::from_raw(0.0, length), 2 * count - 1);
        let mut read = vec![(0.0, first.p)];
        read.extend(settled(marks.get(1..).unwrap_or_default())?);
        let (params, points): (Vec<f64>, Vec<Point3>) = read.iter().copied().step_by(2).unzip();
        let curve = spline_through(&params, &points)?;
        let mut worst = 0.0_f64;
        for (s, p) in read.iter().skip(1).step_by(2) {
            let on = curve.evaluate_point(k, *s).map_err(GeodesicError::Kernel)?;
            worst = worst.max(on.distance(*p));
        }
        if worst <= tolerance || count >= MAX_STATIONS {
            return Ok(GeodesicOffset {
                curve,
                worst,
                stations: count,
            });
        }
        count = (2 * count - 1).min(MAX_STATIONS);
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
    lines: KnotLines,
) -> Result<GeodesicOffset> {
    let shoot = Shoot::new(k, surface, domain, None, radius, Side::Left, tolerance)?.reading(lines);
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
            Ok((params, points))
        },
        &end,
        Read::Middles,
        tolerance,
    )
}

/// The most whole periods a periodic parameter's way may lie from a knot (2^20): past it a
/// knot's copy `kn + m * period` is no longer resolved well (and at 2^53 periods `m + 1` is `m`),
/// so the lookup refuses the way rather than cut on the wrong copy.
const MAX_TURNS: f64 = 1_048_576.0;

/// The copies of one knot looked at from `x0` on, the one at or behind `x0` included: the first
/// ahead of the line `x0` is on is the knot's first crossing.
const KNOT_COPIES: u32 = 4;

/// How far apart a parameter at `x` and a knot line of `knots` may lie by rounding alone: the
/// spacing of the numbers a parameter there is worked out from (as large as `x` or the largest
/// knot, whichever is larger; not `x`'s own spacing, which vanishes beside a knot at 0),
/// [`ROUNDINGS`] times. Where a knot is so far off that this is no small part of the spans at the
/// line nearest `x` (more than [`CUT_MARGIN`] of the shorter), it is that part, or the roundings
/// of numbers as large as `x` and that line where that is more: a distant knot does not make a
/// short span a rounding wide, neither one `x` lies in nor one it is on the end of.
fn rounding(x: f64, knots: &[f64], period: f64) -> f64 {
    // on a periodic parameter, a knot's copies either side of `from`
    let copies = |kn: f64, from: f64| {
        if period > 0.0 {
            let turns = (from - kn) / period;
            [kn + turns.floor() * period, kn + turns.ceil() * period]
        } else {
            [kn, kn]
        }
    };
    let (mut largest, mut line) = (x.abs(), f64::INFINITY);
    for &kn in knots {
        largest = largest.max(kn.abs());
        for at in copies(kn, x) {
            if (at - x).abs() < (line - x).abs() {
                line = at;
            }
        }
    }
    let whole = ROUNDINGS * f64::EPSILON * largest;
    if !line.is_finite() {
        return whole;
    }
    let mut span = if period > 0.0 { period } else { f64::INFINITY };
    for &kn in knots {
        for at in copies(kn, line) {
            // rounding leaves a seam's end and its other end's copy apart: they are one line
            let one = ROUNDINGS * f64::EPSILON * line.abs().max(at.abs()).max(period);
            let gap = (at - line).abs();
            if gap > one {
                span = span.min(gap);
            }
        }
    }
    let near = (CUT_MARGIN * span).max(ROUNDINGS * f64::EPSILON * x.abs().max(line.abs()));
    whole.min(near)
}

/// The fraction of the way from `x0` to `x1` (more than `least`, up to `reach` times the way)
/// where the first of `knots` farther than `same` from `x0` lies, and its value there: on a
/// periodic parameter (`period` more than 0) the knots' copies a whole period on count too, each
/// knot's copies taken from `x0` on in the direction of travel.
///
/// # Errors
/// `InvalidInput` on a periodic parameter whose way lies more than [`MAX_TURNS`] periods from a
/// knot (a geodesic winding that often round the surface).
fn knot_ahead(
    x0: f64,
    x1: f64,
    reach: f64,
    (least, same): (f64, f64),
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
        let ahead = f > least && (at - x0).abs() > same;
        if ahead && f <= reach && best.is_none_or(|(b, _)| f < b) {
            best = Some((f, at));
        }
        ahead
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

/// `x`, moving at `rate`, put on the knot line it is moving towards where it lies within
/// [`rounding`] of one (on the farthest on, where rounding leaves two apart: a seam's end and its
/// other end's copy): the step from there reads the span it runs into, not the last rounding of
/// the span behind. A parameter moving away from a line, or along it, is past it or beside it
/// already and is left alone: the steps of a geodesic that leaves a line slowly are not undone.
fn onto_line(x: f64, rate: f64, knots: &[f64], period: f64) -> f64 {
    let mut on = x;
    if !x.is_finite() {
        return on;
    }
    let same = rounding(x, knots, period);
    for &kn in knots {
        let at = if period > 0.0 {
            kn + ((x - kn) / period).round() * period
        } else {
            kn
        };
        if (at - x).abs() <= same && (at - x) * rate > 0.0 && (at - x).abs() > (on - x).abs() {
            on = at;
        }
    }
    on
}

/// A knot line a step may meet: the parameter across it (0: u, 1: v), that parameter's value at
/// the step's start and on the line, and how far off the line it is still on it ([`rounding`]).
#[derive(Clone, Copy)]
struct Line {
    axis: usize,
    from: f64,
    at: f64,
    same: f64,
}

/// The length at which a step (`step`: its end state by its length, `None` where a stage runs
/// out of the box) meets `line`, and its end state there: looked for from `first` on, and only
/// between the step's start and `far`. Newton's rule on the parameter across the line, its rate
/// the state's own (du/ds, dv/ds), is kept between the longest length found short of the line and
/// the shortest found past it, and halves between them where it would leave them (a geodesic
/// running along the line, whose rate across it is a rounding off zero and can point either way)
/// or has not landed in [`NEWTON_CUTS`]. `None` where a length tried runs out of the box, or
/// where the step does not meet the line by `far`: it was looked for past the step's own end
/// (`beyond`), where only the step's straight way says it goes, and turns back before it. The
/// step is then taken whole; one that crossed the line uncut differs from the finer steps, and
/// the doubling goes on.
fn meets(
    step: impl Fn(f64) -> Result<Option<[f64; 4]>>,
    line: Line,
    first: f64,
    far: f64,
    beyond: bool,
) -> Result<Option<(f64, [f64; 4])>> {
    // how far the state still has to go, and whether it is short of the line
    let to_go = |s: &[f64; 4]| line.at - s.get(line.axis).copied().unwrap_or(f64::NAN);
    let short = |gap: f64| gap * (line.at - line.from) > 0.0;
    let mut cut = first.min(far);
    let Some(mut part) = step(cut)? else {
        return Ok(None);
    };
    if beyond && short(to_go(&part)) && to_go(&part).abs() > line.same {
        let Some(end) = step(far)? else {
            return Ok(None);
        };
        if short(to_go(&end)) && to_go(&end).abs() > line.same {
            return Ok(None);
        }
    }
    let (mut before, mut past) = (0.0, far);
    for i in 0..MOST_CUTS {
        let gap = to_go(&part);
        if gap.abs() <= line.same {
            break;
        }
        if short(gap) {
            before = cut;
        } else {
            past = cut;
        }
        let newton = cut + gap / part.get(line.axis + 2).copied().unwrap_or(f64::NAN);
        let next = if i < NEWTON_CUTS && newton > before && newton < past {
            newton
        } else {
            0.5 * (before + past)
        };
        if !(next > before && next < past) {
            break;
        }
        cut = next;
        let Some(end) = step(cut)? else {
            return Ok(None);
        };
        part = end;
    }
    Ok(Some((cut, part)))
}

/// One offset's geodesics: what each shot needs.
pub(crate) struct Shoot<'a> {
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
    /// How the knot lines beside a step's start are read.
    lines: KnotLines,
    /// The step in the surface's parameters that every point of the curve moves by instead of
    /// along its geodesic, if any ([`Shoot::stepping`]).
    step: Option<(f64, f64)>,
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
    /// each settled to a tenth of `tolerance`, a knot line it starts on met ([`KnotLines::Met`]).
    pub(crate) fn new(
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
            lines: KnotLines::Met,
            step: None,
        };
        Ok(shoot)
    }

    /// These geodesics, the knot lines beside a step's start read as `lines` says.
    pub(crate) fn reading(self, lines: KnotLines) -> Self {
        Self { lines, ..self }
    }

    /// These, every point of the curve moved by the one `step` of the surface's parameters rather
    /// than along its geodesic: the curve carried along the surface's parameter lines, by a length
    /// that differs from line to line as the surface's speed along them does. The step has to leave
    /// the curve to the side asked at every point of it. `None`: the geodesics.
    pub(crate) fn stepping(self, step: Option<(f64, f64)>) -> Self {
        Self { step, ..self }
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
    /// step from state `from`; `None` where the state lies outside the box. A step lives in one
    /// span (it is cut at knot lines): a stage rounded past a knot line from `from` is read on
    /// the line, on `from`'s side.
    fn rate(&self, s: [f64; 4], from: [f64; 4]) -> Result<Option<[f64; 4]>> {
        let [u, v, a, b] = s;
        let read = |x: f64, x0: f64, velocity: f64, knots: &[f64], period: f64| -> Result<_> {
            let same = self.same(x0, knots, period);
            Ok(knot_ahead(x0, x, 1.0, (CUT_MARGIN, same), knots, period)?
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
            s = self.on_lines(s);
            // on a side of the box, moving out: a geodesic from a point leaves the surface here
            // (moving out slower, its step holds it on the side: [`Shoot::held`])
            if self.stops_at_sides() && self.leaving(s, left)? {
                return self.stopped(s, ran);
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
            // where the step meets the first knot line on its way: within the step, whose end is
            // past the line, or up to half of one on
            let reach = (left / hh).min(1.5);
            let knot = self.first_knot(s, next, reach)?;
            let met = match self.lines {
                KnotLines::Met => match knot {
                    Some((f, line)) => {
                        let beyond = f > 1.0;
                        let far = if beyond { reach * hh } else { hh };
                        meets(|cut| step(s, cut), line, f * hh, far, beyond)?
                            .map(|(cut, part)| (cut, part, line))
                    }
                    None => None,
                },
                KnotLines::PassedBy => {
                    let mut knot = knot;
                    if out {
                        // the side the step runs out across, where it comes before the first
                        // knot: one nearer than the knots' margin (a sliver of a long step) is
                        // still cut at, as only a state on the side moving out ends the geodesic
                        if let Some(side) = self.side_on_way(s, next) {
                            if knot.is_none_or(|(f, _)| side.0 < f) {
                                knot = Some(side);
                            }
                        }
                    }
                    match knot {
                        Some((f, line)) => {
                            // Newton's rule on the parameter along the geodesic, its rate the
                            // state's own (du/ds, dv/ds)
                            let mut cut = (f * hh).min(left);
                            let mut part = step(s, cut)?.ok_or_else(leaves)?;
                            for _ in 0..PASSED_BY_CUTS {
                                let (Some(x), Some(rate)) =
                                    (part.get(line.axis), part.get(line.axis + 2))
                                else {
                                    break;
                                };
                                let fix = (line.at - x) / rate;
                                if !fix.is_finite() || fix == 0.0 {
                                    break;
                                }
                                cut = (cut + fix).max(0.0).min(left);
                                part = step(s, cut)?.ok_or_else(leaves)?;
                            }
                            Some((cut, part, line))
                        }
                        None => None,
                    }
                }
            };
            if let Some((cut, part, line)) = met {
                s = part;
                if let Some(x) = s.get_mut(line.axis) {
                    *x = line.at;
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
            if self.stops_at_sides() && self.leaving(s, left)? {
                return self.stopped(s, ran);
            }
            s = step(s, left)?.ok_or_else(leaves)?;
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

    /// How far apart a parameter at `x` and a knot line may lie and be one: its own rounding
    /// ([`rounding`]), or nothing where the lines beside a start are passed by.
    fn same(&self, x: f64, knots: &[f64], period: f64) -> f64 {
        match self.lines {
            KnotLines::Met => rounding(x, knots, period),
            KnotLines::PassedBy => 0.0,
        }
    }

    /// State `s` with each parameter within its own rounding of a knot line it is moving towards
    /// put on that line ([`onto_line`]); as it is where the lines beside a start are passed by.
    fn on_lines(&self, s: [f64; 4]) -> [f64; 4] {
        if self.lines == KnotLines::PassedBy {
            return s;
        }
        let [u, v, a, b] = s;
        [
            onto_line(u, a, &self.knots.0, self.periods.0),
            onto_line(v, b, &self.knots.1, self.periods.1),
            a,
            b,
        ]
    }

    /// The fraction of the way from state `s` to state `next` (by the parameters, linearly, at
    /// most the whole way, more than 0) where it first meets a side of the box that is not a
    /// periodic seam, moving out across it, and that side: the side a step whose stage ran out of
    /// the box crosses, however near `s` (the knots' [`CUT_MARGIN`] not applied).
    fn side_on_way(&self, s: [f64; 4], next: [f64; 4]) -> Option<(f64, Line)> {
        let [u0, v0, _, _] = s;
        let [u1, v1, _, _] = next;
        let side = |axis, x0: f64, x1: f64, ivl: Extent1d, period: f64| -> Option<(f64, Line)> {
            let dx = x1 - x0;
            if period > 0.0 || dx == 0.0 || !dx.is_finite() {
                return None;
            }
            let at = if dx > 0.0 { ivl.max() } else { ivl.min() };
            let f = (at - x0) / dx;
            let line = Line {
                axis,
                from: x0,
                at,
                same: 0.0,
            };
            (f > 0.0 && f <= 1.0).then_some((f, line))
        };
        let u = side(0, u0, u1, self.domain.u_interval(), self.periods.0);
        let v = side(1, v0, v1, self.domain.v_interval(), self.periods.1);
        match (u, v) {
            (Some(a), Some(b)) => Some(if b.0 < a.0 { b } else { a }),
            (a, b) => a.or(b),
        }
    }

    /// The fraction of the way from state `s` to state `next` (by the parameters, linearly, up
    /// to `reach` times the way) where the first knot line after `s` lies, if any, and that line
    /// (a periodic surface's knot a whole period on as needed); refused as [`knot_ahead`]
    /// refuses.
    fn first_knot(&self, s: [f64; 4], next: [f64; 4], reach: f64) -> Result<Option<(f64, Line)>> {
        let [u0, v0, _, _] = s;
        let [u1, v1, _, _] = next;
        let least = match self.lines {
            KnotLines::Met => 0.0,
            KnotLines::PassedBy => CUT_MARGIN,
        };
        let first = |axis, from, to, knots: &[f64], period| -> Result<Option<(f64, Line)>> {
            let same = self.same(from, knots, period);
            let met = knot_ahead(from, to, reach, (least, same), knots, period)?;
            Ok(met.map(|(f, at)| {
                let line = Line {
                    axis,
                    from,
                    at,
                    same,
                };
                (f, line)
            }))
        };
        let u = first(0, u0, u1, &self.knots.0, self.periods.0)?;
        let v = first(1, v0, v1, &self.knots.1, self.periods.1)?;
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
    ///
    /// With a step ([`Shoot::stepping`]) the point the step takes the curve's to, and the curve's
    /// tangent there by the same parameters: refused where the step does not leave the curve to the
    /// side asked, or leaves the box.
    pub(crate) fn end_at(&self, t: f64) -> Result<(Point3, Vec3)> {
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
        if let Some((du, dv)) = self.step {
            #[allow(clippy::neg_cmp_op_on_partial_ord)] // refuses NaN too
            if !((d.su * du + d.sv * dv).dot(w) > 0.0) {
                return Err(invalid(
                    "a curve that runs across the parameter lines it is carried along the other way",
                ));
            }
            let to = self
                .inside(Point2::new(uv.x + du, uv.y + dv))
                .ok_or_else(leaves)?;
            let (a, b) = Self::parameter_direction(&d, along)?;
            // read on the spans the step arrives from
            let end = self.derivs(to, (-du, -dv))?;
            let carried = (end.su * a + end.sv * b)
                .unitize()
                .map_err(|_| invalid("a surface singular on the offset's way"))?;
            return Ok((end.p, carried));
        }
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
