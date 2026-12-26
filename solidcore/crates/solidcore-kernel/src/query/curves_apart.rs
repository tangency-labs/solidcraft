//! How far one curve lies from another, all along it: stations of the first at even steps of its
//! length, closer round the bends of a spline, each with the nearest point of the second. Where the
//! second ends beside a station, or lies farther off than asked, the two are not compared there, and
//! that stretch is found to a rounding of its length, also where it lies between two stations: past
//! an end from where the first curve crosses the plane square to that end, and past the farthest
//! asked from where the distance turns in the step. The length-weighted mean and the largest
//! distance are of the stretches compared. Both curves are the exact ones, given as the pieces they
//! are made of; a point beside a curve in space is on no side of it, so no distance has a sign.
//!
//! Upstream: none (not in SMLib).
//!
//! | Rust | Upstream |
//! |------|----------|
//! | [`curves_apart`] | (none) |
//!
//! Deviations: no upstream counterpart. [`crate::query::deviation::curve_deviation`] measures one
//! whole curve against another whole one at even steps of its parameter, and knows no ends.
//! Bounded: at most twice [`MAX_STEPS`] steps and one a piece, in a step as many stretches as the
//! first curve crosses planes there, and at most `FOLLOWED` of the steps followed to a peak; no
//! recursion.

use cad_geom::ellipse_distance as conic;

use crate::curve::curve::Curve;
use crate::curve::from_parameters::{from_parameters, EdgeCurve};
use crate::error::{Result, SolidError};
use crate::eval::Curve as Record;

use crate::geom::extent1d::Extent1d;
use crate::geom::extent3d::Extent3d;
use crate::geom::global_solver::SolverOperation;
use crate::intersect::api_intersectors::curve_plane_parameters;
use crate::kernel::Kernel;
use crate::math::{Point3, Vec3, EFF_ZERO};
use crate::nurbs::b_spline_curve::BoundingBoxRequest;
use crate::query::api_queries::curve_arc_length;

const OP: &str = "query::curves_apart";

/// The fewest and the most steps the first curve is measured in, whatever the spacing asked.
pub const MIN_STEPS: f64 = 64.0;
/// See [`MIN_STEPS`].
pub const MAX_STEPS: f64 = 10_000.0;
/// The parts from one knot of the first curve to the next that each have a step of their own, as far
/// as [`MAX_STEPS`] allows. They are even in the curve's parameter, which runs slower where the
/// curve bends tighter: a cubic has about one bend between two knots, however many it has in all.
const KNOT_PARTS: f64 = 8.0;
/// How near two pieces' ends are to be one point of their curve, mm: the ends of an edge's pieces
/// meet within its body's tolerance.
const JOINED: f64 = 1e-3;
/// The part of its own length within which a piece's end must meet another to carry on from it: the
/// two ends of a short open piece, however near, are about its whole length apart.
const JOINED_PART: f64 = 0.5;
/// How near a foot is to an end to be that end, mm; the drop snaps to an end within half of it.
const AT_END: f64 = 2e-6;
/// The halvings that find where a compared stretch ends or a distance turns, and the golden-section
/// steps that find where it turns the most: both take a step far below what a length is measured to.
const HALVINGS: usize = 32;
/// See [`HALVINGS`].
const PEAK_STEPS: usize = 44;
/// The halvings of a whole piece that find a place on it by its length.
const PLACE_HALVINGS: usize = 48;
/// How far from the length asked, for each mm of it and one more, a place on a curve may be found.
const OFF_PLACE: f64 = 1e-6;
/// The most steps the largest distance is looked for in, the most promising first.
const FOLLOWED: usize = 256;
/// How much the distances round a step differ at least, mm, for a peak to be looked for in it: less
/// is what is left of two curves as far apart all along.
const FLAT: f64 = 1e-9;
/// How much the way the distance changes at both ends of a step may add to the mean of the two, as a
/// part of it: with more, the distance bends too much in the step for that to tell, or it is so
/// small that rounding turns the way across.
const SURE_BULGE: f64 = 0.125;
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
    /// The spacing measured at: the one asked, unless that made too few steps or too many. Round
    /// the bends of a spline the stations are closer.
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

/// An end of the second curve that no piece carries on from, with the way out of the curve there:
/// `None` where it has no direction.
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

/// The unit direction out of `made` at its end `t`, `last` for the end its parameter runs to: that
/// of the stretch inside the interval, also where the curve comes to rest there (its first
/// derivative is zero, as at a doubled end point of a spline).
fn way_out(k: &Kernel, made: &EdgeCurve, t: f64, last: bool) -> Result<Option<Vec3>> {
    let derivs = made.curve.evaluate(k, t, 1, !last, true)?;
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
        // each end's way out, and how near another end has to be to carry on from it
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
            let own = curve_arc_length(k, &made.curve, &made.interval)?;
            let joined = JOINED.min(JOINED_PART * own);
            for (t, last) in [(made.interval.min(), false), (made.interval.max(), true)] {
                out.ends.push(made.curve.evaluate_point(k, t)?);
                ways.push((way_out(k, &made, t, last)?, joined));
            }
            out.pieces.push(Piece {
                made,
                ellipse: ellipse(record).map(|e| (e, *interval)),
                reach,
            });
        }
        for (i, (&at, &(way, joined))) in out.ends.iter().zip(&ways).enumerate() {
            let carried_on = out
                .ends
                .iter()
                .enumerate()
                .any(|(j, other)| j != i && at.distance(*other) < joined);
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
            let foot = if let Some((e, range)) = &piece.ellipse {
                let stopped = || k.check_cancelled(OP).is_err();
                conic::closest_over(e, *range, &conic::Target::Point(values(p)), &stopped)
                    .map_err(|conic::Cancelled| SolidError::Cancelled { operation: OP })?
                    .map(|c| Point3::new(c.on_ellipse.x, c.on_ellipse.y, c.on_ellipse.z))
            } else {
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
            };
            if let Some(foot) = foot {
                least = take(foot);
            }
        }
        best.map(|(_, foot)| foot)
            .ok_or_else(|| invalid("the second curve has no piece"))
    }

    /// The parameters, in order, at which `made` crosses the planes square to the open ends, `past`
    /// beyond each: where a point stops being opposite the curve, and nowhere else does it for an
    /// end.
    fn crossings(&self, k: &Kernel, made: &EdgeCurve, past: f64) -> Result<Vec<f64>> {
        let mut out = Vec::new();
        for (end, way) in self.open.iter().filter_map(|e| Some((e.at, e.out?))) {
            let at = end + way * past;
            out.extend(curve_plane_parameters(
                k,
                &made.curve,
                &made.interval,
                at,
                way,
            )?);
        }
        out.sort_by(f64::total_cmp);
        Ok(out)
    }

    /// `p` against the curve: the nearest point, the way across from it, whose length is the
    /// distance, and whether they are compared.
    fn against(&self, k: &Kernel, p: Point3, asked: &ApartAsked) -> Result<(Point3, Vec3, bool)> {
        let foot = self.nearest(k, p)?;
        let off = p - foot;
        let mut across = off;
        if !off.length().is_finite() {
            return Err(invalid("a station is not finite"));
        }
        let mut opposite = true;
        for end in self.open.iter().filter(|e| e.at.distance(foot) <= AT_END) {
            let Some(out) = end.out else {
                // no direction to tell beside it from past it: only what is as near as that counts
                opposite &= off.length() <= asked.past;
                continue;
            };
            let past = off.dot(out);
            if past > asked.past {
                opposite = false;
            } else if past > 0.0 {
                across = off - out * past;
            }
        }
        let near = asked.within.is_none_or(|w| across.length() <= w);
        Ok((foot, across, opposite && near))
    }
}

/// A station with its parameter on its piece, and the way across to it ([`Other::against`]).
#[derive(Clone, Copy)]
struct Walked {
    t: f64,
    across: Vec3,
    at: ApartStation,
}

/// The first curve's piece being measured.
struct Walk<'a> {
    k: &'a Kernel,
    curve: &'a Curve,
    /// Where the stretch walked ends.
    end: f64,
    piece: usize,
    other: &'a Other,
    asked: &'a ApartAsked,
}

impl Walk<'_> {
    fn at(&self, t: f64, step: f64) -> Result<Walked> {
        let point = self.curve.evaluate_point(self.k, t)?;
        let (foot, across, compared) = self.other.against(self.k, point, self.asked)?;
        let at = ApartStation {
            piece: self.piece,
            step,
            point,
            foot,
            distance: across.length(),
            compared,
        };
        Ok(Walked { t, across, at })
    }

    /// The station `step` of the length on from `from`.
    fn on(&self, from: &Walked, step: f64) -> Result<Walked> {
        self.k.check_cancelled(OP)?;
        self.at(self.ahead(from.t, step)?, step)
    }

    /// The length from the parameter `from` to `to`.
    fn length(&self, from: f64, to: f64) -> Result<f64> {
        curve_arc_length(self.k, self.curve, &Extent1d::from_raw(from, to))
    }

    /// The parameter `step` of the length on from `t`, or the end where that is nearer. The solve
    /// for it goes by the curve's speed, which a tight bend changes so much that it can step back
    /// past `t`, or stop elsewhere: its place is measured, and found by halving where it is wrong.
    fn ahead(&self, t: f64, step: f64) -> Result<f64> {
        match self.curve.find_parameter_at_arc_length(self.k, t, step) {
            Ok(found) => {
                let to = found.end_param.max(t).min(self.end);
                let off = self.length(t, to)? - step;
                if off.abs() <= OFF_PLACE * (1.0 + step) || (off < 0.0 && to >= self.end) {
                    return Ok(to);
                }
            }
            Err(SolidError::InvalidInput { .. }) => {}
            Err(e) => return Err(e),
        }
        let (mut lo, mut hi, mut left) = (t, self.end, step);
        for _ in 0..PLACE_HALVINGS {
            let middle = 0.5 * (lo + hi);
            let on = self.length(lo, middle)?;
            if on <= left {
                left -= on;
                lo = middle;
            } else {
                hi = middle;
            }
        }
        Ok(0.5 * (lo + hi))
    }

    /// How fast the distance grows along the curve at `w`, for each mm of the stretch ahead of it or
    /// of the one behind; `None` where the curve comes to rest, and where the two curves meet.
    fn slope(&self, w: &Walked, ahead: bool) -> Result<Option<f64>> {
        let derivs = self.curve.evaluate(self.k, w.t, 1, ahead, true)?;
        Ok(derivs.get(1).and_then(|along| {
            let size = along.length() * w.across.length();
            (size > EFF_ZERO && size.is_finite()).then(|| along.dot(w.across) / size)
        }))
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

    /// The stations from `last` on to `next`, `step` of the length on from it, without `last`:
    /// `next`, and before it those where the two curves start or stop being compared, with one in
    /// each stretch between them. `crossings` are those of [`Other::crossings`].
    fn step(
        &self,
        last: &Walked,
        next: Walked,
        step: f64,
        crossings: &[f64],
    ) -> Result<Vec<Walked>> {
        // Between two crossings no end changes what is compared: one place there tells.
        let inside = |t: &f64| *t > last.t && *t < next.t;
        let mut bounds: Vec<f64> = crossings.iter().copied().filter(inside).collect();
        let mut places = Vec::new();
        if !bounds.is_empty() {
            bounds.insert(0, last.t);
            bounds.push(next.t);
            for (from, to) in bounds.iter().zip(bounds.iter().skip(1)) {
                let t = 0.5 * (from + to);
                places.push((self.length(last.t, t)?.min(step), t));
            }
        }
        let mut out = Vec::new();
        // the place reached, and the last station taken, with how far on each is
        let (mut here, mut taken) = ((0.0, *last), (0.0, *last));
        let ends = places.into_iter().map(|(s, t)| (s, Some(t)));
        for (s, t) in ends.chain([(step, None)]) {
            let there = match t {
                Some(t) => self.at(t, 0.0)?,
                None => next,
            };
            let turn = self.turn(&here.1, &there, s - here.0)?;
            let turn = turn.map(|(on, place)| (here.0 + on, place, false));
            for (s, mut place, end) in turn.into_iter().chain([(s, there, t.is_none())]) {
                let mut from = taken.0;
                if place.at.compared != taken.1.at.compared {
                    for station in self.change(&taken.1, s - from)? {
                        from += station.at.step;
                        out.push(station);
                    }
                } else if !end {
                    continue;
                }
                place.at.step = (s - from).max(0.0);
                out.push(place);
                taken = (s, place);
            }
            here = (s, there);
        }
        Ok(out)
    }

    /// The place between `from` and `to`, `length` on from it, where the distance turns so far that
    /// the two are compared there though at neither, or not though at both, and how far on it is:
    /// where it runs down from both, or up, and the way between them is long enough for it.
    fn turn(&self, from: &Walked, to: &Walked, length: f64) -> Result<Option<(f64, Walked)>> {
        let Some(within) = self.asked.within else {
            return Ok(None);
        };
        let compared = from.at.compared;
        let up = if compared { 1.0 } else { -1.0 };
        let off = |w: &Walked| w.at.point.distance(w.at.foot);
        // The distance changes by no more than the way walked.
        let farthest = 0.5 * (off(from) + off(to) + up * length);
        let limit = within + if compared { 0.0 } else { self.asked.past };
        if compared != to.at.compared || up * (farthest - limit) <= 0.0 {
            return Ok(None);
        }
        // Along the curve at `w`, the stretch ahead of it or the one behind.
        let slope = |w: &Walked, ahead: bool| -> Result<f64> {
            let along = self.curve.evaluate(self.k, w.t, 1, ahead, true)?;
            Ok(along
                .get(1)
                .map_or(0.0, |d| d.dot(w.at.point - w.at.foot) * up))
        };
        if !(slope(from, true)? > 0.0 && slope(to, false)? < 0.0) {
            return Ok(None);
        }
        let turned = self.highest(from, length, |w| up * off(w))?;
        Ok(Some(turned).filter(|(_, w)| w.at.compared != compared))
    }

    /// The farthest place compared where the distance, which rises on from `from` and falls to `to`,
    /// turns between them.
    fn peak(&self, from: &Walked, to: &Walked) -> Result<Walked> {
        let (mut best, mut lo, mut hi) = (*from, from.t, to.t);
        for _ in 0..HALVINGS {
            self.k.check_cancelled(OP)?;
            let middle = self.at(0.5 * (lo + hi), 0.0)?;
            if middle.at.compared && middle.at.distance > best.at.distance {
                best = middle;
            }
            if self.slope(&middle, true)?.is_some_and(|up| up > 0.0) {
                lo = middle.t;
            } else {
                hi = middle.t;
            }
        }
        best.at.step = self.length(from.t, best.t)?.min(to.at.step);
        Ok(best)
    }

    /// Where `value` is highest within `length` on from `from`, and how far on that is.
    fn highest(
        &self,
        from: &Walked,
        length: f64,
        value: impl Fn(&Walked) -> f64,
    ) -> Result<(f64, Walked)> {
        let read = |s: f64| -> Result<(f64, Walked)> {
            let station = self.on(from, s)?;
            Ok((value(&station), station))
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
/// The largest distance is the largest at a station, or at a peak between two of them, wherever
/// one may be larger (`follow_the_largest`). The mean takes the distance from one station to the
/// next as it is at both and as fast as it changes there, or as it is in the middle too where that
/// tells too little: where the distance turns sharply, and where the two curves meet or lie on each
/// other.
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
        let stretches = stretches(k, record, &made)?;
        length += stretches.iter().map(|s| s.length).sum::<f64>();
        runs.push((made, stretches));
    }
    if !(length.is_finite() && length > 0.0) {
        return Err(invalid("a first curve with a length"));
    }
    let spacing = asked
        .spacing
        .min(length / MIN_STEPS)
        .max(length / MAX_STEPS);
    let runs: Vec<(EdgeCurve, Vec<Stretch>)> = runs
        .into_iter()
        .map(|(made, stretches)| (made, no_shorter(stretches, length / MAX_STEPS)))
        .collect();
    let mut stations: Vec<Walked> = Vec::new();
    for (piece, (made, stretches)) in runs.iter().enumerate() {
        let crossings = other.crossings(k, made, asked.past)?;
        let mut last = walk(k, made, piece, &other, asked).at(made.interval.min(), 0.0)?;
        stations.push(last);
        for stretch in stretches {
            let walk = Walk {
                end: stretch.end,
                ..walk(k, made, piece, &other, asked)
            };
            let steps = (stretch.length / spacing).ceil().max(1.0);
            let step = stretch.length / steps;
            let mut i = 1.0;
            while i <= steps {
                let next = if i < steps {
                    walk.on(&last, step)?
                } else {
                    walk.at(walk.end, step)?
                };
                stations.extend(walk.step(&last, next, step, &crossings)?);
                last = next;
                i += 1.0;
            }
        }
    }
    let of = |piece: usize| {
        runs.get(piece)
            .map(|(made, _)| walk(k, made, piece, &other, asked))
    };
    follow_the_largest(&mut stations, of)?;
    let (mut compared, mut sum) = (0.0, 0.0);
    for (from, to) in stations.iter().zip(stations.iter().skip(1)) {
        if from.at.piece == to.at.piece && from.at.compared && to.at.compared {
            let step = to.at.step;
            let ends = 0.5 * (from.at.distance + to.at.distance);
            let mut mean = ends;
            if let Some(walk) = of(from.at.piece) {
                let slopes = walk.slope(from, true)?.zip(walk.slope(to, false)?);
                // What a cubic with these ends and slopes has more than the straight line between
                // them.
                let bulge = slopes.map(|(first, last)| step * (first - last) / 12.0);
                match bulge.filter(|more| more.abs() <= SURE_BULGE * ends) {
                    Some(more) => mean += more,
                    None => {
                        let middle = walk.on(from, 0.5 * step)?.at;
                        if middle.compared {
                            mean = (ends + 2.0 * middle.distance) / 3.0;
                        }
                    }
                }
            }
            compared += step;
            sum += step * mean;
        }
    }
    let stations: Vec<ApartStation> = stations.into_iter().map(|s| s.at).collect();
    let top = largest(stations.iter());
    let most = top
        .and_then(|top| stations.get(top))
        .map_or(f64::INFINITY, |s| s.distance);
    Ok(CurvesApart {
        largest: top,
        // No mean is over the largest, whatever rounding makes of two curves as far apart all along.
        mean: (compared > 0.0).then(|| (sum / compared).min(most)),
        stations,
        length,
        compared,
        spacing,
    })
}

/// A stretch of a piece with steps of its own.
#[derive(Clone, Copy)]
struct Stretch {
    /// The parameter it ends at; it starts where the one before it ends.
    end: f64,
    length: f64,
}

/// The stretches of `made`, which is `record`: the whole of a line or an arc, which bend evenly,
/// and [`KNOT_PARTS`] from each knot of any other curve to the next.
fn stretches(k: &Kernel, record: &Record, made: &EdgeCurve) -> Result<Vec<Stretch>> {
    let (start, last) = (made.interval.min(), made.interval.max());
    let (inner, most) = match record {
        Record::Line { .. } | Record::Circle { .. } => (Vec::new(), 1.0),
        _ => (made.curve.knots(k, Some(&made.interval))?.0, KNOT_PARTS),
    };
    let mut ends: Vec<f64> = inner
        .into_iter()
        .filter(|t| *t > start && *t < last)
        .collect();
    ends.push(last);
    let parts = (MAX_STEPS / ends.len() as f64).floor().min(most).max(1.0);
    let mut out = Vec::new();
    let mut from = start;
    for knot in ends {
        let (first, mut i) = (from, 1.0);
        while i <= parts {
            k.check_cancelled(OP)?;
            let end = if i < parts {
                first + (knot - first) * (i / parts)
            } else {
                knot
            };
            if end > from {
                let length = curve_arc_length(k, &made.curve, &Extent1d::from_raw(from, end))?;
                out.push(Stretch { end, length });
                from = end;
            }
            i += 1.0;
        }
    }
    Ok(out)
}

/// `stretches` with each one shorter than `least` joined to the next.
fn no_shorter(stretches: Vec<Stretch>, least: f64) -> Vec<Stretch> {
    let mut out: Vec<Stretch> = Vec::new();
    for next in stretches {
        match out.last_mut().filter(|last| last.length < least) {
            Some(last) => {
                last.end = next.end;
                last.length += next.length;
            }
            None => out.push(next),
        }
    }
    out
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

/// Puts a station at the largest distance, where that lies between two stations. The distance peaks
/// in a step it rises into and falls out of, and by no more than the way walked: every such step
/// where it may pass the largest at a station is followed, whichever station has that, so a peak
/// beside an end of a piece, or the seam of a closed curve, is found from its own side.
fn follow_the_largest<'a>(
    stations: &mut Vec<Walked>,
    walk: impl Fn(usize) -> Option<Walk<'a>>,
) -> Result<()> {
    let Some(mut most) = largest(stations.iter().map(|s| &s.at))
        .and_then(|top| stations.get(top))
        .map(|s| s.at.distance)
    else {
        return Ok(());
    };
    let mut rises = Vec::new();
    for (i, (from, to)) in stations.iter().zip(stations.iter().skip(1)).enumerate() {
        let beside = |s: &&Walked| s.at.compared && s.at.piece == from.at.piece;
        let (d, step) = ([from.at.distance, to.at.distance], to.at.step);
        if ![from, to].iter().all(beside) || 0.5 * (d[0] + d[1] + step) <= most {
            continue;
        }
        let round = stations.iter().skip(i.saturating_sub(1)).take(4);
        let least = round.filter(beside).map(|s| s.at.distance);
        if d[0].max(d[1]) - least.fold(f64::INFINITY, f64::min) <= FLAT {
            continue;
        }
        let Some(walk) = walk(from.at.piece) else {
            continue;
        };
        let up = walk.slope(from, true)?.unwrap_or(1.0);
        let down = -walk.slope(to, false)?.unwrap_or(-1.0);
        if up > 0.0 && down > 0.0 {
            // where the two tangents meet
            let on = ((d[1] - d[0] + down * step) / (up + down))
                .max(0.0)
                .min(step);
            rises.push((d[0] + up * on, i));
        }
    }
    rises.sort_by(|a, b| b.0.total_cmp(&a.0));
    let mut best = None;
    for (_, i) in rises.into_iter().take(FOLLOWED) {
        let (Some(from), Some(to)) = (stations.get(i), stations.get(i + 1)) else {
            continue;
        };
        if 0.5 * (from.at.distance + to.at.distance + to.at.step) <= most {
            continue;
        }
        let Some(walk) = walk(from.at.piece) else {
            continue;
        };
        let peak = walk.peak(from, to)?;
        if peak.at.distance > most {
            most = peak.at.distance;
            best = Some((i + 1, peak));
        }
    }
    let Some((at, peak)) = best else {
        return Ok(());
    };
    // The peak splits the step it lies in.
    if let Some(next) = stations.get_mut(at) {
        next.at.step = (next.at.step - peak.at.step).max(0.0);
    }
    let later: Vec<Walked> = stations.iter().skip(at).copied().collect();
    stations.truncate(at);
    stations.push(peak);
    stations.extend(later);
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
    /// apart too, a point of the first at angle t is √(400.25 - 20 cos t) from the second's, and
    /// 20 cos t is its x, so the distance runs from 1 at t = 0 to 0 at t = π.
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
            near(s.distance, 20.5 - (400.25 - s.point.x).sqrt(), 1e-9);
        }
    }

    /// Two curves on each other are nowhere apart, in the mean as at the farthest place: what
    /// rounding leaves between them points anywhere, also along them. Each is measured against
    /// itself run the other way or from another start, and a line against one that runs on past it.
    #[test]
    fn curves_on_each_other_have_no_mean_distance() {
        let on = |s: f64| [12.7 + 187.3 * s, -45.1 + 91.9 * s, 291.839 - 33.7 * s];
        let slanted = Frame {
            origin: [160.162, -128.983, 291.839],
            x_axis: [0.36, 0.48, -0.8],
            y_axis: [-0.8, 0.6, 0.0],
        };
        let circle = |range: [f64; 2]| {
            let (frame, radius) = (slanted.clone(), 37.3);
            (Record::Circle { frame, radius }, range)
        };
        let mut points = vec![
            [12.7, -45.1, 291.839],
            [71.3, 60.2, 250.4],
            [140.9, -80.6, 233.1],
            [200.0, 46.8, 258.139],
        ];
        let knots = vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0];
        let spline = |points: &[[f64; 3]]| {
            let (knots, points) = (knots.clone(), points.to_vec());
            (Record::Spline { knots, points }, [0.0, 1.0])
        };
        let there = spline(&points);
        points.reverse();
        for (a, b) in [
            (line(on(0.0), on(1.0)), line(on(0.0), on(1.0))),
            (line(on(0.0), on(1.0)), line(on(1.0), on(0.0))),
            (line(on(0.0), on(1.0)), line(on(-0.37), on(1.21))),
            (circle([0.0, 2.0 * PI]), circle([0.0, 2.0 * PI])),
            (circle([0.0, 2.0 * PI]), circle([1.1, 1.1 + 2.0 * PI])),
            (circle([0.3, 2.9]), circle([0.1, 3.7])),
            (there.clone(), there.clone()),
            (there, spline(&points)),
        ] {
            let g = apart(&[a], &[b], None);
            let (mean, largest) = (g.mean.unwrap(), top(&g).distance);
            near(largest, 0.0, 1e-6);
            assert!(mean <= largest, "{mean} over {largest}");
            near(g.compared, g.length, 1e-9);
        }
    }

    /// However little two lines are apart, the mean is that distance, to what rounding leaves.
    #[test]
    fn lines_a_little_apart_are_so_in_the_mean() {
        // (-0.8, 0.6, 0) is square to the way of both.
        let on = |s: f64, off: f64| {
            [
                12.7 + 72.0 * s - 0.8 * off,
                -45.1 + 96.0 * s + 0.6 * off,
                291.839 - 160.0 * s,
            ]
        };
        for off in [1e-10, 1e-8, 1e-7, 1e-6, 1e-5, 1e-3, 0.3] {
            let a = [line(on(0.0, 0.0), on(1.0, 0.0))];
            let g = apart(&a, &[line(on(-0.2, off), on(1.3, off))], None);
            near(top(&g).distance, off, 1e-12);
            near(g.mean.unwrap(), off, 1e-12 + (0.02 * off).min(2e-9));
        }
    }

    /// A curve that crosses another or touches it counts as it lies there too: a line from 0.1 on
    /// one side of a flat one to 0.1 on the other is 0.05 away in the mean, and an arc of radius 5
    /// that touches a line is 5 (1 - cos t) from it at the angle t, over 0.4 rad to either side
    /// 5 (1 - sin 0.4 / 0.4) in the mean.
    #[test]
    fn a_curve_that_meets_another_counts_as_it_lies() {
        let flat = [line([-41.0, 0.0, 0.0], [41.0, 0.0, 0.0])];
        let over = [line([-20.0, 0.0, -0.1], [20.0, 0.0, 0.1])];
        near(apart(&over, &flat, None).mean.unwrap(), 0.05, 5e-6);
        let level = [line([5.0, -20.0, 0.0], [5.0, 20.0, 0.0])];
        let g = apart(&[arc(0.0, 5.0, [-0.4, 0.4])], &level, None);
        let mean = 5.0 * (1.0 - crate::math::det::sin(0.4) / 0.4);
        near(g.mean.unwrap(), mean, 1e-6);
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

    /// The stretch compared, or the one that is not, may lie between two stations, here at 10 and
    /// 10.5: a line from 10.1 to 10.2 against one of 40; a gap of 0.02 rad in a circle, where the
    /// plane 0.01 past an end at the angle α crosses a circle of radius r at α - asin(0.01 / r);
    /// and with a limit, the part of a line within it of a circle that dips to 0.1 at 10.25, and
    /// that farther than it from a circle round 10.25, whose two sides are both 5 off there.
    #[test]
    fn what_is_compared_between_two_stations_is_found() {
        let long = [line([0.0, 0.0, 0.0], [40.0, 0.0, 0.0])];
        let ends = |g: &CurvesApart, compared: bool| {
            let mut at = g.stations.iter().filter(|s| s.compared == compared);
            let first = at.next().unwrap().point.x;
            (first, at.next_back().unwrap().point.x)
        };
        for off in [0.0, 0.3] {
            let g = apart(&long, &[line([10.1, off, 0.0], [10.2, off, 0.0])], None);
            near(g.compared, 0.12, 1e-6);
            near(g.mean.unwrap(), off, 1e-9);
            near(top(&g).distance, off, 1e-12);
            let (first, last) = ends(&g, true);
            near(first, 10.09, 1e-6);
            near(last, 10.21, 1e-6);
            near(g.stations.iter().map(|s| s.step).sum(), 40.0, 1e-9);
        }

        let round = [arc(0.0, 5.3, [0.04, 0.04 + 2.0 * PI])];
        let g = apart(&round, &[arc(0.0, 5.0, [0.01, 2.0 * PI - 0.01])], None);
        let gap = 2.0 * (0.01 - crate::math::det::asin(0.01 / 5.3));
        near(g.length - g.compared, 5.3 * gap, 1e-6);
        near(g.mean.unwrap(), 0.3, 1e-6);

        let dips = Record::Circle {
            frame: flat([10.25, 5.1, 0.0]),
            radius: 5.0,
        };
        let dips = [(dips, [0.0, 2.0 * PI])];
        let g = apart(&long, &dips, Some(0.102));
        near(
            g.compared,
            2.0 * (5.102_f64 * 5.102 - 5.1 * 5.1).sqrt(),
            1e-6,
        );
        near(ends(&g, true).0 + ends(&g, true).1, 20.5, 1e-6);
        let across = [line([1.0, 0.0, 0.0], [20.0, 0.0, 0.0])];
        let g = apart(&across, &[arc(10.25, 5.0, [0.0, 2.0 * PI])], Some(4.98));
        near(g.length - g.compared, 0.04, 1e-6);
        near(ends(&g, false).0, 10.23, 1e-6);
    }

    /// A curve shorter than its pieces' ends may lie apart is still open: past a line of 0.0005, in
    /// one piece or in two, nothing is compared. A circle as small, whose ends meet, has no end.
    #[test]
    fn a_short_curve_ends_too() {
        let long = [line([-20.0, 0.3, 0.0], [20.0, 0.3, 0.0])];
        let short = |from: f64, to: f64| line([from, 0.0, 0.0], [to, 0.0, 0.0]);
        for b in [
            vec![short(0.0, 5e-4)],
            vec![short(2e-4, 5e-4), short(0.0, 2e-4)],
        ] {
            let g = apart(&long, &b, None);
            near(g.compared, 0.0205, 1e-6);
            near(g.mean.unwrap(), 0.3, 1e-9);
        }
        let g = apart(&long, &[arc(0.0, 1e-4, [0.0, 2.0 * PI])], None);
        near(g.compared, 40.0, 1e-9);
    }

    /// The way out of an end is that of the curve up to it: at an end where a spline comes to rest,
    /// its last points one, and where an interval ends in a polyline's corner. Each runs along
    /// x from 0 to 30 at the end tested, so 30 and 0.01 past each end are compared.
    #[test]
    fn a_curve_at_rest_ends_where_it_stops() {
        let long = [line([-10.0, 0.3, 0.0], [50.0, 0.3, 0.0])];
        let spline = |x: [f64; 4]| Record::Spline {
            knots: vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0],
            points: x.iter().map(|x| [*x, 0.0, 0.0]).collect(),
        };
        let corner = Record::Polyline {
            points: vec![[0.0, 0.0, 0.0], [30.0, 0.0, 0.0], [30.0, -20.0, 0.0]],
        };
        for b in [
            spline([0.0, 0.0, 30.0, 30.0]),
            spline([0.0, 30.0, 30.0, 30.0]),
            corner,
        ] {
            let g = apart(&long, &[(b, [0.0, 1.0])], None);
            near(g.compared, 30.02, 1e-6);
            near(top(&g).distance, 0.3, 1e-9);
        }
    }

    /// The largest distance may lie past the end of the piece whose station is nearest to it. A
    /// point at the height y over the middle of an ellipse of 30 by 10 is 10 - |y| from it, so a
    /// curve through its centre is 10 from it there: a circle that passes it 0.125 before its own
    /// seam, two arcs that meet 0.125 before it, and two lines that run apart from beside it.
    #[test]
    fn the_largest_distance_is_followed_over_a_seam() {
        let ellipse = Record::Ellipse {
            frame: flat([0.0; 3]),
            radii: [30.0, 10.0],
        };
        let b = [(ellipse, [0.0, 2.0 * PI])];
        let round = |y: f64, range: [f64; 2]| {
            let frame = flat([-9.999_223, y, 0.0]);
            let radius = 10.0;
            (Record::Circle { frame, radius }, range)
        };
        let up = |y: f64| line([0.0, -0.125, 0.0], [0.0, y, 0.0]);
        for a in [
            vec![round(0.124_663, [0.0, 2.0 * PI])],
            vec![round(-0.124_663, [-PI, 0.0]), round(-0.124_663, [0.0, PI])],
            vec![up(-5.0), up(5.0)],
        ] {
            let g = apart(&a, &b, None);
            near(top(&g).distance, 10.0, 1e-6);
            near(top(&g).point.length(), 0.0, 1e-3);
            near(g.stations.iter().map(|s| s.step).sum(), g.length, 1e-9);
        }
    }

    /// The largest distance may lie beside a station that is not the farthest one. Over a line at
    /// -5, an arc of radius 10 rises to 1 and one of radius 0.5 to 1.0003, whose stations beside
    /// the top are at least 0.04 rad from it, so no higher than 1.0003 - 0.5 (1 - cos 0.04) =
    /// 0.9999; the first arc's are nearer its own top than that. Its axes are turned, so that no
    /// top is at a quarter.
    #[test]
    fn the_largest_distance_may_lie_beside_a_lower_station() {
        let level = [line([-50.0, -5.0, 0.0], [50.0, -5.0, 0.0])];
        let up = crate::math::det::atan2(0.8, 0.6);
        let hill = |x: f64, top: f64, radius: f64, range: [f64; 2]| {
            let frame = Frame {
                origin: [x, top - radius, 0.0],
                x_axis: [0.8, 0.6, 0.0],
                y_axis: [-0.6, 0.8, 0.0],
            };
            (
                Record::Circle { frame, radius },
                range.map(|angle| up + angle),
            )
        };
        let low = hill(0.0, 1.0, 10.0, [-0.2, 0.2]);
        let high = hill(20.0, 1.0003, 0.5, [-0.2, 0.44]);
        for a in [vec![low.clone(), high.clone()], vec![high, low]] {
            let g = apart(&a, &level, None);
            near(top(&g).distance, 6.0003, 1e-9);
            near(top(&g).point.x, 20.0, 1e-4);
            near(g.stations.iter().map(|s| s.step).sum(), g.length, 1e-9);
        }
    }

    /// A cubic with evenly spaced knots through a zigzag of control points, 0.1 on and 0.6 to
    /// either side, 1 above the line it runs along.
    fn zigzag(count: usize) -> (Record, [f64; 2]) {
        let spans = count - 3;
        let inner = (0..=spans).map(|i| i as f64 / spans as f64);
        let knots = [0.0; 3].into_iter().chain(inner).chain([1.0; 3]).collect();
        let points = (0..count).map(|i| [0.1 * i as f64, [0.6, -0.6][i % 2], 1.0]);
        let spline = Record::Spline {
            knots,
            points: points.collect(),
        };
        (spline, [0.0, 1.0])
    }

    /// Every bend of a curve counts, however tight and however many there are. The distance of
    /// the zigzag from its line is √(1 + y²): √1.36 at its first point, where y is 0.6. Its
    /// length and the mean over it are of Gauss-Legendre sums with 12 places in each 20th, 80th
    /// and 320th of a span, of the curve and its speed from the B-spline recurrence: the same to
    /// 1e-13 for all three.
    #[test]
    fn a_curve_of_many_tight_bends_is_measured_in_each() {
        let level = [line([-10.0, 0.0, 0.0], [20.0, 0.0, 0.0])];
        for (count, length, mean) in [
            (20, 8.166_920_294_152_4, 1.013_816_813_750_9),
            (45, 18.615_846_477_620, 1.009_961_551_164_2),
        ] {
            let g = apart(&[zigzag(count)], &level, None);
            near(top(&g).distance, 1.36_f64.sqrt(), 1e-12);
            near(g.length, length, 1e-6);
            near(g.compared, length, 1e-6);
            near(g.mean.unwrap(), mean, 2e-5);
            near(g.stations.iter().map(|s| s.step).sum(), g.length, 1e-9);
        }
    }

    /// A place on a curve is as far on as asked, also round bends so tight that the solve for it
    /// steps back past where it started, or stays there: 64 even steps along a whole zigzag.
    #[test]
    fn a_place_round_a_tight_bend_is_as_far_on_as_asked() {
        let k = Kernel::default();
        let asked = ApartAsked {
            spacing: 0.5,
            past: 0.01,
            within: None,
        };
        let other = Other::of(&k, &[line([-10.0, 0.0, 0.0], [20.0, 0.0, 0.0])]).unwrap();
        for count in [20, 45] {
            let (record, interval) = zigzag(count);
            let made = from_parameters(&k, &record, interval).unwrap();
            let walk = walk(&k, &made, 0, &other, &asked);
            let mut t = made.interval.min();
            let step = walk.length(t, walk.end).unwrap() / 64.0;
            for _ in 0..64 {
                let next = walk.ahead(t, step).unwrap();
                near(walk.length(t, next).unwrap(), step, 2e-6);
                t = next;
            }
            near(walk.length(t, walk.end).unwrap(), 0.0, 1e-4);
        }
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
