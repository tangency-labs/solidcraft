//! Equation curves (#8352): the points of a sketch curve worked out from its formulas over the
//! design's parameters. The formulas are evaluated at evenly spaced values of the curve's
//! variable; the sketch draws a cubic fit spline through those points. How many points: as many
//! as it takes for the spline to stay within the curve's tolerance of the formulas, checked
//! between the points and over the whole of each stretch ([`stray`]), up to the most a spline takes. When the parameters change, a plane
//! curve's same number of points is placed again (`Document::apply_equation_values`), before
//! every solve; so are a 3D curve's, unless they no longer keep it within its tolerance: then
//! it is fitted again as a new curve is, unless a 3D constraint, a feature or another sketch
//! names one of its fit points.
//!
//! A `z` formula (#12662) gives a 3D curve: the sketch keeps it as a drawn 3D curve (a wire),
//! whose smooth spline is the centripetal Catmull–Rom curve through the points, so the same
//! point count and tolerance rule applies to it ([`sample3`], [`fit3`]).
//!
//! In cylindrical or spherical coordinates (#35574) the formulas give distances and angles, and
//! each point is worked out from them ([`position`]).

use cad_geom::det::DetMath;
use cad_geom::label_place::polar;
use solidcraft_geom::prelude::*;
use std::collections::BTreeMap;

use cad_values::Vec2;
use cad_values::Vec3;
use solidcraft_geom::catmull_rom;
use solidcraft_sketch::{
    Coordinates, EquationCurve, MAX_COORD, MAX_EQUATION_TEXT, MAX_SPLINE_POINTS, Sketch, VariableUnit, bezier_distance, bezier_distance3,
    fit_beziers_mode,
};

use crate::expr::{self, Defaults, Kind, Spread, Value};
use crate::{DocError, Result};

/// The tolerance a new equation curve gets (mm).
pub const DEFAULT_TOLERANCE: f64 = 0.01;
/// The tightest and loosest tolerances (mm).
pub const MIN_TOLERANCE: f64 = 1e-4;
pub const MAX_TOLERANCE: f64 = 10.0;
/// The fewest points a fit starts from.
const FIRST_COUNT: usize = 9;
/// The widest range of the variable.
const MAX_RANGE: f64 = 1e6;
/// How many times the point count is raised before the fit gives up.
const MAX_ROUNDS: usize = 12;

/// An equation curve's points and how well the spline through them follows the formulas.
#[derive(Clone, Debug, PartialEq)]
pub struct EquationFit {
    /// The spline's points in order; a closed curve's last point is its first one again.
    pub points: Vec<Vec2>,
    /// The curve ends where it starts: the spline closes smoothly there.
    pub closed: bool,
    /// The largest distance (mm) found between the spline and the formulas.
    pub deviation: f64,
}

/// A 3D equation curve's points (#12662) and how well the 3D spline through them follows the
/// formulas.
#[derive(Clone, Debug, PartialEq)]
pub struct EquationFit3 {
    /// The drawn 3D curve's fit points in order; a closed curve's last point is its first again.
    pub points: Vec<Vec3>,
    /// The curve ends where it starts: the spline closes smoothly there.
    pub closed: bool,
    /// The largest distance (mm) found between the spline and the formulas.
    pub deviation: f64,
}

/// Why a range cannot give the variable its unit (#9333): a length and an angle have no unit in
/// common, and two plain numbers have none to give.
const RANGE_UNIT_REFUSED: &str =
    "with the variable in its range's unit, start and end must both be lengths, or one a length and the other a plain number";

/// How bare numbers read in the formulas: lengths in the design's unit (areas and volumes in its
/// square and cube), and angles in degrees, as everywhere else in the expression language (#19630). A curve saved before that reads
/// radians still: its `radians_trig` mark, set as the design opens, keeps its angles as they
/// were, so an older design keeps its curves.
fn defaults(vals: &BTreeMap<String, Value>, radians_trig: bool) -> Defaults {
    let len = vals.get(crate::eval::DESIGN_LEN).map(|v| v.v).filter(|v| v.is_finite() && *v > 0.0).unwrap_or(1.0);
    let mut d = Defaults::for_unit("", len);
    if radians_trig {
        d.ang = 1.0;
    }
    d
}

/// How bare numbers read in `eq`: [`defaults`] of the design, but in the curve's own unit when
/// it was brought from a design in another one (`EquationCurve::units`).
fn curve_defaults(vals: &BTreeMap<String, Value>, eq: &EquationCurve) -> Defaults {
    let mut d = defaults(vals, eq.radians_trig);
    if let Some((Kind::Length, len)) = eq.units.as_deref().and_then(expr::unit_info) {
        d = Defaults { ang: d.ang, ..Defaults::for_unit("", len) };
    }
    d
}

fn checked_text<'a>(what: &str, e: &'a str) -> Result<&'a str> {
    let e = e.trim();
    if e.is_empty() {
        return Err(DocError::Invalid(format!("{what} is empty")));
    }
    if e.chars().count() > MAX_EQUATION_TEXT {
        return Err(DocError::Invalid(format!("{what} is longer than {MAX_EQUATION_TEXT} characters")));
    }
    Ok(e)
}

/// The variable as the formulas see it, where it is `at` (a number, or the design's unit).
fn variable_value(eq: &EquationCurve, at: f64, d: Defaults) -> Value {
    match eq.variable_unit {
        VariableUnit::Number => Value::num(at),
        VariableUnit::Range => Value::length(at * d.len),
    }
}

/// The value of `eq`'s formula `e`, the one for coordinate `index`, where the variable is `at`: a
/// length in mm, or an angle in radians. The variable hides a parameter of its name.
fn coordinate(vals: &BTreeMap<String, Value>, eq: &EquationCurve, index: usize, e: &str, at: Value, d: Defaults) -> Result<f64> {
    let kind = if eq.coordinates.angles().get(index) == Some(&true) { Kind::Angle } else { Kind::Length };
    let name = eq.coordinates.names().get(index).copied().unwrap_or_default();
    formula(vals, e, eq.variable(), at, kind, d).map_err(|e| DocError::Expr(format!("{name}: {e}")))
}

/// A formula's value (mm, or radians) where the variable is `at`, as `kind`.
fn formula(vals: &BTreeMap<String, Value>, e: &str, variable: &str, at: Value, kind: Kind, d: Defaults) -> Result<f64> {
    let lookup = |n: &str| {
        if n == variable { Ok(at) } else { vals.get(n).copied().ok_or_else(|| DocError::Expr(format!("unknown parameter `{n}`"))) }
    };
    let v = expr::eval_with_defaults(e, &lookup, d)?.to_kind_in(kind, d)?;
    if v.is_finite() && v.abs() < MAX_COORD { Ok(v) } else { Err(DocError::Expr("the curve goes out of range".into())) }
}

/// Read a range bound as a number, keeping its kind for range validation. A length is in the
/// design's unit. An angle that the expression yields gives its value in radians, as before;
/// the default angle unit affects evaluation, not this conversion to the variable's number.
fn range_end(vals: &BTreeMap<String, Value>, e: &str, d: Defaults) -> Result<(f64, Kind)> {
    let v = expr::eval_with_defaults(e, &|n| vals.get(n).copied().ok_or_else(|| DocError::Expr(format!("unknown parameter `{n}`"))), d)?;
    let (out, kind) = match v.kind() {
        Some(kind @ (Kind::Unitless | Kind::Angle)) => (v.v, kind),
        Some(Kind::Length) => (v.v / d.len, Kind::Length),
        Some(Kind::Mass | Kind::Volume | Kind::Area) | None => {
            return Err(DocError::Expr(format!("expected a number, an angle or a length, got {}", v.describe())));
        }
    };
    if out.is_finite() { Ok((out, kind)) } else { Err(DocError::Expr("not a finite number".into())) }
}

/// The variable's range, checked.
fn range(vals: &BTreeMap<String, Value>, eq: &EquationCurve, d: Defaults) -> Result<(f64, f64)> {
    let (a, start) = range_end(vals, checked_text("the start", &eq.start)?, d).map_err(|e| DocError::Expr(format!("start: {e}")))?;
    let (b, end) = range_end(vals, checked_text("the end", &eq.end)?, d).map_err(|e| DocError::Expr(format!("end: {e}")))?;
    // A plain number beside a length is in the design's unit, as `range_end` already reads it.
    if eq.variable_unit == VariableUnit::Range
        && !matches!((start, end), (Kind::Length, Kind::Length | Kind::Unitless) | (Kind::Unitless, Kind::Length))
    {
        return Err(DocError::Invalid(RANGE_UNIT_REFUSED.into()));
    }
    if (b - a).abs() <= 1e-12 * a.abs().max(b.abs()).max(1.0) {
        return Err(DocError::Invalid("the start and the end of the range must differ".into()));
    }
    if (b - a).abs() > MAX_RANGE {
        return Err(DocError::Invalid(format!("the range is wider than {MAX_RANGE}")));
    }
    Ok((a, b))
}

/// The curve's point where the variable is `at`.
fn point_at(vals: &BTreeMap<String, Value>, eq: &EquationCurve, at: f64, d: Defaults) -> Result<Vec2> {
    let value = variable_value(eq, at, d);
    let x = match &eq.x {
        Some(e) => coordinate(vals, eq, 0, e, value, d)?,
        // The explicit form: x is the variable, in the design's unit.
        None => {
            let x = at * d.len;
            if !(x.is_finite() && x.abs() < MAX_COORD) {
                return Err(DocError::Expr("the curve goes out of range".into()));
            }
            x
        }
    };
    let y = coordinate(vals, eq, 1, &eq.y, value, d)?;
    let p = position(eq.coordinates, [x, y, 0.0]);
    Ok(Vec2::new(p.x, p.y))
}

/// Where a point with these three coordinates is (mm, angles in radians).
fn position(coordinates: Coordinates, [a, b, c]: [f64; 3]) -> Vec3 {
    match coordinates {
        Coordinates::Cartesian => Vec3::new(a, b, c),
        Coordinates::Cylindrical => {
            let across = polar(b, a);
            Vec3::new(across.x, across.y, c)
        }
        // How high, and how far from the z axis; then where about it.
        Coordinates::Spherical => {
            let up = polar(b, a);
            let across = polar(c, up.y);
            Vec3::new(across.x, across.y, up.x)
        }
    }
}

/// The formulas' points at `count` evenly spaced values of the variable, from start to end.
fn samples(vals: &BTreeMap<String, Value>, eq: &EquationCurve, (a, b): (f64, f64), count: usize, d: Defaults) -> Result<Vec<Vec2>> {
    let last = count.saturating_sub(1).max(1) as f64;
    (0..count)
        .map(|i| {
            let at = a + (b - a) * (i as f64 / last);
            point_at(vals, eq, at, d).map_err(|e| DocError::Expr(format!("at {} = {}: {e}", eq.variable(), short(at))))
        })
        .collect()
}

/// A number short enough for a message.
fn short(v: f64) -> String {
    let s = format!("{v:.6}");
    s.trim_end_matches('0').trim_end_matches('.').to_string()
}

/// The size of the curve: the larger side of its box (for closing tolerances).
fn extent(points: &[Vec2]) -> f64 {
    let (mut lo, mut hi) = (Vec2::new(f64::INFINITY, f64::INFINITY), Vec2::new(f64::NEG_INFINITY, f64::NEG_INFINITY));
    for p in points {
        lo = Vec2::new(lo.x.min(p.x), lo.y.min(p.y));
        hi = Vec2::new(hi.x.max(p.x), hi.y.max(p.y));
    }
    (hi.x - lo.x).max(hi.y - lo.y).max(0.0)
}

/// Does a curve through these samples end where it starts?
fn closes(points: &[Vec2]) -> bool {
    match (points.first(), points.last()) {
        (Some(a), Some(b)) => points.len() >= 4 && a.dist(*b) <= 1e-7 * extent(points).max(1.0),
        _ => false,
    }
}

/// Refuse samples a spline cannot pass through: two in a row on the same spot, or all of them.
fn check_samples(points: &[Vec2], closed: bool) -> Result<()> {
    let size = extent(points);
    if size <= 1e-9 {
        return Err(DocError::Invalid("the formulas give the same point all along the range".into()));
    }
    let spans = if closed { points.len().saturating_sub(1) } else { points.len() };
    for w in points.windows(2).take(spans) {
        if let [p, q] = w
            && p.dist(*q) <= 1e-9 * size.max(1.0)
        {
            return Err(DocError::Invalid("the curve stands still between two of its points: narrow the range or use fewer points".into()));
        }
    }
    Ok(())
}

/// Distance from `q` to the cubic Bézier `b`, sampled finely.
/// How far the spline through `points` strays from the formulas: the largest distance from the
/// formulas' points to the spline's piece between two samples, a quarter, a half and three
/// quarters of the way along, and at one more place that moves by the golden ratio from span to
/// span. A wave in step with the samples is zero at the first three in every span, so the spline
/// through its zeros was taken for a flat line 1 mm off it (#10404); the fourth falls on a
/// different part of the wave in each span.
fn deviation(vals: &BTreeMap<String, Value>, eq: &EquationCurve, (a, b): (f64, f64), points: &[Vec2], closed: bool, d: Defaults) -> Result<f64> {
    const GOLDEN: f64 = 0.618_033_988_749_895;
    let pieces = fit_beziers_mode(points, closed).map_err(|e| DocError::Invalid(e.to_string()))?;
    let step = (b - a) / points.len().saturating_sub(1).max(1) as f64;
    let mut worst: f64 = 0.0;
    for (i, piece) in pieces.iter().enumerate() {
        let moving = ((i + 1) as f64 * GOLDEN).fract();
        for k in [0.25, 0.5, 0.75, moving] {
            let q = point_at(vals, eq, a + step * (i as f64 + k), d)?;
            worst = worst.max(bezier_distance(piece, q));
        }
    }
    Ok(worst)
}

/// The curve's 3D point where the variable is `at` (#12662), in the sketch's own 3D coordinates.
fn point_at3(vals: &BTreeMap<String, Value>, eq: &EquationCurve, at: f64, d: Defaults) -> Result<Vec3> {
    let (Some(x_expr), Some(z_expr)) = (&eq.x, &eq.z) else {
        return Err(DocError::Invalid("a 3D curve takes x(t), y(t) and z(t)".into()));
    };
    let value = variable_value(eq, at, d);
    let x = coordinate(vals, eq, 0, x_expr, value, d)?;
    let y = coordinate(vals, eq, 1, &eq.y, value, d)?;
    let z = coordinate(vals, eq, 2, z_expr, value, d)?;
    Ok(position(eq.coordinates, [x, y, z]))
}

/// The formulas' 3D points at `count` evenly spaced values of the variable, from start to end.
fn samples3(vals: &BTreeMap<String, Value>, eq: &EquationCurve, (a, b): (f64, f64), count: usize, d: Defaults) -> Result<Vec<Vec3>> {
    let last = count.saturating_sub(1).max(1) as f64;
    (0..count)
        .map(|i| {
            let at = a + (b - a) * (i as f64 / last);
            point_at3(vals, eq, at, d).map_err(|e| DocError::Expr(format!("at {} = {}: {e}", eq.variable(), short(at))))
        })
        .collect()
}

/// The size of a 3D curve: the larger side of its box (for closing tolerances).
fn extent3(points: &[Vec3]) -> f64 {
    let (mut lo, mut hi) =
        (Vec3::new(f64::INFINITY, f64::INFINITY, f64::INFINITY), Vec3::new(f64::NEG_INFINITY, f64::NEG_INFINITY, f64::NEG_INFINITY));
    for p in points {
        lo = Vec3::new(lo.x.min(p.x), lo.y.min(p.y), lo.z.min(p.z));
        hi = Vec3::new(hi.x.max(p.x), hi.y.max(p.y), hi.z.max(p.z));
    }
    (hi.x - lo.x).max(hi.y - lo.y).max(hi.z - lo.z).max(0.0)
}

/// Does a 3D curve through these samples end where it starts?
fn closes3(points: &[Vec3]) -> bool {
    match (points.first(), points.last()) {
        (Some(a), Some(b)) => points.len() >= 4 && a.dist(*b) <= 1e-7 * extent3(points).max(1.0),
        _ => false,
    }
}

/// Refuse 3D samples a spline cannot pass through: two in a row on the same spot, or all of them.
fn check_samples3(points: &[Vec3], closed: bool) -> Result<()> {
    let size = extent3(points);
    if size <= 1e-9 {
        return Err(DocError::Invalid("the formulas give the same point all along the range".into()));
    }
    let spans = if closed { points.len().saturating_sub(1) } else { points.len() };
    for w in points.windows(2).take(spans) {
        if let [p, q] = w
            && p.dist(*q) <= 1e-9 * size.max(1.0)
        {
            return Err(DocError::Invalid("the curve stands still between two of its points: narrow the range or use fewer points".into()));
        }
    }
    Ok(())
}

/// The pieces of the 3D spline through `points`, one between each two of them.
fn pieces3(points: &[Vec3]) -> Result<Vec<[Vec3; 4]>> {
    match points {
        [] | [_] => Ok(Vec::new()),
        // Two points: a straight curve, its one piece the line between them.
        [a, b] => Ok(vec![[*a, *a, *b, *b]]),
        _ => catmull_rom::beziers(points).ok_or_else(|| DocError::Invalid("the 3D curve's spline is not finite".into())),
    }
}

/// How far the 3D spline through `points` strays from the formulas: the largest distance from the
/// formulas' points a quarter, a half and three quarters of the way between two samples to the
/// spline's piece between them. The drawn curve's spline is the centripetal Catmull–Rom curve
/// through the points ([`solidcraft_geom::catmull_rom::beziers`]).
fn deviation3(vals: &BTreeMap<String, Value>, eq: &EquationCurve, (a, b): (f64, f64), points: &[Vec3], d: Defaults) -> Result<f64> {
    let pieces = pieces3(points)?;
    let step = (b - a) / points.len().saturating_sub(1).max(1) as f64;
    let mut worst: f64 = 0.0;
    for (i, piece) in pieces.iter().enumerate() {
        // Probes at fractions of a piece that the sample grid and the quarters never land on, so a
        // spline that swings out between two samples is measured, not passed (#12662).
        for k in [0.25, 0.382, 0.5, 0.618, 0.75] {
            let q = point_at3(vals, eq, a + step * (i as f64 + k), d)?;
            worst = worst.max(bezier_distance3(piece, q));
        }
    }
    Ok(worst)
}

/// How many places [`stray`] asks the formulas at, at most.
const MAX_PLACES: usize = 4_000;

/// The narrowest gap [`stray`] looks for in a formula (a root that may be of a number below 0),
/// as a share of the stretch between two samples. A narrower one draws nothing, and rounding makes
/// some: `sqrt(x ^ 2 - 2 * x + 1)` is refused beside 1, where it is 0. A formula with no value at
/// one place is asked this far to each side of it: `sin(x rad) / x` runs smoothly past 0.
const NARROWEST_GAP: f64 = 1e-6;

/// How near to a place where a formula may have no value [`stray`] takes a value that is off for
/// rounding, as a share of the stretch between two samples: `(1 - cos(x rad)) / x ^ 2` is a half
/// beside 0, but 0 where the cosine rounds to 1.
const NEAR_GAP: f64 = 1e-4;

/// A stretch of a span whose curve is not yet known to be near the spline: at most `bound` away.
struct Stretch {
    bound: f64,
    /// The formulas may be undefined somewhere in it.
    gaps: bool,
    span: usize,
    from: f64,
    to: f64,
}

impl Stretch {
    fn done(&self, tolerance: f64) -> bool {
        self.bound <= tolerance && !(self.gaps && self.to - self.from > NARROWEST_GAP)
    }
}

impl PartialEq for Stretch {
    fn eq(&self, other: &Self) -> bool {
        self.cmp(other).is_eq()
    }
}
impl Eq for Stretch {}
impl PartialOrd for Stretch {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}
impl Ord for Stretch {
    /// One that may have a gap first, then the one that can stray furthest, then the first along
    /// the curve.
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        self.gaps.cmp(&other.gaps).then(self.bound.total_cmp(&other.bound)).then(other.span.cmp(&self.span)).then(other.from.total_cmp(&self.from))
    }
}

/// Look for a place where the curve is further than `tolerance` from its spline, however narrow
/// the bump: the distance there, or the largest found. Samples step over a bump that lies between
/// them (#10404). Here each stretch of the curve is also bounded: the formulas are worked out over
/// all of it at once ([`expr::Spread`]), which gives a box the curve cannot leave. A stretch whose
/// box is all near the spline is done; the one that can stray furthest is halved and asked again.
/// It ends when nothing is left that could be outside the tolerance, or at [`MAX_PLACES`]: then
/// only a bump smaller than the boxes left, about a thousandth of the curve's length, is not seen.
/// The boxes hold the curve's own length too, so an ordinary curve ends there, and that is no
/// reason to refuse it. A stretch where a formula may be undefined is halved like the others, and
/// a place where it is undefined refuses the curve, unless it is defined close by on both sides
/// ([`NARROWEST_GAP`]): it is then asked there instead. Beside such a place ([`NEAR_GAP`]) a value
/// that is off by less than the curve's own size counts only if the curve strays further out as
/// well. A pole is off by more than that once the halving comes near it.
///
/// `spans`: how many pieces the spline has, one between each two samples. `at` gives the curve's
/// point at a place of the variable, `within` the box of its points between two and whether it may
/// have a gap there, and `distance` how far a point is from a piece. `size` is the curve's.
fn stray<const N: usize>(
    (a, b): (f64, f64),
    spans: usize,
    size: f64,
    tolerance: f64,
    at: impl Fn(f64) -> Result<[f64; N]>,
    within: impl Fn(f64, f64) -> Option<([(f64, f64); N], bool)>,
    distance: impl Fn(usize, [f64; N]) -> f64,
) -> Result<f64> {
    let step = (b - a) / spans.max(1) as f64;
    let place = |span: usize, k: f64| a + step * (span as f64 + k);
    let mut worst: f64 = 0.0;
    let ask = |span: usize, from: f64, to: f64| -> Result<(f64, Stretch)> {
        let known = within(place(span, from), place(span, to));
        let gaps = known.is_none_or(|(_, gaps)| gaps);
        let middle = 0.5 * (from + to);
        // The one that strays further of the places this far out on both sides, if both have a value.
        let beside = |out: f64| {
            let [p, q] = [middle - out, middle + out].map(|k| at(place(span, k.clamp(0.0, 1.0))).ok());
            let (p, q) = (p?, q?);
            Some(if distance(span, p) > distance(span, q) { p } else { q })
        };
        let mut q = match at(place(span, middle)) {
            Ok(q) => q,
            Err(undefined) => beside(NARROWEST_GAP).ok_or(undefined)?,
        };
        if (tolerance..=size).contains(&distance(span, q))
            && within(place(span, middle - NEAR_GAP), place(span, middle + NEAR_GAP)).is_none_or(|(_, gaps)| gaps)
            && let Some(p) = beside(NEAR_GAP).filter(|p| distance(span, *p) <= tolerance)
        {
            q = p;
        }
        let here = distance(span, q);
        let reach = known.map_or(f64::INFINITY, |(sides, _)| {
            sides.iter().zip(q).map(|((lo, hi), q)| (q - lo).max(hi - q).max(0.0)).fold(0.0, |sum: f64, side| sum.det_hypot(side))
        });
        let bound = here + reach;
        Ok((here, Stretch { bound: if bound.is_nan() { f64::INFINITY } else { bound }, gaps, span, from, to }))
    };
    let mut open = std::collections::BinaryHeap::new();
    let mut left = MAX_PLACES;
    for span in 0..spans {
        let (here, stretch) = ask(span, 0.0, 1.0)?;
        worst = worst.max(here);
        left = left.saturating_sub(1);
        if !stretch.done(tolerance) {
            open.push(stretch);
        }
    }
    while let Some(Stretch { span, from, to, .. }) = open.pop() {
        let middle = 0.5 * (from + to);
        // One place outside the tolerance settles it.
        if left < 2 || worst > tolerance {
            break;
        }
        // No number lies between its ends: every place in it has been asked. A jump that the
        // formulas make up for themselves (the angle of `atan2` where it turns over, under a
        // cosine) keeps its box however short the stretch is, and ends here.
        let t = place(span, middle);
        if t == place(span, from) || t == place(span, to) {
            continue;
        }
        left -= 2;
        for (from, to) in [(from, middle), (middle, to)] {
            let (here, stretch) = ask(span, from, to)?;
            worst = worst.max(here);
            if !stretch.done(tolerance) {
                open.push(stretch);
            }
        }
    }
    Ok(worst)
}

/// A formula's values (mm) while the variable is between `from` and `to`, and whether it may be
/// undefined somewhere there; none where nothing is known of it.
fn formula_within(vals: &BTreeMap<String, Value>, e: &str, variable: &str, (from, to): (Value, Value), d: Defaults) -> Option<((f64, f64), bool)> {
    let lookup = |n: &str| {
        if n == variable {
            Ok(Spread::between(from, to))
        } else {
            vals.get(n).copied().map(Spread::from).ok_or_else(|| DocError::Expr(format!("unknown parameter `{n}`")))
        }
    };
    let spread = expr::eval_spread(e, &lookup, d).ok()?;
    let side = |v: Value| v.to_kind_in(Kind::Length, d).ok();
    Some(((side(spread.lo)?, side(spread.hi)?), spread.gaps))
}

/// Check an equation's text and tolerance before any evaluation.
pub fn check(eq: &EquationCurve) -> Result<()> {
    if eq.law.is_some() && (eq.x.is_none() || !eq.coordinates.is_cartesian() || eq.variable_unit != VariableUnit::Number) {
        return Err(DocError::Invalid("Law Curve needs Cartesian x(t), y(t) and optional z(t) with dimensionless t".into()));
    }
    let [first, second, third] = eq.coordinates.names().map(|name| format!("{name}(t)"));
    if eq.x.is_none() && !eq.coordinates.is_cartesian() {
        return Err(DocError::Invalid("an explicit curve y = f(x) is in cartesian coordinates".into()));
    }
    if eq.z.is_none() && eq.coordinates == Coordinates::Spherical {
        return Err(DocError::Invalid("spherical coordinates take three formulas: r(t), theta(t) and phi(t)".into()));
    }
    if let Some(x) = &eq.x {
        checked_text(&first, x)?;
    }
    checked_text(if eq.x.is_some() { &second } else { "y(x)" }, &eq.y)?;
    if let Some(z) = &eq.z {
        if eq.x.is_none() {
            return Err(DocError::Invalid("an explicit curve y = f(x) is a plane curve: leave out `z`".into()));
        }
        checked_text(&third, z)?;
    }
    checked_text("the start", &eq.start)?;
    checked_text("the end", &eq.end)?;
    if !(eq.tolerance.is_finite() && (MIN_TOLERANCE..=MAX_TOLERANCE).contains(&eq.tolerance)) {
        return Err(DocError::Invalid(format!("the tolerance must be from {MIN_TOLERANCE} mm to {MAX_TOLERANCE} mm")));
    }
    Ok(())
}

/// Curve laws use the same fit-point splines and wire interpolator as ordinary
/// equation curves. Verify the control points those interpolators actually
/// produce. Rebuilds must pass with the stored point identities and closure.
fn law_fit(eq: &EquationCurve, fixed: Option<usize>, closure: Option<bool>) -> Result<EquationFit3> {
    use cad_geom::law::runtime::{Error, Law, Parameter, Reason, ValidationError};
    use solidcraft_sketch::CurveLaw;

    check(eq)?;
    let Some(CurveLaw::V1 { parameters }) = &eq.law else {
        return Err(DocError::Invalid("Missing curve law".into()));
    };
    if parameters.len() > 16 {
        return Err(DocError::Invalid("Law Curve accepts at most 16 coefficients".into()));
    }
    let limit = |s: &str| {
        s.trim()
            .parse::<f64>()
            .ok()
            .filter(|x| x.abs() <= MAX_RANGE)
            .ok_or_else(|| DocError::Invalid(format!("Law Curve needs numeric limits between −{MAX_RANGE} and {MAX_RANGE}")))
    };
    let domain = [limit(&eq.start)?, limit(&eq.end)?];
    let bindings: Vec<_> = parameters.iter().map(|p| Parameter { name: &p.name, value: p.value, bounds: p.bounds }).collect();
    let explain = |error| {
        DocError::Invalid(match error {
            Error::Domain(_) => "Law Curve needs a start smaller than the end".into(),
            Error::Parameter(i) => format!("Check the name, value and limits of Law Curve parameter {}", i + 1),
            Error::Expression { component, offset, reason } => {
                let axis = match component {
                    0 => "x",
                    1 => "y",
                    _ => "z",
                };
                let why = match reason {
                    Reason::LogDomain => "ln needs a positive argument throughout the allowed ranges".into(),
                    Reason::SqrtDomain => "sqrt needs a positive argument for a smooth spline. For a nose at zero, try x=t*t and y=t".into(),
                    Reason::Unresolved => "cannot verify the expression over the allowed ranges".into(),
                    _ => format!("{reason:?}"),
                };
                format!("Law Curve {axis}(t) at byte {offset}: {why}")
            }
            _ => format!("Invalid Law Curve ({error:?})"),
        })
    };
    let source = [eq.x.as_deref().unwrap_or_default(), &eq.y, eq.z.as_deref().unwrap_or("0")];
    let law = Law::parse(source, [domain], &bindings).map_err(explain)?;
    law.validate_curve().map_err(|e| match e {
        ValidationError::Invalid(error, _) | ValidationError::Unresolved(error, _) => explain(error),
    })?;
    let mut count = fixed.unwrap_or(FIRST_COUNT);
    if !(2..=MAX_SPLINE_POINTS).contains(&count) {
        return Err(DocError::Invalid("Invalid Law Curve fit point count".into()));
    }
    loop {
        let samples = law.curve_points(count).map_err(explain)?;
        if samples.iter().flatten().any(|x| x.abs() > MAX_COORD) {
            return Err(DocError::Invalid("Law Curve lies outside the sketch coordinate limits".into()));
        }
        let mut points: Vec<_> = samples.into_iter().map(|[x, y, z]| Vec3::new(x, y, z)).collect();
        let closed = closes3(&points);
        if closure.is_some_and(|expected| expected != closed) {
            return Err(DocError::Invalid("Law Curve endpoints disagree with the saved closure".into()));
        }
        if closed
            && let Some(first) = points.first().copied()
            && let Some(last) = points.last_mut()
        {
            *last = first;
        }
        check_samples3(&points, closed)?;
        let net: Vec<_> = if eq.is_3d() {
            pieces3(&points)?.into_iter().map(|piece| piece.map(|p| [p.x, p.y, p.z])).collect()
        } else {
            let xy: Vec<_> = points.iter().map(|p| Vec2::new(p.x, p.y)).collect();
            fit_beziers_mode(&xy, closed)
                .map_err(|e| DocError::Invalid(e.to_string()))?
                .into_iter()
                .map(|piece| piece.map(|p| [p.x, p.y, 0.]))
                .collect()
        };
        if net.len() != count - 1 {
            return Err(DocError::Invalid("Law Curve needs one cubic per parameter interval".into()));
        }
        let bound = law.curve_bound(&net);
        if let Ok(deviation) = bound
            && deviation <= eq.tolerance
        {
            return Ok(EquationFit3 { points, closed, deviation });
        }
        if fixed.is_some() || count == MAX_SPLINE_POINTS {
            let achieved = bound.map_or_else(|_| "unresolved".to_string(), |d| format!("{d} mm"));
            return Err(DocError::Invalid(format!(
                "Law Curve could not establish {} mm tolerance with {count} points (bound {achieved}). Narrow the range or increase the tolerance.",
                eq.tolerance
            )));
        }
        count = (2 * count - 1).min(MAX_SPLINE_POINTS);
    }
}

fn planar_law_fit(eq: &EquationCurve, fixed: Option<usize>, closure: Option<bool>) -> Result<EquationFit> {
    let EquationFit3 { points, closed, deviation } = law_fit(eq, fixed, closure)?;
    Ok(EquationFit { points: points.into_iter().map(|p| Vec2::new(p.x, p.y)).collect(), closed, deviation })
}

/// The points of `count` samples (a closed curve's last one is its first), whether it closes,
/// and how far the spline through them strays.
pub fn sample(vals: &BTreeMap<String, Value>, eq: &EquationCurve, count: usize, closed: Option<bool>) -> Result<EquationFit> {
    if eq.law.is_some() {
        return planar_law_fit(eq, Some(count), closed);
    }
    check(eq)?;
    if !(2..=MAX_SPLINE_POINTS).contains(&count) {
        return Err(DocError::Invalid(format!("an equation curve takes 2 to {MAX_SPLINE_POINTS} points")));
    }
    let d = curve_defaults(vals, eq);
    let span = range(vals, eq, d)?;
    let mut points = samples(vals, eq, span, count, d)?;
    let closed = closed.unwrap_or_else(|| closes(&points)) && count >= 4;
    if closed
        && let Some(first) = points.first().copied()
        && let Some(last) = points.last_mut()
    {
        *last = first;
    }
    check_samples(&points, closed)?;
    let deviation = deviation(vals, eq, span, &points, closed, d)?;
    Ok(EquationFit { points, closed, deviation })
}

/// Whether `eq` was another curve while its plain numbers were in `units`, not in the unit the design has now: its
/// points are compared, so one made of lengths with a unit is not. One marked with a unit of its own never is.
pub fn differs_in(vals: &BTreeMap<String, Value>, eq: &EquationCurve, units: &str) -> bool {
    if eq.law.is_some() {
        return false;
    }
    let points = |eq: &EquationCurve| -> Option<Vec<Vec3>> {
        let d = curve_defaults(vals, eq);
        let span = range(vals, eq, d).ok()?;
        if eq.is_3d() {
            return samples3(vals, eq, span, FIRST_COUNT, d).ok();
        }
        Some(samples(vals, eq, span, FIRST_COUNT, d).ok()?.into_iter().map(|p| Vec3::new(p.x, p.y, 0.0)).collect())
    };
    let was = EquationCurve { units: eq.units.clone().or_else(|| Some(units.to_string())), ..eq.clone() };
    match (points(&was), points(eq)) {
        (Some(was), Some(now)) => was.iter().zip(&now).any(|(a, b)| a.dist(*b) > 1e-9 * extent3(&was).max(1.0)),
        (was, now) => was.is_some() != now.is_some(),
    }
}

/// [`stray`] of a plane curve's spline.
fn stray_from(vals: &BTreeMap<String, Value>, eq: &EquationCurve, fit: &EquationFit) -> Result<f64> {
    let d = curve_defaults(vals, eq);
    let pieces = fit_beziers_mode(&fit.points, fit.closed).map_err(|e| DocError::Invalid(e.to_string()))?;
    let at = |t: f64| {
        let q = point_at(vals, eq, t, d).map_err(|e| DocError::Expr(format!("at {} = {}: {e}", eq.variable(), short(t))))?;
        Ok([q.x, q.y])
    };
    let within = |from: f64, to: f64| {
        let ends = (variable_value(eq, from, d), variable_value(eq, to, d));
        let (x, x_gaps) = match &eq.x {
            Some(e) => formula_within(vals, e, eq.variable(), ends, d)?,
            None => ((from.min(to) * d.len, from.max(to) * d.len), false),
        };
        let (y, y_gaps) = formula_within(vals, &eq.y, eq.variable(), ends, d)?;
        Some(([x, y], x_gaps || y_gaps))
    };
    let distance = |i: usize, [x, y]: [f64; 2]| pieces.get(i).map_or(0.0, |piece| bezier_distance(piece, Vec2::new(x, y)));
    stray(range(vals, eq, d)?, pieces.len(), extent(&fit.points), eq.tolerance, at, within, distance)
}

/// The points of an equation curve, as few as keep the spline within its tolerance of the
/// formulas. Refused when even the most points a spline takes are not close enough.
pub fn fit(vals: &BTreeMap<String, Value>, eq: &EquationCurve) -> Result<EquationFit> {
    if eq.law.is_some() {
        return planar_law_fit(eq, None, None);
    }
    let mut count = FIRST_COUNT;
    for _ in 0..MAX_ROUNDS {
        let mut fit = sample(vals, eq, count, None)?;
        if fit.deviation <= eq.tolerance {
            fit.deviation = fit.deviation.max(stray_from(vals, eq, &fit)?);
        }
        if fit.deviation <= eq.tolerance {
            return Ok(fit);
        }
        if count >= MAX_SPLINE_POINTS {
            return Err(DocError::Invalid(format!(
                "even {MAX_SPLINE_POINTS} points stray {} mm from the formulas, more than the tolerance of {} mm: raise the tolerance or narrow the range",
                short(fit.deviation),
                short(eq.tolerance)
            )));
        }
        // A cubic fit's error falls with the fourth power of the spacing: aim a little past
        // what that asks for, at least half as many points again.
        let ratio = (fit.deviation / eq.tolerance).det_powf(0.25) * 1.2;
        let next = (count as f64 * ratio.max(1.5)).ceil();
        count = if next.is_finite() && next < MAX_SPLINE_POINTS as f64 { next as usize } else { MAX_SPLINE_POINTS };
    }
    Err(DocError::Invalid("the equation curve's points could not be fitted".into()))
}

/// The 3D points of `count` samples (#12662; a closed curve's last one is its first), whether it
/// closes, and how far the 3D spline through them strays.
pub fn sample3(vals: &BTreeMap<String, Value>, eq: &EquationCurve, count: usize, closed: Option<bool>) -> Result<EquationFit3> {
    if eq.law.is_some() {
        return law_fit(eq, Some(count), closed);
    }
    check(eq)?;
    if eq.z.is_none() {
        return Err(DocError::Invalid("a 3D equation curve takes a z(t) formula".into()));
    }
    if !(2..=MAX_SPLINE_POINTS).contains(&count) {
        return Err(DocError::Invalid(format!("an equation curve takes 2 to {MAX_SPLINE_POINTS} points")));
    }
    let d = curve_defaults(vals, eq);
    let span = range(vals, eq, d)?;
    let mut points = samples3(vals, eq, span, count, d)?;
    let closed = closed.unwrap_or_else(|| closes3(&points)) && count >= 4;
    if closed
        && let Some(first) = points.first().copied()
        && let Some(last) = points.last_mut()
    {
        *last = first;
    }
    check_samples3(&points, closed)?;
    let deviation = deviation3(vals, eq, span, &points, d)?;
    Ok(EquationFit3 { points, closed, deviation })
}

/// [`stray`] of a 3D curve's spline.
fn stray_from3(vals: &BTreeMap<String, Value>, eq: &EquationCurve, fit: &EquationFit3) -> Result<f64> {
    let (Some(x), Some(z)) = (&eq.x, &eq.z) else { return Ok(0.0) };
    let d = curve_defaults(vals, eq);
    let pieces = pieces3(&fit.points)?;
    let at = |t: f64| {
        let q = point_at3(vals, eq, t, d).map_err(|e| DocError::Expr(format!("at {} = {}: {e}", eq.variable(), short(t))))?;
        Ok([q.x, q.y, q.z])
    };
    let within = |from: f64, to: f64| {
        let ends = (variable_value(eq, from, d), variable_value(eq, to, d));
        let side = |e: &str| formula_within(vals, e, eq.variable(), ends, d);
        let ((x, a), (y, b), (z, c)) = (side(x)?, side(&eq.y)?, side(z)?);
        Some(([x, y, z], a || b || c))
    };
    let distance = |i: usize, [x, y, z]: [f64; 3]| pieces.get(i).map_or(0.0, |piece| bezier_distance3(piece, Vec3::new(x, y, z)));
    stray(range(vals, eq, d)?, pieces.len(), extent3(&fit.points), eq.tolerance, at, within, distance)
}

/// The 3D points of an equation curve, as few as keep the spline within its tolerance of the
/// formulas. Refused when even the most points a spline takes are not close enough.
pub fn fit3(vals: &BTreeMap<String, Value>, eq: &EquationCurve) -> Result<EquationFit3> {
    if eq.law.is_some() {
        return law_fit(eq, None, None);
    }
    let mut count = FIRST_COUNT;
    for _ in 0..MAX_ROUNDS {
        let mut fit = sample3(vals, eq, count, None)?;
        if fit.deviation <= eq.tolerance {
            fit.deviation = fit.deviation.max(stray_from3(vals, eq, &fit)?);
        }
        if fit.deviation <= eq.tolerance {
            return Ok(fit);
        }
        if count >= MAX_SPLINE_POINTS {
            return Err(DocError::Invalid(format!(
                "even {MAX_SPLINE_POINTS} points stray {} mm from the formulas, more than the tolerance of {} mm: raise the tolerance or narrow the range",
                short(fit.deviation),
                short(eq.tolerance)
            )));
        }
        let ratio = (fit.deviation / eq.tolerance).det_powf(0.25) * 1.2;
        let next = (count as f64 * ratio.max(1.5)).ceil();
        count = if next.is_finite() && next < MAX_SPLINE_POINTS as f64 { next as usize } else { MAX_SPLINE_POINTS };
    }
    Err(DocError::Invalid("the equation curve's points could not be fitted".into()))
}

impl crate::Document {
    /// Whether a feature of the design (a sketch's links included) names a fit point of a 3D
    /// equation curve `curve` by its index, as `curve:index`: a construction point or plane, a
    /// move's point, a frame's corner. The reference counts when the sketch it names (the nearest
    /// `sketch` number around it) draws a 3D equation curve `curve`, or when it names none, so a
    /// reference whose sketch is not known holds the curve's points too. Called only for a curve
    /// that would otherwise be fitted again, so a design without one never walks its features.
    fn names_equation_fit_point(&self, curve: &str) -> bool {
        let draws = |sketch: u64| self.sketch(sketch).is_ok_and(|sk| sk.equations.iter().any(|e| e.is_3d() && e.curve == curve));
        fn walk(v: &serde_json::Value, sketch: Option<u64>, curve: &str, draws: &dyn Fn(u64) -> bool) -> bool {
            match v {
                serde_json::Value::String(s) => {
                    s.rsplit_once(':').is_some_and(|(w, n)| w == curve && n.parse::<usize>().is_ok()) && sketch.is_none_or(draws)
                }
                serde_json::Value::Array(a) => a.iter().any(|v| walk(v, sketch, curve, draws)),
                serde_json::Value::Object(o) => {
                    let sketch = o.get("sketch").and_then(serde_json::Value::as_u64).or(sketch);
                    o.values().any(|v| walk(v, sketch, curve, draws))
                }
                _ => false,
            }
        }
        self.features.iter().any(|f| serde_json::to_value(f).is_ok_and(|v| walk(&v, None, curve, &draws)))
    }

    /// Place the points of the sketch's equation curves where their formulas put them now (in
    /// place), with the number of points each has; a 3D curve those points no longer keep within
    /// its tolerance is fitted again. Their points are fixed, so the solve keeps
    /// them there; a 3D curve's fit points are the drawn 3D curve's, which the solve does not
    /// touch. A curve that is gone or is no longer of the kind it was made as is left as it is.
    pub fn apply_equation_values(&self, vals: &BTreeMap<String, Value>, sk: &mut Sketch) -> Result<()> {
        for k in 0..sk.equations.len() {
            let Some(eq) = sk.equations.get(k).cloned() else { continue };
            if eq.is_3d() {
                let Some(wi) = sk.wire_index(&eq.curve) else { continue };
                let Some(w) = sk.wires.get(wi).filter(|w| w.link.is_none()) else { continue };
                // The same number of points while they keep the curve within its tolerance, so
                // a fit point named by its index stays the same point. When they no longer do (a
                // bigger radius, a longer range), the curve is fitted again as a new one is, and
                // a rebuilt design has the curve a fresh one has (#29376). A curve a 3D
                // constraint names keeps its points: the constraint names a fit point by its
                // index. Whether the curve closes comes from the points the formulas give now,
                // not from the ones it had (#12662). A refit the sketch's point budget refuses
                // leaves the curve as it was, and the curve keeps its count as before. So does a
                // curve whose fit point a feature or another sketch names as `curve:index`: that
                // index would be another place on a refitted curve.
                let count = w.fit.len();
                let fit = sample3(vals, &eq, count, None).map_err(|e| DocError::Expr(format!("equation curve {}: {e}", eq.curve)))?;
                let held =
                    || sk.wire_constraints.iter().any(|c| c.kind.wires().contains(&eq.curve.as_str())) || self.names_equation_fit_point(&eq.curve);
                if fit.deviation > eq.tolerance
                    && !held()
                    && let Ok(refit) = fit3(vals, &eq)
                    && sk.refit_equation_wire(wi, &refit.points).is_ok()
                {
                    continue;
                }
                sk.place_equation_wire_points(wi, &fit.points)?;
                continue;
            }
            let Some(ci) = sk.curve_index(&eq.curve) else { continue };
            let Some(solidcraft_sketch::CurveKind::Spline { pts, control: false, periodic, .. }) = sk.curves.get(ci).map(|c| &c.kind) else {
                continue;
            };
            let (count, closed) = (pts.len(), *periodic);
            let fit = sample(vals, &eq, count, Some(closed)).map_err(|e| DocError::Expr(format!("equation curve {}: {e}", eq.curve)))?;
            sk.place_equation_points(ci, &fit.points)?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use cad_geom::det::DetMath;

    fn eq(x: Option<&str>, y: &str, start: &str, end: &str) -> EquationCurve {
        EquationCurve {
            law: None,
            curve: String::new(),
            x: x.map(str::to_string),
            y: y.into(),
            z: None,
            start: start.into(),
            end: end.into(),
            tolerance: DEFAULT_TOLERANCE,
            variable_unit: VariableUnit::Number,
            radians_trig: false,
            units: None,
            coordinates: Coordinates::Cartesian,
        }
    }

    #[test]
    fn law_curve_checks_the_actual_saved_resolution_and_seam() {
        let mut curve = eq(Some("10*cos(t)"), "10*sin(t)", "0", "6.283185307179586");
        curve.tolerance = 0.005;
        curve.law = Some(solidcraft_sketch::CurveLaw::V1 { parameters: vec![] });
        let vals = BTreeMap::new();
        let fit = fit(&vals, &curve).unwrap();
        assert!(fit.closed && fit.deviation <= curve.tolerance);
        assert_eq!(fit.points.first(), fit.points.last());
        assert!(sample(&vals, &curve, 9, Some(true)).is_err());
        assert!(sample(&vals, &curve, fit.points.len(), Some(false)).is_err());
        let replay = sample(&vals, &curve, fit.points.len(), Some(true)).unwrap();
        assert_eq!(fit.points, replay.points);
        assert_eq!(fit.deviation, replay.deviation);
    }

    #[test]
    fn law_curve_camber_branches_meet_at_the_published_normal_offset_stations() {
        // NACA 2412, c = 100 mm. PDAS paired station table, not ordinates
        // interpolated at a common x: https://www.pdas.com/sections45.html
        let split = 0.4_f64.sqrt().to_string();
        let g = "(2*b*(0.4-t*t))";
        let d = "0.6*t*(0.2969+t*(-0.126+t*t*(-0.3516+t*t*(0.2843-0.1015*t*t))))";
        for (sign, join, end) in [("", 7.8030, [100.0084, 0.1257]), ("-", -3.8030, [99.9916, -0.1257])] {
            let offset = format!("({sign}{d}*exp(-0.5*ln(1+{g}*{g})))");
            let x = format!("100*(t*t-{g}*{offset})");
            let y = format!("100*(0.02-b*(t*t-0.4)*(t*t-0.4)+{offset})");
            let branch = |start: &str, end: &str, a: f64| {
                let mut curve = eq(Some(&x), &y, start, end);
                let b = 0.02 / (a * a);
                curve.law = Some(solidcraft_sketch::CurveLaw::V1 {
                    parameters: vec![solidcraft_sketch::LawParameter { name: "b".into(), value: b, bounds: [b, b] }],
                });
                curve.tolerance = 0.005;
                let fit = fit(&BTreeMap::new(), &curve).unwrap();
                assert!(fit.deviation <= curve.tolerance);
                fit.points
            };
            let front = branch("0", &split, 0.4);
            let aft = branch(&split, "1", 0.6);
            assert!(front[0].dist(Vec2::new(0., 0.)) < 1e-12);
            assert!(front.last().unwrap().dist(aft[0]) < 1e-12);
            assert!(aft[0].dist(Vec2::new(40., join)) < 0.00006);
            assert!(aft.last().unwrap().dist(Vec2::new(end[0], end[1])) < 0.00008);
        }
    }

    /// The same curve lifted off the plane by a `z(t)` formula (#12662).
    fn eq3(x: &str, y: &str, z: &str, start: &str, end: &str) -> EquationCurve {
        EquationCurve { z: Some(z.into()), ..eq(Some(x), y, start, end) }
    }

    /// The same curve with its variable in its range's unit.
    fn with_range_unit(eq: EquationCurve) -> EquationCurve {
        EquationCurve { variable_unit: VariableUnit::Range, ..eq }
    }

    /// The same curve with its plain numbers in trig reading radians, as one saved before they
    /// read degrees (#19630).
    fn with_radians(eq: EquationCurve) -> EquationCurve {
        EquationCurve { radians_trig: true, ..eq }
    }

    fn with_a(mm: f64, design_len: Option<f64>) -> BTreeMap<String, Value> {
        let mut vals = BTreeMap::new();
        vals.insert("a".to_string(), Value::length(mm));
        if let Some(len) = design_len {
            vals.insert(crate::eval::DESIGN_LEN.to_string(), Value::num(len));
        }
        vals
    }

    #[test]
    fn a_circle_closes_and_stays_within_the_tolerance() {
        let vals = BTreeMap::new();
        // A curve saved before plain numbers read degrees (#19630) keeps reading radians.
        let radians = with_radians(eq(Some("10 * cos(t)"), "10 * sin(t)", "0", "2 * pi"));
        // The same circle written now: the variable runs in degrees, `rad` spells radians out.
        let degrees = eq(Some("10 * cos(t)"), "10 * sin(t)", "0", "360");
        let explicit_radians = eq(Some("10 * cos(t rad)"), "10 * sin(t rad)", "0 deg", "360 deg");
        let legacy_bounds = with_radians(eq(Some("10 * cos(t)"), "10 * sin(t)", "0 deg", "360 deg"));
        for e in [radians, degrees, explicit_radians, legacy_bounds] {
            let fit = fit(&vals, &e).unwrap();
            assert!(fit.closed);
            assert!(fit.deviation <= DEFAULT_TOLERANCE, "{}", fit.deviation);
            for p in &fit.points {
                assert!((p.len() - 10.0).abs() < 1e-9, "{p:?}");
            }
            assert_eq!(fit.points.first(), fit.points.last());
        }
    }

    #[test]
    fn angle_bounds_keep_their_radian_scalar_even_in_new_curves() {
        let vals = BTreeMap::new();
        let e = eq(None, "x / 2", "0", "90 deg");
        let simple = fit(&vals, &e).unwrap();
        let half_pi = std::f64::consts::FRAC_PI_2;
        assert_eq!(simple.points.last(), Some(&Vec2::new(half_pi, half_pi / 2.0)));
        // The default still applies while evaluating the bound expression itself.
        let compound = eq(None, "x / 2", "0", "1 + 90 deg");
        let fit = fit(&vals, &compound).unwrap();
        let radians = 91.0_f64.to_radians();
        assert!((fit.points.last().unwrap().x - radians).abs() < 1e-12);
    }

    /// A new curve reads plain numbers in trig as degrees, like the rest of the expression
    /// language (#19630): `sin(90)` is 1.
    #[test]
    fn a_new_curve_reads_sin_90_as_one() {
        let vals = BTreeMap::new();
        let fit = fit(&vals, &eq(None, "sin(90)", "0 mm", "10 mm")).unwrap();
        assert!(!fit.points.is_empty());
        for p in &fit.points {
            assert!((p.y - 1.0).abs() < 1e-12, "{p:?}");
        }
    }

    #[test]
    fn the_variable_hides_a_parameter_and_parameters_drive_the_curve() {
        let mut vals = BTreeMap::new();
        vals.insert("t".to_string(), Value::length(1000.0));
        vals.insert("amp".to_string(), Value::length(5.0));
        // Saved before plain numbers read degrees: the mark keeps its radians (#19630).
        let fit = fit(&vals, &with_radians(eq(None, "amp * sin(x / 10)", "0 mm", "100 mm"))).unwrap();
        assert!(!fit.closed);
        let (first, last) = (fit.points[0], *fit.points.last().unwrap());
        assert!((first - Vec2::new(0.0, 0.0)).len() < 1e-9, "{first:?}");
        assert!((last.x - 100.0).abs() < 1e-9 && (last.y - 5.0 * 10f64.det_sin()).abs() < 1e-9, "{last:?}");
        assert!(fit.points.iter().all(|p| p.y.abs() <= 5.0 + 1e-9));
    }

    #[test]
    fn a_design_in_inches_reads_bare_numbers_in_inches() {
        let mut vals = BTreeMap::new();
        vals.insert(crate::eval::DESIGN_LEN.to_string(), Value::num(25.4));
        let fit = fit(&vals, &eq(Some("t"), "2", "0", "1")).unwrap();
        let last = *fit.points.last().unwrap();
        assert!((last - Vec2::new(25.4, 50.8)).len() < 1e-9, "{last:?}");
    }

    /// A bare number beside an area or a volume is in the design's unit squared or cubed, as a
    /// parameter's is (`Defaults::for_unit`): beside a square inch, 3 is 3 in², not 3 mm².
    #[test]
    fn a_design_in_inches_reads_bare_areas_and_volumes_in_square_and_cubic_inches() {
        let vals = with_a(25.4, Some(25.4));
        let area = fit(&vals, &eq(Some("t"), "sqrt(a * a + 3)", "0", "1")).unwrap();
        let volume = fit(&vals, &eq(Some("t"), "(a * a * a + 7) / (a * a)", "0", "1")).unwrap();
        for (fit, y) in [(area, 50.8), (volume, 203.2)] {
            let last = *fit.points.last().unwrap();
            assert!((last - Vec2::new(25.4, y)).len() < 1e-9, "{last:?}");
        }
    }

    /// Plain numbers read degrees in the formulas' trig calls, constants as well as the variable
    /// (#19630): the same `cos(0.5)` a sketch point reads in degrees, now here too; `rad`
    /// spells radians out. A curve saved before the change keeps its radians.
    #[test]
    fn plain_numbers_read_degrees_in_trig_calls_and_rad_spells_radians_out() {
        let vals = BTreeMap::new();
        let deg = fit(&vals, &eq(None, "cos(0.5)", "0 mm", "10 mm")).unwrap();
        for p in &deg.points {
            assert!((p.y - 0.5f64.to_radians().det_cos()).abs() < 1e-9, "{p:?}");
        }
        let rad = fit(&vals, &eq(None, "cos(0.5 rad)", "0 mm", "10 mm")).unwrap();
        for p in &rad.points {
            assert!((p.y - 0.5f64.det_cos()).abs() < 1e-9, "{p:?}");
        }
        let marked = fit(&vals, &with_radians(eq(None, "cos(0.5)", "0 mm", "10 mm"))).unwrap();
        for p in &marked.points {
            assert!((p.y - 0.5f64.det_cos()).abs() < 1e-9, "{p:?}");
        }
    }

    #[test]
    fn more_points_where_the_tolerance_is_tighter() {
        let vals = BTreeMap::new();
        let mut e = with_radians(eq(Some("t * cos(t)"), "t * sin(t)", "0", "6 * pi"));
        e.tolerance = 0.1;
        let loose = fit(&vals, &e).unwrap();
        e.tolerance = 0.005;
        let tight = fit(&vals, &e).unwrap();
        assert!(tight.points.len() > loose.points.len(), "{} vs {}", tight.points.len(), loose.points.len());
        assert!(tight.deviation <= 0.005 && loose.deviation <= 0.1);
    }

    /// A wave in step with the samples is zero at a quarter, a half and three quarters of every
    /// span, and was drawn as a flat line through its zeros at 9 points, its whole height off it
    /// (#10404). Now each is drawn following its wave, measured densely within twice its
    /// tolerance, or refused as too fine for it; the coarser three are drawn. Angles are in
    /// degrees (#19630): `64 * 180 * x` is the issue's `64 * pi * x` in radians. Near-miss
    /// frequencies keep the moving spot from being tuned to the issue's.
    #[test]
    fn a_wave_in_step_with_the_samples_is_not_drawn_flat() {
        let vals = BTreeMap::new();
        let mut drawn = 0;
        for (y, tol) in [
            ("sin(64 * 180 * x)", 0.0001),
            ("sin(64 * 180 * x)", 0.01),
            ("sin(64 * 180 * x)", 0.1),
            ("sin(32 * 180 * x)", 0.1),
            ("0.01 * sin(64 * 180 * x)", 0.001),
            ("sin(800 * 180 * x)", 0.01),
            ("sin(2048 * 180 * x)", 0.0001),
            ("sin(63 * 180 * x)", 0.01),
            ("sin(96 * 180 * x)", 0.01),
            ("sin(799 * 180 * x)", 0.01),
        ] {
            let mut e = eq(None, y, "0", "1");
            e.tolerance = tol;
            let Ok(f) = fit(&vals, &e) else { continue };
            drawn += 1;
            // The distance to the spline is the least over its pieces; the piece under the place
            // and its two neighbours can only give that or more, so the bound holds for the spline.
            let pieces = fit_beziers_mode(&f.points, f.closed).unwrap();
            let d = defaults(&vals, e.radians_trig);
            let far = (0..=5_000)
                .map(|k| {
                    let at = k as f64 / 5_000.0;
                    let q = point_at(&vals, &e, at, d).unwrap();
                    let under = ((at * pieces.len() as f64) as usize).min(pieces.len() - 1);
                    pieces[under.saturating_sub(1)..(under + 2).min(pieces.len())]
                        .iter()
                        .map(|piece| bezier_distance(piece, q))
                        .fold(f64::INFINITY, f64::min)
                })
                .fold(0.0, f64::max);
            assert!(far <= 2.0 * tol, "{y} at {tol} mm: {} points, {far} mm off at worst", f.points.len());
        }
        assert_eq!(drawn, 3, "the three coarser waves are drawn, the finer ones refused");
    }

    /// A bump narrower than the samples and the places between them was left out: a 2 mm spike came
    /// in as a flat line, reported 1e-15 mm off it (#10404). Now the curve follows it, or is
    /// refused as too fine, wherever the bump is and however narrow. The distances are measured on
    /// the bump itself, which the formulas place.
    #[test]
    fn a_narrow_bump_is_followed_or_refused_wherever_it_is() {
        let vals = BTreeMap::new();
        let mut drawn = 0;
        for width in [5.0, 20.0, 60.0, 200.0, 1_000.0, 20_000.0] {
            for middle in [0.013, 3.1, 5.03, 7.77, 9.9] {
                let mut e = eq(None, &format!("2 * exp(-((x - {middle}) * {width}) ^ 2)"), "0", "10");
                e.tolerance = 0.05;
                let fit = match fit(&vals, &e) {
                    Ok(fit) => fit,
                    Err(why) => {
                        assert!(why.to_string().contains("points stray"), "{why}");
                        continue;
                    }
                };
                drawn += 1;
                let pieces = fit_beziers_mode(&fit.points, fit.closed).unwrap();
                let d = defaults(&vals, false);
                for k in -30..=30 {
                    let at = middle + f64::from(k) * 0.1 / width;
                    if (0.0..=10.0).contains(&at) {
                        let q = point_at(&vals, &e, at, d).unwrap();
                        let far = pieces.iter().map(|piece| bezier_distance(piece, q)).fold(f64::INFINITY, f64::min);
                        assert!(far <= e.tolerance, "{} at {at}: {far} mm off", e.y);
                    }
                }
            }
        }
        assert!((5..30).contains(&drawn), "the wide bumps are drawn, the narrow ones refused: {drawn}");
        // An arc that strayed 0.0106 mm between the places asked, with 36 points and a report of
        // 0.0099 mm, gets the points it needs.
        let e = eq(Some("21 * cos(t)"), "14.2 * sin(t)", "0", "202");
        let arc = fit(&vals, &e).unwrap();
        let pieces = fit_beziers_mode(&arc.points, arc.closed).unwrap();
        let d = defaults(&vals, false);
        for k in 0..=10_000 {
            let along = f64::from(k) / 10_000.0;
            let q = point_at(&vals, &e, 202.0 * along, d).unwrap();
            let under = ((along * pieces.len() as f64) as usize).min(pieces.len() - 1);
            assert!(bezier_distance(&pieces[under], q) <= DEFAULT_TOLERANCE, "at {}", 202.0 * along);
        }
        // The same in space.
        let e = eq3("t", "2 * exp(-((t - 3.1) * 1000) ^ 2)", "t / 2", "0", "10");
        assert!(fit3(&vals, &e).unwrap_err().to_string().contains("points stray"));
    }

    /// A formula with a corner, a step or a gap between the samples: a corner is followed, a step
    /// and a pole are refused, though every sample is on a straight line.
    #[test]
    fn a_corner_a_step_and_a_pole_between_the_samples_are_seen() {
        let vals = BTreeMap::new();
        let fits = |y: &str| fit(&vals, &eq(None, y, "0", "10")).map(|f| f.deviation);
        assert!(fits("max(0, 0.02 - abs(x - 3.1))").unwrap() <= DEFAULT_TOLERANCE);
        assert!(fits("max(0, 1 - 200 * abs(x - 3.1))").is_err());
        assert!(fits("if(lt(abs(x - 3.1), 0.0001), 1, 0)").is_err());
        assert!(fits("1e-9 / (x - 3.1)").is_err());
        // A bump so narrow that only a few thousand numbers lie in it.
        assert!(fits("2 * exp(-((x - 3.1) * 1e12) ^ 2)").is_err());
        // Undefined only within 0.00001 of 3.1, between two samples, with nothing to see beside it.
        for y in ["0.001 * sqrt((x - 3.1) ^ 2 - 1e-10)", "0 * ln(abs(x - 3.1) - 1e-5)", "0.001 * asin(1.00001 - abs(x - 3.1))"] {
            assert!(fits(y).is_err(), "{y}");
        }
        // Drawn as before: roots that reach 0, also where rounding puts them a hair below, and
        // jumps in a part of a formula that the rest makes up for.
        for y in ["0.1 * (sqrt(10 - x) + sqrt(x + 1))", "sqrt(x ^ 2 - 2 * x + 1)", "sin(360 * (x % 1))", "3 * cos(atan2(sin(x * 40), cos(x * 40)))"] {
            assert!(fits(y).is_ok_and(|off| off <= DEFAULT_TOLERANCE), "{y}: {:?}", fits(y));
        }
    }

    /// A formula with no value at one place, and a smooth curve on both sides of it, is drawn:
    /// `sin(x) / x` runs through 1 at 0, and `(x ^ 2 - 1) / (x - 1)` is the line `x + 1`. The
    /// halving lands on that place exactly in the first four. In the last three, rounding also gives
    /// values far off within a hair of it, such as 0 for a half. A pole there is refused, however
    /// weak it is, and so is no value on one side.
    #[test]
    fn a_smooth_curve_with_one_undefined_place_is_drawn() {
        let vals = BTreeMap::new();
        let hole = |at: f64, limit: f64, f: fn(f64) -> f64| move |x: f64| if (x - at).abs() < 1e-6 { limit } else { f(x) };
        let curves: [(&str, &str, &str, &dyn Fn(f64) -> f64); 7] = [
            ("10 * sin(x rad) / x", "-3", "10", &hole(0.0, 10.0, |x| 10.0 * cad_geom::det::sin(x) / x)),
            ("10 * sin(x rad) / x", "-5", "20", &hole(0.0, 10.0, |x| 10.0 * cad_geom::det::sin(x) / x)),
            ("10 * sin(3 * x rad) / x", "-3.1", "8", &hole(0.0, 30.0, |x| 10.0 * cad_geom::det::sin(3.0 * x) / x)),
            ("(x ^ 2 - 1) / (x - 1)", "0", "10.3", &|x| x + 1.0),
            ("20 * (1 - cos(x rad)) / x ^ 2", "-3", "10", &hole(0.0, 10.0, |x| 40.0 * cad_geom::det::sin(x / 2.0).det_powi(2) / (x * x))),
            ("20 * (1 - cos(x rad)) / x ^ 2", "-7.3", "19", &hole(0.0, 10.0, |x| 40.0 * cad_geom::det::sin(x / 2.0).det_powi(2) / (x * x))),
            ("ln(1 + x) / x", "-0.5", "3", &hole(0.0, 1.0, |x| x.det_ln_1p() / x)),
        ];
        for (y, a, b, exact) in curves {
            let fit = fit(&vals, &eq(None, y, a, b)).unwrap_or_else(|why| panic!("{y} from {a} to {b}: {why}"));
            assert!(fit.deviation <= DEFAULT_TOLERANCE, "{y}: {}", fit.deviation);
            let pieces = fit_beziers_mode(&fit.points, fit.closed).unwrap();
            let (a, b): (f64, f64) = (a.parse().unwrap(), b.parse().unwrap());
            for k in 0..=1_000 {
                let along = f64::from(k) / 1_000.0;
                let x = a + (b - a) * along;
                let under = ((along * pieces.len() as f64) as usize).min(pieces.len() - 1);
                let far = bezier_distance(&pieces[under], Vec2::new(x, exact(x)));
                assert!(far <= DEFAULT_TOLERANCE, "{y} at {x}: {far} mm off");
            }
        }
        for y in ["0.001 / x", "1e-9 / x", "1e-12 / x ^ 2", "x + 0 * sqrt(x - 1e-12)", "x + 0 * ln(-x)"] {
            assert!(fit(&vals, &eq(None, y, "-3", "10")).is_err(), "{y}");
        }
        assert!(fit3(&vals, &eq3("t", "10 * sin(t rad) / t", "t / 2", "-3", "10")).is_ok());
    }

    #[test]
    fn hostile_formulas_and_ranges_are_refused() {
        let vals = BTreeMap::new();
        for (x, y, a, b, tol) in [
            (Some("t"), "sqrt(t)", "-1", "1", DEFAULT_TOLERANCE),
            (Some("t"), "1 / t", "-1", "1", DEFAULT_TOLERANCE),
            (Some("t"), "t", "0", "0", DEFAULT_TOLERANCE),
            (Some("t"), "t", "0", "1e300", DEFAULT_TOLERANCE),
            (Some("t"), "t", "0", "nan", DEFAULT_TOLERANCE),
            (Some("t"), "t", "0", "(2 mm)^3", DEFAULT_TOLERANCE),
            (Some("t"), "t", "2 mm * 2 mm", "9", DEFAULT_TOLERANCE),
            (Some("t * 1 deg"), "t", "0", "1", DEFAULT_TOLERANCE),
            (Some("1e300 * t"), "t", "0", "1", DEFAULT_TOLERANCE),
            (Some("5"), "5", "0", "1", DEFAULT_TOLERANCE),
            (Some(""), "t", "0", "1", DEFAULT_TOLERANCE),
            (Some("t"), "t", "0", "1", f64::NAN),
            (Some("t"), "t", "0", "1", 0.0),
            (Some("t"), "unknown_name * t", "0", "1", DEFAULT_TOLERANCE),
            (Some("t"), "sin(1e5 * t)", "0", "1000", 1e-4),
        ] {
            let mut e = eq(x, y, a, b);
            e.tolerance = tol;
            assert!(fit(&vals, &e).is_err(), "{x:?} {y} {a}..{b} {tol}");
        }
        let long = "t + ".repeat(400) + "t";
        assert!(fit(&vals, &eq(Some(&long), "t", "0", "1")).is_err());
    }

    /// The issue's parabola (#9333): y = a^2 / (4 t) over t from a to 3a, where t is a length.
    /// Every point is exact, and the curve is the same in millimetres whatever the design's unit.
    #[test]
    fn a_variable_in_its_ranges_unit_gives_the_exact_parabola_in_any_design_unit() {
        for design_len in [None, Some(25.4)] {
            let vals = with_a(10.0, design_len);
            let e = with_range_unit(eq(Some("t"), "a ^ 2 / (4 * t)", "a", "3 * a"));
            let fit = fit(&vals, &e).unwrap();
            let (first, last) = (fit.points[0], *fit.points.last().unwrap());
            assert!((first - Vec2::new(10.0, 2.5)).len() < 1e-9, "{design_len:?} {first:?}");
            assert!((last - Vec2::new(30.0, 100.0 / 120.0)).len() < 1e-9, "{design_len:?} {last:?}");
            for p in &fit.points {
                assert!((p.y - 100.0 / (4.0 * p.x)).abs() < 1e-9 && (10.0 - 1e-9..=30.0 + 1e-9).contains(&p.x), "{design_len:?} {p:?}");
            }
            assert!(fit.deviation <= DEFAULT_TOLERANCE);
        }
    }

    /// The explicit form names its variable x; bare numbers beside it are in the design's unit.
    #[test]
    fn the_explicit_form_and_bare_numbers_follow_the_design_unit() {
        let vals = with_a(25.4, Some(25.4));
        let fit = fit(&vals, &with_range_unit(eq(None, "x + 1", "0", "a"))).unwrap();
        let (first, last) = (fit.points[0], *fit.points.last().unwrap());
        assert!((first - Vec2::new(0.0, 25.4)).len() < 1e-9, "{first:?}");
        assert!((last - Vec2::new(25.4, 50.8)).len() < 1e-9, "{last:?}");
    }

    /// The rule the issue settled for the range's two ends (#9333).
    #[test]
    fn a_range_gives_its_unit_only_from_lengths_and_plain_numbers_beside_them() {
        // A plain number beside a length is in the design's unit, on either side.
        for (design_len, unit) in [(None, 1.0), (Some(25.4), 25.4)] {
            let vals = with_a(100.0, design_len);
            let up = fit(&vals, &with_range_unit(eq(Some("t"), "t / 2", "1", "a"))).unwrap();
            assert!((up.points[0] - Vec2::new(unit, unit / 2.0)).len() < 1e-9, "{:?}", up.points[0]);
            assert!((*up.points.last().unwrap() - Vec2::new(100.0, 50.0)).len() < 1e-9);
            let down = fit(&vals, &with_range_unit(eq(Some("t"), "t / 2", "a", "1"))).unwrap();
            assert!((down.points[0] - Vec2::new(100.0, 50.0)).len() < 1e-9);
            assert!((*down.points.last().unwrap() - Vec2::new(unit, unit / 2.0)).len() < 1e-9);
        }
        // Nothing else: a length and an angle, and ends with no length to give.
        let vals = with_a(10.0, None);
        for (a, b) in [("a", "90 deg"), ("90 deg", "a"), ("0 deg", "90 deg"), ("0", "90 deg"), ("90 deg", "0"), ("0", "1")] {
            let why = fit(&vals, &with_range_unit(eq(Some("t"), "t", a, b))).unwrap_err().to_string();
            assert!(
                why.contains(
                    "with the variable in its range's unit, start and end must both be lengths, or one a length and the other a plain number"
                ),
                "{a}..{b}: {why}"
            );
        }
        // Off, the same ranges build, with the variable a plain number.
        assert!(fit(&vals, &eq(Some("t"), "t", "a", "90 deg")).is_ok());
    }

    /// Off (#9333): the variable is a plain number over a length range, as saved curves expect.
    #[test]
    fn without_the_flag_the_variable_stays_a_plain_number() {
        let vals = with_a(10.0, None);
        let plain = fit(&vals, &eq(Some("t"), "t * t / 20", "0 mm", "40 mm")).unwrap();
        let last = *plain.points.last().unwrap();
        assert!((last - Vec2::new(40.0, 80.0)).len() < 1e-9, "{last:?}");
        assert!(fit(&vals, &eq(Some("t"), "a ^ 2 / (4 * t)", "a", "3 * a")).unwrap_err().to_string().contains("an area"));
        // On, that plain-number formula is a length squared, and is refused rather than misread.
        assert!(fit(&vals, &with_range_unit(eq(Some("t"), "t * t / 20", "0 mm", "40 mm"))).is_err());
    }

    #[test]
    fn hostile_formulas_with_the_variable_in_its_ranges_unit_are_refused() {
        let vals = with_a(10.0, Some(25.4));
        for (x, y, a, b) in [
            ("t", "a ^ 2 / (4 * t)", "0", "a"),
            ("t", "sqrt(t)", "a", "3 * a"),
            ("t", "t ^ 1000", "a", "3 * a"),
            ("t", "t", "a", "a"),
            ("t", "t", "0", "1e300 mm"),
            ("t", "t", "a", "1e308 in"),
            ("t", "t", "a", "nan"),
            ("t", "t", "a * a", "3 * a"),
            ("1e300 * t", "t", "a", "3 * a"),
            ("sin(t)", "t", "a", "3 * a"),
            ("t", "unknown_name * t", "a", "3 * a"),
        ] {
            assert!(fit(&vals, &with_range_unit(eq(Some(x), y, a, b))).is_err(), "{x} {y} {a}..{b}");
        }
    }

    /// A helix (#12662): x = 10 cos t, y = 10 sin t, z = t / 2 over two turns. Every point is on
    /// the cylinder and on the helix, and the spline stays within the tolerance of the formulas.
    #[test]
    fn a_3d_curve_follows_its_formulas_within_the_tolerance() {
        let vals = BTreeMap::new();
        let e = with_radians(eq3("10 * cos(t)", "10 * sin(t)", "t / 2", "0", "4 * pi"));
        let fit = fit3(&vals, &e).unwrap();
        assert!(!fit.closed);
        assert!(fit.deviation <= DEFAULT_TOLERANCE, "{}", fit.deviation);
        for p in &fit.points {
            assert!((Vec2::new(p.x, p.y).len() - 10.0).abs() < 1e-9, "{p:?}");
            assert!((p.x - 10.0 * (2.0 * p.z).det_cos()).abs() < 1e-9 && (p.y - 10.0 * (2.0 * p.z).det_sin()).abs() < 1e-9, "{p:?}");
        }
        let (first, last) = (fit.points[0], *fit.points.last().unwrap());
        assert!((first - Vec3::new(10.0, 0.0, 0.0)).len() < 1e-9, "{first:?}");
        assert!((last.z - 2.0 * std::f64::consts::PI).abs() < 1e-9, "{last:?}");
    }

    /// A full turn at one height is a 3D circle: it closes on itself, its last point the first.
    #[test]
    fn a_3d_curve_that_ends_where_it_starts_closes() {
        let vals = BTreeMap::new();
        let fit = fit3(&vals, &with_radians(eq3("12 * cos(t)", "12 * sin(t)", "5", "0", "2 * pi"))).unwrap();
        assert!(fit.closed);
        assert_eq!(fit.points.first(), fit.points.last());
        assert!(fit.deviation <= DEFAULT_TOLERANCE);
        assert!(fit.points.iter().all(|p| (p.z - 5.0).abs() < 1e-9), "a flat circle at z = 5");
    }

    /// Cylindrical and spherical formulas (#35574) draw what the same curve written out in x, y and
    /// z draws, a plain angle in degrees as in `sin()`.
    #[test]
    fn cylindrical_and_spherical_curves_are_the_cartesian_ones_written_out() {
        let within = |coordinates, eq: EquationCurve| EquationCurve { coordinates, ..eq };
        let vals = with_a(20.0, Some(25.4));
        for (polar, written_out) in [
            (within(Coordinates::Cylindrical, eq3("a", "t", "t / 360", "0", "720")), eq3("a * cos(t)", "a * sin(t)", "t / 360", "0", "720")),
            (
                within(Coordinates::Cylindrical, eq3("a - t * 1 mm", "t rad", "a", "0", "6")),
                eq3("(a - t * 1 mm) * cos(t rad)", "(a - t * 1 mm) * sin(t rad)", "a", "0", "6"),
            ),
            (
                within(Coordinates::Spherical, eq3("a", "t / 4", "2 * t", "0", "720")),
                eq3("a * sin(t / 4) * cos(2 * t)", "a * sin(t / 4) * sin(2 * t)", "a * cos(t / 4)", "0", "720"),
            ),
            (
                with_radians(within(Coordinates::Spherical, eq3("a", "t / 4", "t", "0", "6"))),
                eq3("a * sin(t / 4 * 1 rad) * cos(t rad)", "a * sin(t / 4 * 1 rad) * sin(t rad)", "a * cos(t / 4 * 1 rad)", "0", "6"),
            ),
        ] {
            let (got, want) = (sample3(&vals, &polar, 60, None).unwrap(), sample3(&vals, &written_out, 60, None).unwrap());
            assert_eq!(got.closed, want.closed, "{polar:?}");
            assert!(got.points.iter().zip(&want.points).all(|(p, q)| p.dist(*q) < 1e-9), "{polar:?}");
            assert!(fit3(&vals, &polar).unwrap().deviation <= polar.tolerance, "{polar:?}");
        }
        // Without z(t) it is a curve on the sketch plane.
        let spiral = within(Coordinates::Cylindrical, eq(Some("a * t / 360"), "t", "0", "720"));
        let written_out = eq(Some("a * t / 360 * cos(t)"), "a * t / 360 * sin(t)", "0", "720");
        let (got, want) = (sample(&vals, &spiral, 40, None).unwrap(), sample(&vals, &written_out, 40, None).unwrap());
        assert!(got.points.iter().zip(&want.points).all(|(p, q)| p.dist(*q) < 1e-9), "{got:?}");
        assert!(fit(&vals, &within(Coordinates::Cylindrical, eq(Some("a"), "t", "0", "360"))).unwrap().closed, "a circle");
    }

    #[test]
    fn cylindrical_and_spherical_formulas_say_which_one_is_wrong() {
        let within = |coordinates, eq: EquationCurve| EquationCurve { coordinates, ..eq };
        let vals = with_a(20.0, None);
        for (eq, why) in [
            (within(Coordinates::Spherical, eq3("a", "a", "t", "0", "90")), "theta"),
            (within(Coordinates::Spherical, eq3("a", "t", "a", "0", "90")), "phi"),
            (within(Coordinates::Spherical, eq3("10 deg", "t", "t", "0", "90")), "r:"),
            (within(Coordinates::Cylindrical, eq3("a", "a", "t", "0", "90")), "phi"),
            (within(Coordinates::Cylindrical, eq3("a", " ", "t", "0", "90")), "phi(t)"),
            (within(Coordinates::Spherical, eq(Some("a"), "t", "0", "90")), "three formulas"),
            (within(Coordinates::Cylindrical, eq(None, "x", "0", "90")), "cartesian"),
        ] {
            let e = if eq.is_3d() { fit3(&vals, &eq).err() } else { fit(&vals, &eq).err() }.map(|e| e.to_string()).unwrap_or_default();
            assert!(e.contains(why), "{eq:?}: {e}");
        }
    }

    /// The explicit form is a plane curve: it takes no `z`, which `check` refuses.
    #[test]
    fn the_explicit_form_takes_no_z() {
        let vals = BTreeMap::new();
        let mut e = eq(None, "x / 2", "0", "10");
        e.z = Some("x".into());
        assert!(check(&e).is_err());
        assert!(fit3(&vals, &e).is_err());
        // A 3D curve needs all three formulas.
        assert!(sample3(&vals, &eq(Some("t"), "t", "0", "1"), 9, None).is_err());
    }

    #[test]
    fn hostile_3d_formulas_and_ranges_are_refused() {
        let vals = BTreeMap::new();
        for (x, y, z, a, b) in [
            ("t", "t", "sqrt(t)", "-1", "1"),
            ("t", "t", "1 / t", "-1", "1"),
            ("t", "t", "t", "0", "0"),
            ("t", "t", "t", "0", "1e300"),
            ("t", "t", "t", "0", "nan"),
            ("t", "t", "1e300 * t", "0", "1"),
            ("5", "5", "5", "0", "1"),
            ("t", "sin(1e5 * t)", "t", "0", "1000"),
        ] {
            assert!(fit3(&vals, &eq3(x, y, z, a, b)).is_err(), "{x} {y} {z} {a}..{b}");
        }
        let long = "t + ".repeat(400) + "t";
        assert!(fit3(&vals, &eq3("t", "t", &long, "0", "1")).is_err());
    }
}
