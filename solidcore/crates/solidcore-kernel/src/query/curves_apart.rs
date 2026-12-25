//! How far one curve lies from another, all along it: stations of the first at even steps of its
//! length, each with the nearest point of the second. Where the second ends beside a station, or
//! lies farther off than asked, the two are not compared there, and that stretch is found to a
//! rounding of its length. The length-weighted mean and the largest distance are of the stretches
//! compared. Both curves are the exact ones, given as the pieces they are made of; a point beside
//! a curve in space is on no side of it, so no distance has a sign.
//!
//! Upstream: none (not in SMLib).
//!
//! | Rust | Upstream |
//! |------|----------|
//! | [`curves_apart`] | (none) |
//!
//! Deviations: no upstream counterpart. [`crate::query::deviation::curve_deviation`] measures one
//! whole curve against another whole one at even steps of its parameter, and knows no ends.
//! Bounded: at most [`MAX_STEPS`] steps and one a piece; no recursion.

use cad_geom::ellipse_distance as conic;

use crate::curve::curve::Curve;
use crate::curve::from_parameters::{from_parameters, EdgeCurve};
use crate::error::{Result, SolidError};
use crate::eval::Curve as Record;

use crate::geom::extent3d::Extent3d;
use crate::geom::global_solver::SolverOperation;
use crate::kernel::Kernel;
use crate::math::{Point3, Vec3, EFF_ZERO};
use crate::nurbs::b_spline_curve::BoundingBoxRequest;
use crate::query::api_queries::curve_arc_length;

const OP: &str = "query::curves_apart";

/// The fewest and the most steps the first curve is measured in, whatever the spacing asked.
pub const MIN_STEPS: f64 = 64.0;
/// See [`MIN_STEPS`].
pub const MAX_STEPS: f64 = 10_000.0;
/// How near two pieces' ends are to be one point of their curve, mm: the ends of an edge's pieces
/// meet within its body's tolerance.
const JOINED: f64 = 1e-3;
/// How near a foot is to an end to be that end, mm; the drop snaps to an end within half of it.
const AT_END: f64 = 2e-6;
/// The halvings that find where a compared stretch ends, and the golden-section steps that follow
/// the largest distance to its peak: both take a step far below what a length is measured to.
const HALVINGS: usize = 32;
/// See [`HALVINGS`].
const PEAK_STEPS: usize = 44;
/// What a golden-section step keeps of its bracket.
const GOLDEN: f64 = 0.618_033_988_749_894_9;

/// A curve as the pieces it is made of, in any order: each a curve and its interval on it.
pub type Pieces<'a> = &'a [(Record, [f64; 2])];

/// What [`curves_apart`] is asked, in mm.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ApartAsked {
    /// The most length of the first curve between two stations ([`MIN_STEPS`], [`MAX_STEPS`]).
    pub spacing: f64,
    /// How far past an end of the second curve a point still counts as opposite it.
    pub past: f64,
    /// The farthest a point may lie from the second curve to be compared with it.
    pub within: Option<f64>,
}

/// A station of the first curve and the nearest point of the second.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ApartStation {
    /// The piece of the first curve the station is on.
    pub piece: usize,
    /// The length of that piece from the station before it; 0 at the piece's first.
    pub step: f64,
    /// The station.
    pub point: Point3,
    /// The nearest point of the second curve.
    pub foot: Point3,
    /// How far apart they are. Past an end of the second curve, by no more than asked, the
    /// distance across the end's direction, so the least step past it counts for nothing.
    pub distance: f64,
    /// Whether the two are compared here: not past an end of the second curve by more than asked,
    /// nor farther from it than asked.
    pub compared: bool,
}

/// How far a curve lies from another ([`curves_apart`]).
#[derive(Clone, Debug, PartialEq)]
pub struct CurvesApart {
    /// The stations, piece by piece and in order along each.
    pub stations: Vec<ApartStation>,
    /// Which of them has the largest distance compared; `None` where nothing is.
    pub largest: Option<usize>,
    /// The mean distance over the length compared; `None` where nothing is.
    pub mean: Option<f64>,
    /// The first curve's length, and how much of it is compared.
    pub length: f64,
    /// See [`CurvesApart::length`].
    pub compared: f64,
    /// The spacing measured at: the one asked, unless that made too few steps or too many.
    pub spacing: f64,
}

/// A piece of the second curve.
struct Piece {
    made: EdgeCurve,
    /// An ellipse that is no circle, with its range: its nearest point is certified in closed form,
    /// where a drop solves for it from the start its curve's cache gives.
    ellipse: Option<(conic::Ellipse, [f64; 2])>,
    /// A box that holds it.
    reach: Extent3d,
}

/// An end of the second curve that no other piece carries on from, with the way out of the curve
/// there: `None` where it has no direction.
struct End {
    at: Point3,
    out: Option<Vec3>,
}

/// The second curve, for the many points one call asks about.
struct Other {
    pieces: Vec<Piece>,
    /// Each piece's two ends: points of the curve whatever a solve finds.
    ends: Vec<Point3>,
    open: Vec<End>,
}

fn invalid(reason: &'static str) -> SolidError {
    SolidError::invalid_input(OP, reason)
}

fn values(p: Point3) -> cad_values::Vec3 {
    cad_values::Vec3::new(p.x, p.y, p.z)
}

/// `record` as an ellipse whose radii differ.
fn ellipse(record: &Record) -> Option<conic::Ellipse> {
    match record {
        Record::Ellipse { frame, radii } if radii[0] != radii[1] => {
            Some(conic::Ellipse::from_frame(
                frame.origin.into(),
                frame.x_axis.into(),
                frame.y_axis.into(),
                radii[0],
                radii[1],
            ))
        }
        _ => None,
    }
}

/// The unit direction out of `made` at its end `t`, `last` for the end its parameter runs to.
fn way_out(k: &Kernel, made: &EdgeCurve, t: f64, last: bool) -> Result<Option<Vec3>> {
    let derivs = made.curve.evaluate(k, t, 1, last, false)?;
    Ok(derivs.get(1).copied().and_then(|d| {
        let speed = d.length();
        let way = if last { 1.0 } else { -1.0 };
        (speed > EFF_ZERO && speed.is_finite()).then(|| d * (way / speed))
    }))
}

impl Other {
    fn of(k: &Kernel, pieces: Pieces<'_>) -> Result<Other> {
        let mut out = Other {
            pieces: Vec::new(),
            ends: Vec::new(),
            open: Vec::new(),
        };
        let mut ways = Vec::new();
        for (record, interval) in pieces {
            let made = from_parameters(k, record, *interval)?;
            let boxes = BoundingBoxRequest {
                normal: true,
                pseudo: false,
                polar: false,
            };
            let reach = made
                .curve
                .calculate_bounding_box(k, &made.interval, boxes, true)?
                .normal
                .ok_or_else(|| invalid("a piece of the second curve has no box"))?;
            for (t, last) in [(made.interval.min(), false), (made.interval.max(), true)] {
                out.ends.push(made.curve.evaluate_point(k, t)?);
                ways.push(way_out(k, &made, t, last)?);
            }
            out.pieces.push(Piece {
                made,
                ellipse: ellipse(record).map(|e| (e, *interval)),
                reach,
            });
        }
        for (i, (&at, &way)) in out.ends.iter().zip(&ways).enumerate() {
            let carried_on = out
                .ends
                .iter()
                .enumerate()
                .any(|(j, other)| j != i && at.distance(*other) <= JOINED);
            if !carried_on {
                out.open.push(End { at, out: way });
            }
        }
        Ok(out)
    }

    /// The point of the curve nearest `p`.
    fn nearest(&self, k: &Kernel, p: Point3) -> Result<Point3> {
        let mut best: Option<(f64, Point3)> = None;
        let mut take = |foot: Point3| {
            let d = p.distance(foot);
            if best.is_none_or(|(least, _)| d < least) {
                best = Some((d, foot));
            }
            best.map_or(f64::INFINITY, |(least, _)| least)
        };
        let mut least = f64::INFINITY;
        for &end in &self.ends {
            least = take(end);
        }
        let here = Extent3d::from_points(p, p);
        for piece in &self.pieces {
            if piece.reach.min_distance(&here) > least {
                continue;
            }
            let foot = match &piece.ellipse {
                Some((e, range)) => {
                    let stopped = || k.check_cancelled(OP).is_err();
                    conic::closest_over(e, *range, &conic::Target::Point(values(p)), &stopped)
                        .map_err(|conic::Cancelled| SolidError::Cancelled { operation: OP })?
                        .map(|c| Point3::new(c.on_ellipse.x, c.on_ellipse.y, c.on_ellipse.z))
                }
                None => {
                    let dropped = piece.made.curve.drop_point(
                        k,
                        &piece.made.interval,
                        p,
                        None,
                        AT_END / 2.0,
                        None,
                        SolverOperation::Minimize,
                    )?;
                    if dropped.success {
                        Some(piece.made.curve.evaluate_point(k, dropped.parameter)?)
                    } else {
                        None
                    }
                }
            };
            if let Some(foot) = foot {
                least = take(foot);
            }
        }
        best.map(|(_, foot)| foot)
            .ok_or_else(|| invalid("the second curve has no piece"))
    }

    /// `p` against the curve: the nearest point, the distance and whether they are compared.
    fn against(&self, k: &Kernel, p: Point3, asked: &ApartAsked) -> Result<(Point3, f64, bool)> {
        let foot = self.nearest(k, p)?;
        let off = p - foot;
        let mut distance = off.length();
        if !distance.is_finite() {
            return Err(invalid("a station is not finite"));
        }
        let mut opposite = true;
        let end = self.open.iter().find(|e| e.at.distance(foot) <= AT_END);
        if let Some(out) = end.and_then(|e| e.out) {
            let past = off.dot(out);
            if past > asked.past {
                opposite = false;
            } else if past > 0.0 {
                distance = (off - out * past).length();
            }
        }
        let near = asked.within.is_none_or(|w| distance <= w);
        Ok((foot, distance, opposite && near))
    }
}

/// A station with its parameter on its piece.
#[derive(Clone, Copy)]
struct Walked {
    t: f64,
    at: ApartStation,
}

/// The first curve's piece being measured.
struct Walk<'a> {
    k: &'a Kernel,
    curve: &'a Curve,
    /// The end of the piece's interval.
    end: f64,
    piece: usize,
    other: &'a Other,
    asked: &'a ApartAsked,
}

impl Walk<'_> {
    fn at(&self, t: f64, step: f64) -> Result<Walked> {
        let point = self.curve.evaluate_point(self.k, t)?;
        let (foot, distance, compared) = self.other.against(self.k, point, self.asked)?;
        let at = ApartStation {
            piece: self.piece,
            step,
            point,
            foot,
            distance,
            compared,
        };
        Ok(Walked { t, at })
    }

    /// The station `step` of the length on from `from`.
    fn on(&self, from: &Walked, step: f64) -> Result<Walked> {
        self.k.check_cancelled(OP)?;
        let ahead = self
            .curve
            .find_parameter_at_arc_length(self.k, from.t, step)?;
        self.at(ahead.end_param.max(from.t).min(self.end), step)
    }

    /// The last station from `from` that is compared as it is, and the first that is not, where
    /// the station `length` on from it is not.
    fn change(&self, from: &Walked, length: f64) -> Result<[Walked; 2]> {
        let (mut same, mut other) = (0.0, length);
        for _ in 0..HALVINGS {
            let middle = 0.5 * (same + other);
            if self.on(from, middle)?.at.compared == from.at.compared {
                same = middle;
            } else {
                other = middle;
            }
        }
        let last = self.on(from, same)?;
        let mut first = self.on(from, other)?;
        first.at.step = other - same;
        Ok([last, first])
    }

    /// The largest distance compared within `length` on from `from`, and how far on it is.
    fn peak(&self, from: &Walked, length: f64) -> Result<(f64, Walked)> {
        let read = |s: f64| -> Result<(f64, Walked)> {
            let station = self.on(from, s)?;
            let value = if station.at.compared {
                station.at.distance
            } else {
                f64::NEG_INFINITY
            };
            Ok((value, station))
        };
        let (mut lo, mut hi) = (0.0, length);
        let mut left = hi - GOLDEN * (hi - lo);
        let mut right = lo + GOLDEN * (hi - lo);
        let (mut at_left, mut at_right) = (read(left)?, read(right)?);
        for _ in 0..PEAK_STEPS {
            if at_left.0 >= at_right.0 {
                hi = right;
                (right, at_right) = (left, at_left);
                left = hi - GOLDEN * (hi - lo);
                at_left = read(left)?;
            } else {
                lo = left;
                (left, at_left) = (right, at_right);
                right = lo + GOLDEN * (hi - lo);
                at_right = read(right)?;
            }
        }
        Ok(if at_left.0 >= at_right.0 {
            (left, at_left.1)
        } else {
            (right, at_right.1)
        })
    }
}

/// How far curve `a` lies from curve `b`, all along `a` (module notes).
///
/// The largest distance is the largest at a station, followed to its peak between the stations
/// beside it; the mean takes the distance to run evenly from one station to the next.
///
/// # Errors
///
/// `InvalidInput` for a spacing that is no length, a `past` or a `within` not finite or below
/// zero, a curve without a piece or a first one without a length; those of [`from_parameters`]
/// (`Unsupported` for a traced intersection curve), the lengths and the evaluations; `Cancelled`.
pub fn curves_apart(
    k: &Kernel,
    a: Pieces<'_>,
    b: Pieces<'_>,
    asked: &ApartAsked,
) -> Result<CurvesApart> {
    let length_or_none = |v: f64| v.is_finite() && v >= 0.0;
    if !(asked.spacing.is_finite() && asked.spacing > 0.0) {
        return Err(invalid("a spacing finite and positive"));
    }
    if !length_or_none(asked.past) || !asked.within.is_none_or(length_or_none) {
        return Err(invalid("a reach finite and not negative"));
    }
    let other = Other::of(k, b)?;
    let mut runs = Vec::new();
    let mut length = 0.0;
    for (record, interval) in a {
        let made = from_parameters(k, record, *interval)?;
        let own = curve_arc_length(k, &made.curve, &made.interval)?;
        length += own;
        runs.push((made, own));
    }
    if !(length.is_finite() && length > 0.0) {
        return Err(invalid("a first curve with a length"));
    }
    let spacing = asked
        .spacing
        .min(length / MIN_STEPS)
        .max(length / MAX_STEPS);
    let mut stations: Vec<Walked> = Vec::new();
    for (piece, (made, own)) in runs.iter().enumerate() {
        let walk = walk(k, made, piece, &other, asked);
        let steps = (own / spacing).ceil().max(1.0);
        let step = own / steps;
        let mut last = walk.at(made.interval.min(), 0.0)?;
        stations.push(last);
        let mut i = 1.0;
        while i <= steps {
            let mut next = if i < steps {
                walk.on(&last, step)?
            } else {
                walk.at(walk.end, step)?
            };
            let here = next;
            if next.at.compared != last.at.compared {
                let change = walk.change(&last, step)?;
                next.at.step -= change.iter().map(|s| s.at.step).sum::<f64>();
                next.at.step = next.at.step.max(0.0);
                stations.extend(change);
            }
            stations.push(next);
            last = here;
            i += 1.0;
        }
    }
    follow_the_largest(&mut stations, |piece| {
        runs.get(piece)
            .map(|(made, _)| walk(k, made, piece, &other, asked))
    })?;
    let stations: Vec<ApartStation> = stations.into_iter().map(|s| s.at).collect();
    let (mut compared, mut sum) = (0.0, 0.0);
    for (from, to) in stations.iter().zip(stations.iter().skip(1)) {
        if from.piece == to.piece && from.compared && to.compared {
            compared += to.step;
            sum += to.step * 0.5 * (from.distance + to.distance);
        }
    }
    Ok(CurvesApart {
        largest: largest(stations.iter()),
        mean: (compared > 0.0).then(|| sum / compared),
        stations,
        length,
        compared,
        spacing,
    })
}

fn walk<'a>(
    k: &'a Kernel,
    made: &'a EdgeCurve,
    piece: usize,
    other: &'a Other,
    asked: &'a ApartAsked,
) -> Walk<'a> {
    Walk {
        k,
        curve: &made.curve,
        end: made.interval.max(),
        piece,
        other,
        asked,
    }
}

/// Which of `stations` has the largest distance compared, the first of equal ones.
fn largest<'a>(stations: impl Iterator<Item = &'a ApartStation>) -> Option<usize> {
    let mut best: Option<(usize, f64)> = None;
    for (i, s) in stations.enumerate().filter(|(_, s)| s.compared) {
        if best.is_none_or(|(_, d)| s.distance > d) {
            best = Some((i, s.distance));
        }
    }
    best.map(|(i, _)| i)
}

/// Puts a station at the peak of the largest distance, where that lies between two stations.
fn follow_the_largest<'a>(
    stations: &mut Vec<Walked>,
    walk: impl Fn(usize) -> Option<Walk<'a>>,
) -> Result<()> {
    let Some(top) = largest(stations.iter().map(|s| &s.at)) else {
        return Ok(());
    };
    let Some(&highest) = stations.get(top) else {
        return Ok(());
    };
    let Some(walk) = walk(highest.at.piece) else {
        return Ok(());
    };
    let beside = |i: Option<usize>| {
        i.and_then(|i| stations.get(i))
            .filter(|s| s.at.piece == highest.at.piece && s.at.compared)
    };
    let before = beside(top.checked_sub(1)).copied();
    let after = beside(top.checked_add(1)).map(|s| s.at.step);
    let to_top = before.map_or(0.0, |_| highest.at.step);
    let reach = to_top + after.unwrap_or(0.0);
    if reach <= 0.0 {
        return Ok(());
    }
    let (along, mut peak) = walk.peak(&before.unwrap_or(highest), reach)?;
    if !peak.at.compared || peak.at.distance <= highest.at.distance {
        return Ok(());
    }
    // The peak splits the step it lies in.
    let (at, step) = if along < to_top {
        (top, along)
    } else {
        (top + 1, along - to_top)
    };
    peak.at.step = step;
    if let Some(next) = stations.get_mut(at) {
        next.at.step = (next.at.step - step).max(0.0);
    }
    stations.insert(at, peak);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::eval::Frame;
    use core::f64::consts::PI;

    fn line(start: [f64; 3], end: [f64; 3]) -> (Record, [f64; 2]) {
        (Record::Line { start, end }, [0.0, 1.0])
    }

    /// An arc in the plane z = 0 about `(x, 0, 0)`.
    fn arc(x: f64, radius: f64, range: [f64; 2]) -> (Record, [f64; 2]) {
        (
            Record::Circle {
                frame: flat([x, 0.0, 0.0]),
                radius,
            },
            range,
        )
    }

    fn flat(origin: [f64; 3]) -> Frame {
        Frame {
            origin,
            x_axis: [1.0, 0.0, 0.0],
            y_axis: [0.0, 1.0, 0.0],
        }
    }

    fn apart(a: Pieces<'_>, b: Pieces<'_>, within: Option<f64>) -> CurvesApart {
        let asked = ApartAsked {
            spacing: 0.5,
            past: 0.01,
            within,
        };
        curves_apart(&Kernel::default(), a, b, &asked).unwrap()
    }

    fn top(g: &CurvesApart) -> ApartStation {
        g.stations[g.largest.unwrap()]
    }

    #[track_caller]
    fn near(a: f64, b: f64, tol: f64) {
        assert!((a - b).abs() <= tol, "{a} is not {b} within {tol}");
    }

    /// Two parallel lines 0.3 apart are 0.3 apart everywhere, however the second one runs.
    #[test]
    fn parallel_lines_are_as_far_apart_everywhere() {
        let a = [line([0.0, 0.0, 0.0], [40.0, 0.0, 0.0])];
        for b in [
            line([0.0, 0.3, 0.0], [40.0, 0.3, 0.0]),
            line([40.0, 0.0, -0.3], [0.0, 0.0, -0.3]),
        ] {
            let g = apart(&a, &[b], None);
            assert!(g.stations.iter().all(|s| s.compared));
            near(top(&g).distance, 0.3, 1e-12);
            near(g.mean.unwrap(), 0.3, 1e-12);
            near(g.length, 40.0, 1e-9);
            near(g.compared, 40.0, 1e-9);
            assert_eq!((g.stations.len(), g.spacing), (81, 0.5));
        }
    }

    /// A line that rises from 0 to 0.4 over a flat one runs from 0 to 0.4 away, 0.2 in the mean.
    /// Measured the other way, the distance is square to the tilted one: 0.4 cos θ, tan θ = 0.01.
    #[test]
    fn a_tilted_line_is_farthest_at_its_end() {
        let flat = [line([-1.0, 0.0, 0.0], [41.0, 0.0, 0.0])];
        let tilted = [line([0.0, 0.0, 0.0], [40.0, 0.0, 0.4])];
        let g = apart(&tilted, &flat, None);
        near(top(&g).distance, 0.4, 1e-12);
        near(g.mean.unwrap(), 0.2, 1e-9);
        assert_eq!((top(&g).point.x, top(&g).foot.x), (40.0, 40.0));
        let level = [line([0.0, 0.0, 0.0], [40.0, 0.0, 0.0])];
        let g = apart(&level, &tilted, None);
        near(top(&g).distance, 0.4 / 1.0001_f64.sqrt(), 1e-9);
    }

    /// Arcs of radius 20 and 20.5: 0.5 apart everywhere about one centre. With the centres 0.5
    /// apart too, a point of the first at angle t is √(400.25 - 20 cos t) from the second's, so
    /// the distance runs from 1 at t = 0 to 0 at t = π.
    #[test]
    fn arcs_of_different_radius() {
        let a = [arc(0.0, 20.0, [0.0, PI])];
        let g = apart(&a, &[arc(0.0, 20.5, [-0.1, 3.3])], None);
        near(top(&g).distance, 0.5, 1e-9);
        near(g.mean.unwrap(), 0.5, 1e-9);
        near(g.length, 20.0 * PI, 1e-9);
        let g = apart(&a, &[arc(0.5, 20.5, [-0.1, 3.3])], None);
        near(top(&g).distance, 1.0, 1e-9);
        for s in &g.stations {
            let t = s.point.y.atan2(s.point.x);
            near(s.distance, 20.5 - (400.25 - 20.0 * t.cos()).sqrt(), 1e-9);
        }
    }

    /// Past the end of a shorter curve nothing is compared: 30 of 50, and the 0.01 past the end
    /// that still counts, where the distance stays the one across. The break is found between the
    /// stations, and a limit's as well: 0.2 of a rise of 0.4 over 40 is at 20.
    #[test]
    fn a_curve_ends_beside_a_longer_one() {
        let long = [line([0.0, 0.0, 0.0], [50.0, 0.0, 0.0])];
        for off in [0.0, 0.3, 7.0] {
            let g = apart(&long, &[line([30.0, off, 0.0], [0.0, off, 0.0])], None);
            near(g.compared, 30.01, 1e-6);
            near(top(&g).distance, off, 1e-12);
            near(g.mean.unwrap(), off, 1e-12);
            let rest = g.stations.iter().find(|s| !s.compared).unwrap();
            near(rest.point.x, 30.01, 1e-6);
            assert!(g.stations.iter().all(|s| s.compared == (s.point.x < 30.01)));
            near(g.stations.iter().map(|s| s.step).sum(), 50.0, 1e-9);
        }
        let tilted = [line([0.0, 0.0, 0.0], [40.0, 0.0, 0.4])];
        let g = apart(&tilted, &long, Some(0.2));
        near(g.compared, 0.5 * g.length, 1e-6);
        near(top(&g).distance, 0.2, 1e-7);
        near(g.mean.unwrap(), 0.1, 1e-7);
        // nothing at all within the limit
        let g = apart(&long, &[line([0.0, 3.0, 0.0], [50.0, 3.0, 0.0])], Some(1.0));
        assert_eq!((g.largest, g.mean, g.compared), (None, None, 0.0));
    }

    /// The pieces of a curve are one curve, in any order: a square of four lines round a circle
    /// has no end, its corners are √2 r - r from it, and a side's middle touches. A circle whose
    /// ends meet has none either.
    #[test]
    fn pieces_carry_on_from_each_other() {
        let corner = |i: usize| [[5.0, 5.0], [-5.0, 5.0], [-5.0, -5.0], [5.0, -5.0]][i % 4];
        let side = |i: usize| {
            let ([ax, ay], [bx, by]) = (corner(i), corner(i + 1));
            line([ax, ay, 0.0], [bx, by, 0.0])
        };
        let square = [side(2), side(0), side(3), side(1)];
        let circle = [arc(0.0, 5.0, [0.0, 2.0 * PI])];
        let g = apart(&square, &circle, None);
        near(g.compared, 40.0, 1e-9);
        near(top(&g).distance, 5.0 * (2.0_f64.sqrt() - 1.0), 1e-9);
        assert_eq!(g.stations.iter().filter(|s| s.step == 0.0).count(), 4);
        let g = apart(&circle, &square, None);
        near(g.compared, 10.0 * PI, 1e-9);
        // the point at 45° is 5 - 5/√2 inside both sides: between two stations of the circle
        near(top(&g).distance, 5.0 - 5.0 * 0.5_f64.sqrt(), 1e-9);
    }

    /// Splines and ellipses, against the nearest of a million points of the curve.
    #[test]
    fn a_spline_and_an_ellipse_measure_to_their_nearest_point() {
        let ellipse = Record::Ellipse {
            frame: flat([0.0; 3]),
            radii: [12.0, 3.0],
        };
        let spline = Record::Spline {
            knots: vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0],
            points: vec![
                [-10.0, 6.0, 2.0],
                [-2.0, -9.0, 1.0],
                [4.0, 14.0, -1.0],
                [11.0, 1.0, 0.0],
            ],
        };
        let ellipse = [(ellipse, [0.0, 2.0 * PI])];
        let spline = [(spline, [0.0, 1.0])];
        let k = Kernel::default();
        for (a, b) in [(&spline, &ellipse), (&ellipse, &spline)] {
            let g = apart(a, b, None);
            let made = from_parameters(&k, &b[0].0, b[0].1).unwrap();
            let (lo, hi) = (made.interval.min(), made.interval.max());
            let many: Vec<Point3> = (0..=20_000)
                .map(|i| {
                    let t = lo + (hi - lo) * f64::from(i) / 20_000.0;
                    made.curve.evaluate_point(&k, t).unwrap()
                })
                .collect();
            for s in g.stations.iter().step_by(7).filter(|s| s.compared) {
                let least = many
                    .iter()
                    .map(|q| q.distance(s.point))
                    .fold(f64::MAX, f64::min);
                near(s.distance, least, 1e-3);
                near(s.point.distance(s.foot), s.distance, 1e-2);
            }
        }
    }

    #[test]
    fn what_is_no_length_is_refused() {
        let k = Kernel::default();
        let a = [line([0.0; 3], [1.0, 0.0, 0.0])];
        let good = ApartAsked {
            spacing: 0.5,
            past: 0.01,
            within: None,
        };
        assert!(curves_apart(&k, &a, &a, &good).is_ok());
        assert!(curves_apart(&k, &[], &a, &good).is_err());
        assert!(curves_apart(&k, &a, &[], &good).is_err());
        for bad in [
            ApartAsked {
                spacing: 0.0,
                ..good
            },
            ApartAsked {
                past: f64::NAN,
                ..good
            },
            ApartAsked {
                within: Some(-1.0),
                ..good
            },
        ] {
            assert!(curves_apart(&k, &a, &a, &bad).is_err(), "{bad:?}");
        }
    }
}
