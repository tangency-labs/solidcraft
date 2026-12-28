//! Pieces cut from a linked spline, ellipse or conic (#40069).
//!
//! A piece is its hidden source's own curve between two places. Its two end points say where the
//! places are: they are ordinary points, each held on the source by a Point On Curve of its own
//! (the tie), so they drag along it and take constraints. Everything between them is computed from
//! the source ([`Sketch::refresh_cut_pieces`]) and stored as a control spline, so whatever reads a
//! sketch reads the exact curve.
//!
//! - The points between are fixed: the solver has no unknowns there, and a constraint on a piece
//!   reads the source ([`Sketch::cut_spline_source`]).
//! - How many there are depends only on the source, so an end that crosses one of its knots changes
//!   no point's index or id. Only an update of the link changes the count.
//! - [`Curve::cut_span`] tells which pass, turn or side of the source is meant. The end points win.
//! - [`Curve::cut_order`] tells whether the source was reversed since, for a curve of another sketch.
//!   Only where it can't is that guessed from the shapes, and a piece they don't tell of is released.
//! - A piece whose end has lost its tie is no longer on its source by anything: it is released
//!   ([`Sketch::settle_cut_pieces`]) and stays as an ordinary spline where it is.

use std::cell::OnceCell;
use std::collections::{BTreeMap, BTreeSet};

use cad_values::{Seg2, Vec2, Vec3};
use solidcraft_geom::bspline::{self, HPoint};
use solidcraft_geom::prelude::*;
use solidcraft_kernel::api::record::brep::Curve as RecordCurve;
use solidcraft_kernel::curves::{CurveAt, CurveOrder};

use crate::link::LinkSource;
use crate::model::{ConstraintKind, Curve, CurveKind, Result, Sketch, SketchError, in_range};
use crate::nurbs::Nurbs;
use crate::solver::{Analysis, DrivingValues, Hold, SolveReport, refresh_driven_dimensions, solve_after_edit_with_analysis, solve_with};
use crate::source_order::SourceOrder;

/// How far from the source an end the solver holds on it may lie (it takes places about 1e-6 apart
/// as one). An end farther off is not solved yet, and its piece is left as it is.
const HELD: f64 = 1e-5;
/// Places of the source this much farther from an end than the nearest are as near to it, and ends
/// no farther apart along it have met: the solver puts two points at one place this far apart.
const AS_NEAR: f64 = 1e-6;
/// Two shares of a length, or two parameters of one turn, that are one place.
const SAME_SHARE: f64 = 1e-9;

/// Why a piece could not be computed.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Why {
    /// An end is not on the source: the sketch is not solved.
    Off,
    /// The ends met or passed each other, or a piece of a closed curve went more than once round.
    Met,
    /// The curve has no such piece.
    Refused(String),
}

fn refused(e: impl ToString) -> Why {
    Why::Refused(e.to_string())
}

/// A linked curve as pieces are cut from it: a clamped B-spline over `[0, 1]`, one turn of a closed
/// curve, with its length.
#[derive(Clone, Debug)]
struct Source {
    degree: usize,
    knots: Vec<f64>,
    ctrl: Vec<HPoint>,
    /// Its weights differ. Rounding must not make a plain spline a weighted one.
    rational: bool,
    closed: bool,
    record: RecordCurve,
    /// Measured when it is first asked for ([`Source::length`]).
    length: OnceCell<Option<f64>>,
}

/// A place on a source: its parameter in one turn, how many turns further on it is (of a closed
/// curve), and its share of the length of one turn, where that was measured.
#[derive(Clone, Copy, Debug)]
struct Place {
    u: f64,
    turn: f64,
    share: Option<f64>,
}

impl Place {
    /// The parameter, on any turn.
    fn at(&self) -> f64 {
        self.u + self.turn
    }
}

/// A piece as it is stored, and the places of its ends, of which the first is in the first turn.
#[derive(Clone, Debug)]
struct Piece {
    degree: u8,
    points: Vec<Vec2>,
    nurbs: Nurbs,
    ends: [Place; 2],
}

/// How many lengths were measured on this thread: most of what a refresh of pieces of a long
/// spline costs.
#[cfg(test)]
pub(crate) mod measured {
    thread_local!(static LENGTHS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) });
    pub(super) fn one() {
        LENGTHS.with(|n| n.set(n.get() + 1));
    }
    /// The number since the last call.
    pub(crate) fn taken() -> usize {
        LENGTHS.with(|n| n.replace(0))
    }
}

fn flat(q: &HPoint) -> Option<Vec2> {
    q.project().map(|p| Vec2::new(p.x, p.y))
}

fn lifted(p: Vec2) -> Vec3 {
    Vec3::new(p.x, p.y, 0.0)
}

/// Whether a curve with these ends is closed.
pub(crate) fn at_one_place(first: Vec2, last: Vec2) -> bool {
    first.dist(last) < 1e-9
}

/// The clamped B-spline over `points`, its inner knots evenly spaced, as a control spline without
/// knots of its own is drawn ([`crate::bspline_beziers`]).
fn even_knots(points: usize, degree: usize) -> Vec<f64> {
    let spans = points - degree;
    let mut knots = vec![0.0; degree + 1];
    knots.extend((1..spans).map(|i| i as f64 / spans as f64));
    knots.extend(std::iter::repeat_n(1.0, degree + 1));
    knots
}

/// A Bézier span of the exact outline of a curve.
fn bezier_of(seg: &Seg2) -> Option<Vec<HPoint>> {
    let one = |p: &Vec2| HPoint::weighted(lifted(*p), 1.0);
    Some(match seg {
        Seg2::Conic { a, apex, b, w } => vec![one(a), HPoint::weighted(lifted(*apex), *w), one(b)],
        Seg2::Cubic { p0, p1, p2, p3 } => [p0, p1, p2, p3].map(one).to_vec(),
        Seg2::Bezier { n, p } => p.get(..=usize::from(*n))?.iter().map(one).collect(),
        Seg2::Line { .. } | Seg2::Arc { .. } => return None,
    })
}

impl Source {
    /// The free-form curve `ci`; `None` for any other curve, and one with no shape.
    fn of(sk: &Sketch, ci: usize) -> Option<Source> {
        let kind = &sk.curves.get(ci)?.kind;
        if !kind.is_freeform() {
            return None;
        }
        let own = |pts: &[usize]| pts.iter().map(|i| sk.point(*i)).collect::<Option<Vec<Vec2>>>();
        let one = |p: &Vec2| HPoint::weighted(lifted(*p), 1.0);
        let form = match kind {
            CurveKind::Spline { pts, control: true, periodic: true, degree, .. } => {
                let p = own(pts)?;
                let d = usize::from(*degree);
                let (knots, wrapped) = crate::nurbs::closed_control(&p, *degree)?;
                let (knots, ctrl) = bspline::segment(d, &knots, &wrapped, d as f64, (p.len() + d) as f64).ok()?;
                Some((d, knots, ctrl))
            }
            CurveKind::Spline { pts, control: true, degree, nurbs, .. } => {
                let p = own(pts)?;
                match nurbs {
                    Some(n) => Some((usize::from(*degree), n.knots.clone(), n.homogeneous(&p))),
                    None => {
                        let d = usize::from(*degree).min(p.len().checked_sub(1)?).max(1);
                        Some((d, even_knots(p.len(), d), p.iter().map(one).collect()))
                    }
                }
            }
            CurveKind::Spline { pts, control: false, handles, periodic, .. } if handles.is_empty() => {
                Nurbs::from_fit_points(&own(pts)?, *periodic).ok().and_then(|curves| {
                    let parts: Vec<(Vec<f64>, Vec<HPoint>)> = curves.iter().map(|(p, n)| (n.knots.clone(), n.homogeneous(p))).collect();
                    let cubic = parts.iter().all(|(k, c)| k.len() == c.len() + 4);
                    let (knots, ctrl) = cubic.then(|| bspline::joined(3, &parts).ok()).flatten()?;
                    Some((3, knots, ctrl))
                })
            }
            _ => None,
        };
        let (degree, knots, ctrl) = match form {
            Some(form) => form,
            None => {
                let spans: Vec<Vec<HPoint>> = sk.exact_segs(ci)?.iter().map(bezier_of).collect::<Option<_>>()?;
                let d = spans.first()?.len().checked_sub(1)?;
                let parts: Vec<(Vec<f64>, Vec<HPoint>)> =
                    spans.into_iter().map(|c| ([0.0, 1.0].into_iter().flat_map(|k| std::iter::repeat_n(k, d + 1)).collect(), c)).collect();
                let (knots, ctrl) = bspline::joined(d, &parts).ok()?;
                (d, knots, ctrl)
            }
        };
        let (lo, hi) = (*knots.first()?, *knots.last()?);
        if !(hi > lo) || ctrl.len() > crate::curves::MAX_SPLINE_POINTS {
            return None;
        }
        let knots: Vec<f64> = knots.iter().map(|k| if *k >= hi { 1.0 } else { (k - lo) / (hi - lo) }).collect();
        let rational = ctrl.windows(2).any(|w| matches!(w, [a, b] if a.w != b.w));
        let closed = at_one_place(flat(ctrl.first()?)?, flat(ctrl.last()?)?);
        let start = flat(ctrl.first()?)?;
        if ctrl.iter().all(|q| flat(q) == Some(start)) {
            return None;
        }
        let record = RecordCurve::RationalSpline { knots: knots.clone(), homogeneous: ctrl.iter().map(|q| [q.x, q.y, 0.0, q.w]).collect() };
        Some(Source { degree, knots, ctrl, rational, closed, record, length: OnceCell::new() })
    }

    /// The length up to the parameter `to`, or of one whole turn.
    fn arc_length(&self, to: Option<f64>) -> Option<f64> {
        #[cfg(test)]
        measured::one();
        solidcraft_kernel::curves::arc_length(&self.record, to.map(|u| [0.0, u])).ok()
    }

    /// The length of one turn.
    fn length(&self) -> Option<f64> {
        *self.length.get_or_init(|| self.arc_length(None).filter(|l| l.is_finite() && *l > 0.0))
    }

    /// The same curve, point for point and knot for knot.
    fn same(&self, other: &Source) -> bool {
        self.degree == other.degree && self.knots == other.knots && self.ctrl == other.ctrl
    }

    /// How many control points every piece has: those of the piece with the most of the source's
    /// inner knots, which for a closed source has a whole turn's and those of the seam.
    fn count(&self) -> usize {
        self.ctrl.len() + if self.closed { self.degree } else { 0 }
    }

    /// The share of the length up to the parameter `u` of one turn.
    fn share_at(&self, u: f64) -> Option<f64> {
        if u <= 0.0 {
            return Some(0.0);
        }
        if u >= 1.0 {
            return Some(1.0);
        }
        Some((self.arc_length(Some(u))? / self.length()?).clamp(0.0, 1.0))
    }

    /// The parameter at a share of the length of one turn.
    fn at_share(&self, share: f64) -> Option<f64> {
        if share <= SAME_SHARE {
            return Some(0.0);
        }
        if share >= 1.0 - SAME_SHARE {
            return Some(1.0);
        }
        let at = solidcraft_kernel::curves::point_at_arc_length(&self.record, None, false, share * self.length()?).ok()?;
        Some(at.parameter.clamp(0.0, 1.0))
    }

    fn point(&self, u: f64) -> Option<Vec2> {
        solidcraft_kernel::curves::curve_point(&self.record, u).map(|p| Vec2::new(p.x, p.y))
    }

    /// The point at a share of the length; of a closed curve, on any turn.
    fn point_at_share(&self, share: f64) -> Option<Vec2> {
        self.point(self.at_share(if self.closed { share.rem_euclid(1.0) } else { share })?)
    }

    /// The parameter of every place of the source `p` is at, in one turn.
    fn places(&self, p: Vec2) -> std::result::Result<Vec<f64>, Why> {
        let found = bspline::nearest_places(self.degree, &self.knots, &self.ctrl, lifted(p), AS_NEAR).map_err(refused)?;
        let held = |u: &f64| self.point(*u).is_some_and(|q| q.dist(p) <= HELD);
        if found.is_empty() || !found.iter().all(held) {
            return Err(Why::Off);
        }
        Ok(found)
    }

    /// The place `p` is at, of several the one nearest the share `by`, and of a closed curve on
    /// the turn nearest it.
    fn place(&self, p: Vec2, by: f64) -> std::result::Result<Place, Why> {
        let found = self.places(p)?;
        if let [u] = found.as_slice()
            && !self.closed
        {
            return Ok(Place { u: *u, turn: 0.0, share: None });
        }
        let mut best: Option<(f64, Place)> = None;
        for u in found {
            let share = self.share_at(u).ok_or_else(|| refused("the curve has no length"))?;
            let turn = if self.closed { (by - share).round() } else { 0.0 };
            let off = (share + turn - by).abs();
            if best.is_none_or(|(least, _)| off < least) {
                best = Some((off, Place { u, turn, share: Some(share) }));
            }
        }
        best.map(|(_, place)| place).ok_or(Why::Off)
    }

    /// The piece between two places.
    fn between(&self, a: Place, b: Place) -> std::result::Result<Piece, Why> {
        let along = (b.at() - a.at()).abs();
        if along <= SAME_SHARE || (self.closed && along > 1.0 + SAME_SHARE) {
            return Err(Why::Met);
        }
        // A closed curve's piece starts in its first turn and ends in the second at the latest.
        let first = if self.closed { a.at().min(b.at()).floor() } else { 0.0 };
        let ends = [a, b].map(|place| Place { turn: place.turn - first, ..place });
        let [from, to] = ends.map(|place| place.at());
        let one = (self.knots.clone(), self.ctrl.clone());
        let (knots, ctrl) = if from.max(to) > 1.0 { bspline::joined(self.degree, &[one.clone(), one]).map_err(refused)? } else { one };
        let end = if from.max(to) > 1.0 { 2.0 } else { 1.0 };
        let (knots, ctrl) = bspline::part(self.degree, &knots, &ctrl, from.clamp(0.0, end), to.clamp(0.0, end), self.count()).map_err(refused)?;
        let points: Vec<Vec2> = ctrl.iter().map(flat).collect::<Option<_>>().ok_or_else(|| refused("a control point has no place"))?;
        // The source's own can lie farther out than the points it is drawn through.
        if !points.iter().all(|p| in_range(*p)) {
            return Err(refused("a control point is outside the range of a sketch"));
        }
        // Its control polygon is at least as long as the piece, and as long where it is this short.
        let polygon: f64 = points.windows(2).filter_map(|w| if let [a, b] = w { Some(a.dist(*b)) } else { None }).sum();
        if polygon <= AS_NEAR {
            return Err(Why::Met);
        }
        let nurbs = Nurbs { knots, weights: if self.rational { ctrl.iter().map(|q| q.w).collect() } else { Vec::new() } };
        let degree = u8::try_from(self.degree).map_err(refused)?;
        nurbs.check(points.len(), degree).map_err(refused)?;
        Ok(Piece { degree, points, nurbs, ends })
    }

    /// The piece between the ends `p` and `q`, on the pass, turn and side `span` names.
    fn piece(&self, p: Vec2, q: Vec2, span: [f64; 2]) -> std::result::Result<Piece, Why> {
        let (a, b) = (self.place(p, span[0])?, self.place(q, span[1])?);
        if (b.at() > a.at()) != (span[1] > span[0]) {
            return Err(Why::Met);
        }
        self.between(a, b)
    }

    /// The shares of the length `piece` runs between ([`Curve::cut_span`]).
    fn span(&self, piece: &Piece) -> Option<[f64; 2]> {
        let share = |place: &Place| Some(place.share.or_else(|| self.share_at(place.u))? + place.turn);
        let [a, b] = &piece.ends;
        Some([share(a)?, share(b)?])
    }

    /// The place of point `at` of the `points` this closed curve is drawn through, as a share of its
    /// length: it has a span from each to the next. `None` where it has another number of spans.
    fn share_of_point(&self, at: usize, points: usize) -> Option<f64> {
        let mut breaks = self.knots.clone();
        breaks.dedup();
        (breaks.len() == points + 1).then(|| breaks.get(at).copied()).flatten().and_then(|u| self.share_at(u))
    }

    /// Where the start of this closed curve is on `new`, as a share of its length, by the points both
    /// run through. `None` where none of them tells, as for a control point spline that has lost the
    /// point it starts at.
    fn start_on(&self, new: &Source, was: &SourceOrder, now: &SourceOrder, reversed: bool) -> Option<f64> {
        let (old, fresh) = (was.once(), now.once());
        let place = |id: &String| fresh.iter().position(|q| q == id);
        // By the first point that is still there, mostly the start itself.
        let (i, j) = old.iter().enumerate().find_map(|(i, id)| Some((i, place(id)?)))?;
        let share = |of: &Source, at: usize, points: usize| if at == 0 { Some(0.0) } else { of.share_of_point(at, points) };
        let (was, is) = (share(self, i, old.len())?, share(new, j, fresh.len())?);
        Some(if reversed { is + was } else { is - was })
    }

    /// Which way `new` reads this curve, by the ids of the points it ran through when it was read,
    /// `was`, and those it runs through now. `reversed`: what they say of that
    /// ([`SourceOrder::turned_to`]). `None` where they don't tell where the start is now.
    fn read_by_points(&self, new: &Source, was: &SourceOrder, now: &SourceOrder, reversed: bool) -> Option<bspline::Carried> {
        if was.closed && now.closed {
            return Some(bspline::Carried { reversed, shift: self.start_on(new, was, now, reversed)? });
        }
        if was.closed != now.closed {
            // Opened or closed at its start, and not at another point.
            let start = was.points.first();
            let there = now.points.first() == start || (reversed && now.once().last() == start);
            if !there {
                return None;
            }
        }
        Some(bspline::Carried { reversed, shift: if reversed { 1.0 } else { 0.0 } })
    }

    /// Which way `new` reads this curve, by the shapes, for one that no ids tell of. `start`: where it
    /// has the start it had if it was reversed, for a curve with a start of its own
    /// ([`Sketch::own_start`]). A model edge and an ellipse (measured from its major axis, which can
    /// change ends when it is tilted) have none. An open edge that seems reversed has to be so as
    /// clearly as any other curve. Nothing is told of a closed curve that was opened or an open one
    /// closed. `None` where the shapes don't tell.
    fn read_as(&self, new: &Source, start: Option<f64>) -> Option<bspline::Carried> {
        let (was, now) = (|s: f64| self.point_at_share(s).map(lifted), |s: f64| new.point_at_share(s).map(lifted));
        match start {
            _ if self.closed != new.closed => Some(bspline::Carried::default()),
            Some(_) => bspline::carried_from_start(was, now, self.closed, start),
            None => bspline::carried_edge(was, now, self.closed),
        }
    }
}

/// What an update of its link does to a piece.
enum Goes {
    /// There is no place for it: it is released.
    Nowhere,
    /// Its source didn't change.
    AsItWas,
    /// It becomes this one, with its ends here.
    To(Box<Piece>, [Vec2; 2]),
}

/// A curve that pieces are cut from, before an update of its link and after it.
struct Updated {
    old: Source,
    /// `None` where the update left it as it was, point for point.
    new: Option<(Source, bspline::Carried)>,
}

/// The stretch of its source that a piece is, while a solve moves its ends: a constraint on the
/// piece reads no more of the source than that.
pub(crate) struct Stretch {
    spans: bspline::CurveSpans,
    record: RecordCurve,
    closed: bool,
    /// The parameters of the piece's ends before the solve, on any turn. Of several places an end
    /// is at later, the one nearest to where it was is meant.
    ends: [f64; 2],
}

impl Stretch {
    /// The parameters of the piece's ends when they lie at `ends`, of which the lesser is in the
    /// first turn. `None` where they are nowhere on the source, or a whole turn apart.
    fn places(&self, ends: [Vec2; 2]) -> Option<[f64; 2]> {
        let place = |p: Vec2, was: f64| {
            let turned = |u: f64| if self.closed { u + (was - u).round() } else { u };
            let found = self.spans.places(lifted(p), AS_NEAR).ok()?;
            found.into_iter().map(turned).min_by(|a, b| (a - was).abs().total_cmp(&(b - was).abs()))
        };
        let (a, b) = (place(ends[0], self.ends[0])?, place(ends[1], self.ends[1])?);
        let first = if self.closed { a.min(b).floor() } else { 0.0 };
        (!self.closed || (b - a).abs() < 1.0).then_some([a - first, b - first])
    }

    /// How far `q` is from the piece with its ends at `ends`, where that is farther than `whole`,
    /// its distance from the whole source: it lies past an end, or beside another pass. `None`
    /// where the source is as near to it on the piece as anywhere.
    pub(crate) fn past_ends(&self, q: Vec2, whole: f64, ends: [Vec2; 2]) -> Option<f64> {
        let [from, to] = self.places(ends)?;
        let (_, off) = self.spans.nearest_of_part(lifted(q), from, to).ok()?;
        (off > whole.abs() + AS_NEAR).then_some(off)
    }

    /// The piece with its ends at `ends`, read where `q` lies on it, which is its end `own` if
    /// that is given: where the source crosses itself another pass of it runs another way.
    pub(crate) fn read_at(&self, q: Vec2, own: Option<usize>, ends: [Vec2; 2], order: CurveOrder) -> Option<CurveAt> {
        let places = self.places(ends)?;
        let u = match own.and_then(|end| places.get(end)) {
            // The second turn runs over the first.
            Some(u) => {
                if *u > 1.0 {
                    u - 1.0
                } else {
                    *u
                }
            }
            None => self.spans.nearest_of_part(lifted(q), places[0], places[1]).ok()?.0,
        };
        solidcraft_kernel::curves::curve_at(&self.record, u, order).ok().flatten()
    }

    /// Points along the piece with its ends at `ends`, `per_span` or more to each span of it.
    pub(crate) fn points(&self, ends: [Vec2; 2], per_span: usize) -> Option<Vec<Vec2>> {
        let [from, to] = self.places(ends)?;
        let points = self.spans.points_of_part(from, to, per_span).ok()?;
        Some(points.into_iter().map(|p| Vec2::new(p.x, p.y)).collect())
    }

    /// What tells one solve's stretch from another's.
    pub(crate) fn key(&self) -> [f64; 2] {
        self.ends
    }
}

/// What [`Sketch::repair_cut_splines`] did to a design as it was read.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CutRepair {
    /// Pieces that no longer follow their source.
    pub released: Vec<String>,
    /// Constraints on a piece's inner points, removed.
    pub dropped: Vec<String>,
    /// Guide lines of a piece's control points, removed.
    pub guides: Vec<String>,
    /// Curves that used a piece's inner point, which have a point of their own there now.
    pub parted: Vec<String>,
    /// Pieces that had a freed inner point, or are drawn elsewhere now that they are computed again.
    pub restored: Vec<String>,
}

/// A piece as it is in another state of its sketch, to be given back.
struct PieceIn<'a> {
    ci: usize,
    was: &'a Curve,
    ends: [Vec2; 2],
    /// The points between, each with its id.
    inner: Vec<(&'a str, Vec2)>,
}

/// A piece as a sketch stores it: its control points and what goes with them.
type Drawn = (Vec<Vec2>, u8, Option<Nurbs>);

/// Is `now` drawn where `was` is? Both run over `[0, 1]`: they are compared at every knot of `now`
/// and halfway between.
fn drawn_alike(was: &Drawn, now: &Drawn) -> bool {
    let ((_, _, Some(before)), (_, _, Some(after))) = (was, now) else { return false };
    let mut at: Vec<f64> = after.knots.windows(2).filter_map(|w| if let [a, b] = w { Some([*a, (a + b) * 0.5]) } else { None }).flatten().collect();
    at.push(1.0);
    was == now
        || at.into_iter().all(|t| {
            let places = before.point(&was.0, was.1, t).zip(after.point(&now.0, now.1, t));
            places.is_some_and(|(p, q)| p.dist(q) <= AS_NEAR)
        })
}

impl Sketch {
    /// The linked curve that curve `ci` is a piece of, for a piece of a spline, ellipse or conic.
    /// Lines, arcs and circles cut from a link are tied to it by constraints alone.
    pub fn cut_spline_source(&self, ci: usize) -> Option<usize> {
        let curve = self.curves.get(ci)?;
        let from = curve.cut_from.as_deref()?;
        matches!(curve.kind, CurveKind::Spline { .. }).then(|| self.curve_index(from)).flatten().filter(|s| *s != ci)
    }

    /// Whether curves `a` and `b` run on one and the same linked spline, ellipse or conic: pieces of
    /// it, or it projected a second time. Where they cross says nothing then, only where they end.
    pub fn on_same_linked_curve(&self, a: usize, b: usize) -> bool {
        let root = |c: usize| self.cut_spline_source(c).unwrap_or(c);
        let (a, b) = (root(a), root(b));
        if a == b {
            return true;
        }
        let from = |c: usize| self.curves.get(c).and_then(|c| self.link(c.link.as_deref()?)).map(|l| &l.source);
        from(a).is_some_and(|s| from(b) == Some(s)) && Source::of(self, a).zip(Source::of(self, b)).is_some_and(|(a, b)| a.same(&b))
    }

    /// Every piece of a spline, ellipse or conic, with its source.
    pub fn cut_splines(&self) -> Vec<(usize, usize)> {
        (0..self.curves.len()).filter_map(|ci| Some((ci, self.cut_spline_source(ci)?))).collect()
    }

    /// The piece whose inner point `p` is: computed from the source, so nothing may hold or move it.
    pub fn cut_piece_of_inner_point(&self, p: usize) -> Option<&str> {
        let curve = self.curves.iter().find(|c| {
            c.cut_from.is_some()
                && matches!(&c.kind, CurveKind::Spline { pts, .. } if pts.contains(&p))
                && c.kind.ends().is_some_and(|(a, b)| a != p && b != p)
        })?;
        Some(&curve.id)
    }

    /// Mark the points whose `fixed` flag is a piece's ([`Sketch::cut_piece_of_inner_point`]), not
    /// the user's, as [`Sketch::mark_offset_pinned_points`] does for an offset's.
    pub fn mark_cut_piece_points(&self, out: &mut [bool]) {
        for (ci, _) in self.cut_splines() {
            for p in self.inner_points(ci) {
                if let Some(slot) = out.get_mut(p) {
                    *slot = true;
                }
            }
        }
    }

    /// Mark the points that show nowhere because of a piece of a spline, ellipse or conic, so that
    /// nothing new may join, snap or be tied to them for lying there: those inside a piece
    /// ([`Sketch::mark_cut_piece_points`]), and those of its hidden source, whose ends lie where a
    /// piece's own ends were cut but don't go along when one of them is dragged.
    pub fn mark_points_behind_pieces(&self, out: &mut [bool]) {
        let pieces = self.cut_splines();
        if pieces.is_empty() {
            return;
        }
        self.mark_cut_piece_points(out);
        let sources: BTreeSet<usize> = pieces.into_iter().map(|(_, source)| source).collect();
        let shown: BTreeSet<usize> =
            self.curves.iter().enumerate().filter(|(ci, _)| !sources.contains(ci)).flat_map(|(_, c)| c.kind.point_ids()).collect();
        for p in sources.iter().filter_map(|ci| self.curves.get(*ci)).flat_map(|c| c.kind.point_ids()) {
            if let Some(slot) = out.get_mut(p)
                && !shown.contains(&p)
            {
                *slot = true;
            }
        }
    }

    /// Why the sketch cannot stay as an edit left it: a constraint that is not among those `known`
    /// holds an inner point of a piece or its length, or another curve uses such a point. All of
    /// these are computed from the projected curve.
    pub fn cut_piece_misuse(&self, known: &[String]) -> Option<String> {
        let pieces = self.cut_splines();
        if pieces.is_empty() {
            return None;
        }
        let mut inner = vec![false; self.points.len()];
        self.mark_cut_piece_points(&mut inner);
        let is_inner = |p: &usize| inner.get(*p).copied().unwrap_or(false);
        let inside = |p: usize| {
            let (point, piece) = (self.points.get(p).map(|q| q.id.as_str())?, self.cut_piece_of_inner_point(p)?);
            Some(format!("`{point}` is inside `{piece}`, which follows a projected curve: use an end of `{piece}`, or Break Link on it first"))
        };
        for k in self.constraints.iter().filter(|k| !known.contains(&k.id)) {
            if let Some(p) = k.kind.indices().0.into_iter().find(is_inner) {
                return inside(p);
            }
            if let ConstraintKind::ArcLength { c, .. } | ConstraintKind::PointAlong { c, .. } = k.kind
                && self.cut_spline_source(c).is_some()
                && let Some(piece) = self.curves.get(c)
            {
                return Some(format!("`{}` follows a projected curve, which gives it its length: use Break Link on it first", piece.id));
            }
        }
        let of_a_piece: BTreeSet<usize> = pieces.into_iter().map(|(ci, _)| ci).collect();
        let user = self.curves.iter().enumerate().filter(|(ci, _)| !of_a_piece.contains(ci));
        user.flat_map(|(_, c)| c.kind.point_ids()).find(is_inner).and_then(inside)
    }

    fn inner_points(&self, ci: usize) -> Vec<usize> {
        let Some(CurveKind::Spline { pts, .. }) = self.curves.get(ci).map(|c| &c.kind) else { return Vec::new() };
        let inner = pts.len().saturating_sub(2);
        pts.iter().skip(1).take(inner).copied().collect()
    }

    /// Is `p` held on curve `c`?
    fn tied(&self, p: usize, c: usize) -> bool {
        self.constraints.iter().any(|k| !k.driven && k.kind == ConstraintKind::PointOnCurve { p, c })
    }

    /// The ends of every piece, each once.
    pub fn cut_piece_ends(&self) -> Vec<usize> {
        let ends: BTreeSet<usize> =
            self.cut_splines().into_iter().filter_map(|(ci, _)| self.curves.get(ci)?.kind.ends()).flat_map(|(a, b)| [a, b]).collect();
        ends.into_iter().collect()
    }

    /// Hold the ends of piece `ci` on its source, where they are not held yet.
    pub fn tie_cut_ends(&mut self, ci: usize) -> Result<()> {
        let (Some(source), Some((a, b))) = (self.cut_spline_source(ci), self.curves.get(ci).and_then(|c| c.kind.ends())) else { return Ok(()) };
        for p in [a, b] {
            if !self.tied(p, source) {
                self.add_constraint(ConstraintKind::PointOnCurve { p, c: source }, None)?;
            }
        }
        Ok(())
    }

    /// Cut a new piece out of the linked spline, ellipse or conic `source`, between the points
    /// `ends`, which lie on it. `span`: about where, as shares of its length ([`Curve::cut_span`]).
    /// The source stays whole in its link, hidden.
    pub fn add_cut_piece(&mut self, source: usize, ends: [usize; 2], span: [f64; 2]) -> Result<usize> {
        let invalid = SketchError::Invalid;
        let from = self.curves.get(source).filter(|c| c.link.is_some()).cloned().ok_or_else(|| invalid("no projected curve to cut".into()))?;
        let (Some(p), Some(q)) = (self.point(ends[0]), self.point(ends[1])) else { return Err(invalid("a piece's end is missing".into())) };
        let shape = Source::of(self, source).ok_or_else(|| invalid(format!("`{}` has no shape to cut", from.id)))?;
        let piece = shape.piece(p, q, span).map_err(|why| {
            invalid(match why {
                Why::Off => format!("the cut is not on `{}`", from.id),
                Why::Met => format!("the piece of `{}` would have no length", from.id),
                Why::Refused(why) => format!("`{}` cannot be cut there: {why}", from.id),
            })
        })?;
        let span = shape.span(&piece).ok_or_else(|| invalid(format!("`{}` has no length to cut", from.id)))?;
        let mut pts = vec![ends[0]];
        for at in inner(&piece.points) {
            let i = self.add_point(*at, None)?;
            if let Some(point) = self.points.get_mut(i) {
                point.fixed = true;
            }
            pts.push(i);
        }
        pts.push(ends[1]);
        let kind = CurveKind::Spline { pts, degree: piece.degree, control: true, periodic: false, handles: Vec::new(), nurbs: Some(piece.nurbs) };
        let ci = self.add_curve(kind, None)?;
        if let Some(c) = self.curves.get_mut(ci) {
            c.cut_from = Some(from.id);
            c.cut_span = Some(span);
        }
        let order = from.link.as_deref().and_then(|link| self.source_orders.0.get(link)).or_else(|| self.order_of_pieces(source)).cloned();
        self.set_cut_order(ci, order);
        self.tie_cut_ends(ci)?;
        Ok(ci)
    }

    /// Curve `ci` as the piece it is between its ends now.
    fn piece_now(&self, ci: usize, source: &Source) -> std::result::Result<Piece, Why> {
        let curve = self.curves.get(ci).ok_or(Why::Off)?;
        let (a, b) = curve.kind.ends().ok_or(Why::Off)?;
        let (p, q) = self.point(a).zip(self.point(b)).ok_or(Why::Off)?;
        match curve.cut_span.filter(|[a, b]| a.is_finite() && b.is_finite() && a != b) {
            Some(span) => match self.piece_as_stored(ci, source, p, q, span) {
                Some(piece) => Ok(piece),
                None => source.piece(p, q, span),
            },
            None => self.piece_like_drawn(ci, source, p, q),
        }
    }

    /// The stretch of its source that piece `ci` is now; where its ends are not on it, the one
    /// it last was. `None` for any other curve, and where the source has no shape.
    pub(crate) fn stretch(&self, ci: usize) -> Option<Stretch> {
        let source = Source::of(self, self.cut_spline_source(ci)?)?;
        let last = || {
            let place = |s: f64| {
                let turn = if source.closed { s.floor() } else { 0.0 };
                Some(source.at_share(s - turn)? + turn)
            };
            let [a, b] = self.curves.get(ci)?.cut_span.filter(|[a, b]| a.is_finite() && b.is_finite())?;
            Some([place(a)?, place(b)?])
        };
        let ends = self.piece_now(ci, &source).ok().map(|piece| piece.ends.map(|place| place.at())).or_else(last)?;
        let spans = bspline::CurveSpans::of(source.degree, &source.knots, &source.ctrl).ok()?;
        Some(Stretch { spans, record: source.record, closed: source.closed, ends })
    }

    /// The piece of a closed `source` between `p` and `q`, where curve `ci` is stored as that piece
    /// already. Which turn an end is on takes its share of the length. But each place of an end
    /// makes one piece each way round, and where that is the stored one, nothing has moved and
    /// nothing needs measuring. (An open source has no turns, and [`Source::place`] measures
    /// nothing where an end is at one place.)
    fn piece_as_stored(&self, ci: usize, source: &Source, p: Vec2, q: Vec2, span: [f64; 2]) -> Option<Piece> {
        if !source.closed {
            return None;
        }
        let (a, b) = (source.places(p).ok()?, source.places(q).ok()?);
        let ([a], [b]) = (a.as_slice(), b.as_slice()) else { return None };
        let onward = span[1] > span[0];
        let turned = |passed: bool| if passed { 1.0 } else { 0.0 };
        let from = Place { u: *a, turn: turned(!onward && a <= b), share: None };
        let to = Place { u: *b, turn: turned(onward && b <= a), share: None };
        source.between(from, to).ok().filter(|piece| self.stores(ci, piece))
    }

    /// Whether curve `ci` is stored as `piece` between its ends, to the last bit.
    fn stores(&self, ci: usize, piece: &Piece) -> bool {
        let Some(CurveKind::Spline { pts, degree, nurbs: Some(nurbs), .. }) = self.curves.get(ci).map(|c| &c.kind) else { return false };
        let same = |(i, at): (&usize, &Vec2)| self.points.get(*i).is_some_and(|point| point.fixed && point.pos == *at);
        *degree == piece.degree
            && *nurbs == piece.nurbs
            && pts.len() == piece.points.len()
            && self.inner_points(ci).iter().zip(inner(&piece.points)).all(same)
    }

    /// The piece of `source` between `p` and `q` that runs most nearly as curve `ci` is drawn, for
    /// one that doesn't say which way it runs.
    fn piece_like_drawn(&self, ci: usize, source: &Source, p: Vec2, q: Vec2) -> std::result::Result<Piece, Why> {
        let Some(CurveKind::Spline { pts, degree, nurbs: Some(nurbs), .. }) = self.curves.get(ci).map(|c| &c.kind) else { return Err(Why::Off) };
        let drawn: Vec<Vec2> = pts.iter().map(|i| self.point(*i)).collect::<Option<_>>().ok_or(Why::Off)?;
        let miss = |piece: &Piece| -> Option<f64> {
            [0.25, 0.5, 0.75].into_iter().try_fold(0.0_f64, |worst, t| {
                Some(worst.max(nurbs.point(&drawn, *degree, t)?.dist(piece.nurbs.point(&piece.points, piece.degree, t)?)))
            })
        };
        let turns: &[f64] = if source.closed { &[-1.0, 0.0, 1.0] } else { &[0.0] };
        let mut best: Option<(f64, Piece)> = None;
        for a in source.places(p)? {
            for b in source.places(q)? {
                for turn in turns {
                    let (from, to) = (Place { u: a, turn: 0.0, share: None }, Place { u: b, turn: *turn, share: None });
                    let Ok(piece) = source.between(from, to) else { continue };
                    if let Some(miss) = miss(&piece)
                        && best.as_ref().is_none_or(|(least, _)| miss < *least)
                    {
                        best = Some((miss, piece));
                    }
                }
            }
        }
        best.map(|(_, piece)| piece).ok_or(Why::Met)
    }

    /// Add the points `more` to a piece's inner points `kept`, each by its id where that is free.
    /// False, and nothing changed, where the sketch can't take them.
    fn grow_inner<'a>(&mut self, kept: &mut Vec<usize>, more: impl Iterator<Item = (Option<&'a str>, Vec2)>) -> bool {
        let had = kept.len();
        for (id, at) in more {
            let named = id.and_then(|id| self.add_point(at, Some(id)).ok());
            let Some(i) = named.or_else(|| self.add_point(at, None).ok()) else {
                let added: Vec<usize> = kept.drain(had..).collect();
                self.remove_points(&added);
                return false;
            };
            kept.push(i);
        }
        true
    }

    /// Store `piece` of `source` as curve `ci`, whose ends stay. Without `resize` one of another
    /// count is not stored: whoever solves and drags refers to the points by index. False when it
    /// is not stored.
    fn put_piece(&mut self, ci: usize, source: &Source, piece: Piece, resize: bool) -> bool {
        let Some(CurveKind::Spline { pts, .. }) = self.curves.get(ci).map(|c| &c.kind) else { return false };
        let (Some(first), Some(last), have) = (pts.first().copied(), pts.last().copied(), self.inner_points(ci)) else { return false };
        let want: Vec<Vec2> = inner(&piece.points).to_vec();
        if have.len() != want.len() && !resize {
            return false;
        }
        let Some(span) = source.span(&piece) else { return false };
        let mut kept: Vec<usize> = have.iter().copied().take(want.len()).collect();
        if !self.grow_inner(&mut kept, want.iter().skip(have.len()).map(|at| (None, *at))) {
            return false;
        }
        for (i, at) in kept.iter().zip(&want) {
            if let Some(point) = self.points.get_mut(*i) {
                point.pos = *at;
                point.fixed = true;
            }
        }
        if let Some(c) = self.curves.get_mut(ci) {
            let all = std::iter::once(first).chain(kept).chain(std::iter::once(last)).collect();
            c.kind =
                CurveKind::Spline { pts: all, degree: piece.degree, control: true, periodic: false, handles: Vec::new(), nurbs: Some(piece.nurbs) };
            c.cut_span = Some(span);
        }
        let surplus: Vec<usize> = have.into_iter().skip(want.len()).collect();
        self.remove_points(&surplus);
        true
    }

    /// Compute every piece again between its ends, wherever a solve or a drag has put them. The
    /// ends are not touched, no count or id changes, and a second run changes nothing. A piece
    /// whose ends are not on the source (the sketch isn't solved) stays as it is, and so does one
    /// whose ends met: those are returned, by id.
    pub fn refresh_cut_pieces(&mut self) -> Vec<String> {
        self.refresh_cut_pieces_with(false)
    }

    fn refresh_cut_pieces_with(&mut self, resize: bool) -> Vec<String> {
        let mut sources: BTreeMap<usize, Option<Source>> = BTreeMap::new();
        let mut stuck = Vec::new();
        for (ci, source) in self.cut_splines() {
            // By id: storing a piece of another count renumbers points, never curves.
            let Some(shape) = sources.entry(source).or_insert_with(|| Source::of(self, source)) else { continue };
            let stored = match self.piece_now(ci, shape) {
                // As most are at each step of a drag. Only one that changed is measured, for its span.
                Ok(piece) if self.stores(ci, &piece) && self.curves.get(ci).is_some_and(|c| c.cut_span.is_some()) => true,
                Ok(piece) => self.put_piece(ci, shape, piece, resize),
                Err(Why::Off) => true,
                Err(_) => false,
            };
            if !stored {
                stuck.extend(self.curves.get(ci).map(|c| c.id.clone()));
            }
        }
        stuck
    }

    /// Did a step from the positions `before`, at which the pieces were computed, bring the ends of
    /// a piece together, past each other or more than once round a closed curve? A drag
    /// stops before it, as it does before a line has no length. Only pieces with an end that moved
    /// are looked at, and not those in `known`: their ends had met before the drag, wherever it goes.
    pub fn cut_pieces_met(&self, before: &[Vec2], known: &[String]) -> bool {
        self.cut_splines().into_iter().any(|(ci, source)| {
            let Some(curve) = self.curves.get(ci).filter(|c| !known.contains(&c.id)) else { return false };
            let Some((a, b)) = curve.kind.ends() else { return false };
            if self.point(a) == before.get(a).copied() && self.point(b) == before.get(b).copied() {
                return false;
            }
            Source::of(self, source).is_some_and(|shape| matches!(self.piece_now(ci, &shape), Err(Why::Met | Why::Refused(_))))
        })
    }

    /// Turn piece `ci` into an ordinary spline where it is: it names no source, its inner points are
    /// free, and its ends are no longer held on the source (unless another piece ends there).
    pub fn release_cut_piece(&mut self, ci: usize) {
        let source = self.cut_spline_source(ci);
        let ends = self.curves.get(ci).and_then(|c| c.kind.ends());
        for p in self.inner_points(ci) {
            if let Some(point) = self.points.get_mut(p) {
                point.fixed = false;
            }
        }
        if let Some(c) = self.curves.get_mut(ci) {
            c.cut_from = None;
            c.cut_span = None;
            c.cut_order = None;
        }
        let (Some(source), Some((a, b))) = (source, ends) else { return };
        let shared: BTreeSet<usize> = self
            .cut_splines()
            .into_iter()
            .filter(|(_, s)| *s == source)
            .filter_map(|(other, _)| self.curves.get(other)?.kind.ends())
            .flat_map(|(a, b)| [a, b])
            .collect();
        self.constraints
            .retain(|k| !matches!(k.kind, ConstraintKind::PointOnCurve { p, c } if c == source && (p == a || p == b) && !shared.contains(&p)));
    }

    /// Release every piece that has lost its source, or whose end is no longer held on it: nothing
    /// would keep that end there, and the next refresh would pull the rest of the piece away from
    /// it. Returns the pieces, by id. Run after every edit, link update and load.
    pub fn settle_cut_pieces(&mut self) -> Vec<String> {
        let mut released = Vec::new();
        for ci in 0..self.curves.len() {
            let Some(curve) = self.curves.get(ci) else { continue };
            if curve.cut_from.is_none() || !matches!(curve.kind, CurveKind::Spline { .. }) {
                continue;
            }
            let live = self.cut_spline_source(ci).is_some_and(|source| {
                self.curves.get(source).is_some_and(|c| c.link.is_some() && c.kind.is_freeform())
                    && curve.kind.ends().is_some_and(|(a, b)| self.tied(a, source) && self.tied(b, source))
            });
            if !live {
                released.push(curve.id.clone());
                self.release_cut_piece(ci);
            }
        }
        released
    }

    /// Put a design's pieces right as it is read: an older release takes a piece for a spline with
    /// fixed points. It can move an end without the rest, free or constrain an inner point, draw
    /// from one, or delete what holds an end. Nothing here fails the sketch.
    pub fn repair_cut_splines(&mut self) -> CutRepair {
        let released = self.settle_cut_pieces();
        let found: Vec<(String, bool, Option<Drawn>)> = self
            .cut_splines()
            .into_iter()
            .filter_map(|(ci, _)| {
                let freed = self.inner_points(ci).into_iter().any(|p| self.points.get(p).is_some_and(|p| !p.fixed));
                Some((self.curves.get(ci)?.id.clone(), freed, self.drawn(ci)))
            })
            .collect();
        let mut inner = vec![false; self.points.len()];
        self.mark_cut_piece_points(&mut inner);
        let held = |k: &ConstraintKind| k.indices().0.iter().any(|p| inner.get(*p).copied().unwrap_or(false));
        let dropped: Vec<String> = self.constraints.iter().filter(|k| held(&k.kind)).map(|k| k.id.clone()).collect();
        self.constraints.retain(|k| !held(&k.kind));
        for (point, inner) in self.points.iter_mut().zip(&inner) {
            if *inner && !point.fixed {
                point.fixed = true;
            }
        }
        let (guides, parted) = self.part_from_inner_points(&inner);
        self.refresh_cut_pieces_with(true);
        let kept = |id: &str, was: &Option<Drawn>| {
            let now = self.curve_index(id).and_then(|ci| self.drawn(ci));
            was.as_ref().zip(now.as_ref()).is_some_and(|(was, now)| drawn_alike(was, now))
        };
        let restored = found.iter().filter(|(id, freed, was)| *freed || !kept(id, was)).map(|(id, ..)| id.clone()).collect();
        CutRepair { released, dropped, guides, parted, restored }
    }

    fn drawn(&self, ci: usize) -> Option<Drawn> {
        let CurveKind::Spline { pts, degree, nurbs, .. } = &self.curves.get(ci)?.kind else { return None };
        Some((pts.iter().map(|p| self.point(*p)).collect::<Option<_>>()?, *degree, nurbs.clone()))
    }

    /// Take every other curve off the pieces' inner points `inner`: the guide lines between a
    /// piece's own control points go, any other curve gets a point of its own in the same place.
    /// Returns both, by id.
    fn part_from_inner_points(&mut self, inner: &[bool]) -> (Vec<String>, Vec<String>) {
        let pieces: BTreeSet<usize> = self.cut_splines().into_iter().map(|(ci, _)| ci).collect();
        let owners: BTreeSet<String> = pieces.iter().filter_map(|ci| self.curves.get(*ci)).map(|c| c.id.clone()).collect();
        let guides: Vec<usize> = (0..self.curves.len())
            .filter(|ci| self.curves.get(*ci).and_then(Curve::spline_guide_owner).is_some_and(|owner| owners.contains(owner)))
            .collect();
        let gone: Vec<String> = guides.iter().filter_map(|ci| self.curves.get(*ci)).map(|c| c.id.clone()).collect();
        let is_inner = |p: usize| inner.get(p).copied().unwrap_or(false);
        let mut parted = Vec::new();
        for ci in (0..self.curves.len()).filter(|ci| !pieces.contains(ci) && !guides.contains(ci)) {
            let Some(kind) = self.curves.get(ci).map(|c| c.kind.clone()) else { continue };
            let mut own: BTreeMap<usize, usize> = BTreeMap::new();
            for p in kind.point_ids().into_iter().filter(|p| is_inner(*p)) {
                if !own.contains_key(&p)
                    && let Some(at) = self.point(p)
                    && let Ok(new) = self.add_point(at, None)
                {
                    own.extend([(p, new)]);
                }
            }
            if let Some(c) = self.curves.get_mut(ci).filter(|_| !own.is_empty()) {
                c.kind.map_points(&|p| own.get(&p).copied().unwrap_or(p));
                parted.push(c.id.clone());
            }
        }
        // Last: removing a curve renumbers what follows it. A point the piece uses stays.
        if !guides.is_empty() {
            self.remove_curves(&guides);
        }
        (gone, parted)
    }

    /// This sketch as [`Sketch::place_cut_pieces`] needs it after an update of link `id`: `None`
    /// where no piece of a spline, ellipse or conic is cut from the link.
    pub(crate) fn before_cut_update(&self, id: &str) -> Option<Sketch> {
        let of_link = |(_, source): &(usize, usize)| self.curves.get(*source).is_some_and(|c| c.link.as_deref() == Some(id));
        self.cut_splines().iter().any(of_link).then(|| self.clone())
    }

    /// After an update of link `id`: every piece's ends go to the shares of the new source's length
    /// they had of the old one's, and the piece is computed there. `before`: the sketch before the
    /// update ([`Sketch::before_cut_update`]), whose shares are those of its positions, as a stored
    /// span may be older. A piece whose source is gone, is no spline, ellipse or conic any more, or
    /// no longer has that stretch (a closed curve opened inside it) is released. Returns those, by
    /// id. Where the update changed nothing, nothing is measured.
    ///
    /// All else on the source goes by its start and its end, and changes ends with it when it is
    /// reversed with as many points. A piece is a stretch of it, so it stays where it is then: the ids
    /// of the points of a source that another sketch has tell ([`Curve::cut_order`]), and the shapes
    /// where they don't ([`Source::read_as`]). Where those don't tell either, it is released too. So it
    /// is where a source of several curves, one to a span, was reversed: each is another span then.
    pub(crate) fn place_cut_pieces(&mut self, id: &str, before: Option<Sketch>) -> Vec<String> {
        let Some(before) = before else { return self.settle_cut_pieces() };
        let order = self.source_orders.0.get(id).cloned();
        let one_curve = self.link_curves(id).len() == 1;
        let mut read: BTreeMap<usize, Option<Updated>> = BTreeMap::new();
        let mut pieces = Vec::new();
        // Pieces share ends, so where the sketch can't take the points that all of a source's get, none
        // is changed.
        let mut room = crate::limits::max_points().saturating_sub(self.points.len());
        let mut fits = |source: usize, new: &Source| {
            let want = new.count().saturating_sub(2);
            let of_source = before.cut_splines().into_iter().filter(|(_, s)| *s == source);
            let more: usize = of_source.map(|(piece, _)| want.saturating_sub(before.inner_points(piece).len())).sum();
            let left = room.checked_sub(more);
            room = left.unwrap_or(room);
            left.is_some()
        };
        // Where each piece goes, before anything is moved.
        let mut going: Vec<(usize, usize, Goes)> = Vec::new();
        for (was, source) in before.cut_splines() {
            let (Some(piece), Some(from)) = (before.curves.get(was), before.curves.get(source)) else { continue };
            if from.link.as_deref() != Some(id) {
                continue;
            }
            pieces.push(piece.id.clone());
            let Some(ci) = self.curve_index(&piece.id) else { continue };
            let updated = read.entry(source).or_insert_with(|| {
                let old = Source::of(&before, source)?;
                let now = self.curve_index(&from.id)?;
                let new = Source::of(self, now)?;
                if old.same(&new) {
                    return Some(Updated { old, new: None });
                }
                let told = before.order_of_pieces(source).zip(order.as_ref());
                let reading = match told.and_then(|(was, now)| Some((was, now, was.turned_to(now)?))) {
                    Some((.., true)) if !one_curve => None,
                    Some((was, now, reversed)) => old.read_by_points(&new, was, now, reversed),
                    None => old.read_as(&new, before.own_start(from)),
                }
                .filter(|_| fits(source, &new))?;
                Some(Updated { old, new: Some((new, reading)) })
            });
            let goes = match updated {
                None => Goes::Nowhere,
                Some(Updated { new: None, .. }) => Goes::AsItWas,
                Some(Updated { old, new: Some((new, reading)) }) => {
                    let span = before.piece_now(was, old).ok().and_then(|piece| old.span(&piece)).or(piece.cut_span);
                    let to = span.and_then(|span| self.cut_piece_on(ci, new, *reading, span));
                    to.map_or(Goes::Nowhere, |(piece, ends)| Goes::To(Box::new(piece), ends))
                }
            };
            going.push((ci, source, goes));
        }
        // One that goes nowhere keeps its ends, so a piece that shares one, and would move it, goes
        // nowhere either.
        let ends = |ci: usize| -> Vec<usize> {
            let both = self.curves.get(ci).and_then(|c| c.kind.ends()).map_or(Vec::new(), |(a, b)| vec![a, b]);
            both.into_iter().filter(|p| !self.point_locked(*p)).collect()
        };
        let mut stay: BTreeSet<usize> = going.iter().filter(|(.., goes)| matches!(goes, Goes::Nowhere)).flat_map(|(ci, ..)| ends(*ci)).collect();
        loop {
            let had = stay.len();
            for (ci, _, goes) in &mut going {
                if matches!(goes, Goes::To(..)) && ends(*ci).iter().any(|p| stay.contains(p)) {
                    *goes = Goes::Nowhere;
                    stay.extend(ends(*ci));
                }
            }
            if stay.len() == had {
                break;
            }
        }
        for (ci, source, goes) in going {
            let as_it_was = matches!(goes, Goes::AsItWas);
            let placed = match (goes, read.get(&source)) {
                (Goes::AsItWas, _) => true,
                (Goes::To(piece, ends), Some(Some(Updated { new: Some((new, _)), .. }))) => self.place_cut_piece(ci, new, *piece, ends),
                _ => false,
            };
            if !placed {
                self.release_cut_piece(ci);
                continue;
            }
            // A curve that is as it was still runs the way that was known, whoever read it.
            if order.is_some() || !as_it_was {
                self.set_cut_order(ci, order.clone());
            }
        }
        self.settle_cut_pieces();
        pieces.retain(|id| self.curve_index(id).and_then(|c| self.curves.get(c)).is_some_and(|c| c.cut_from.is_none()));
        pieces
    }

    /// Move the points of link `id`, each to `to` of where it is, and with them the pieces cut from its
    /// curves. A piece's end that something else holds stays, for the solve.
    pub fn move_link_points(&mut self, id: &str, to: impl Fn(Vec2) -> Vec2) {
        let mut moved: BTreeSet<usize> = self.link_points(id).into_iter().collect();
        let mut orders = Vec::new();
        for (ci, source) in self.cut_splines() {
            if self.curves.get(source).is_some_and(|c| c.link.as_deref() == Some(id)) {
                let ends = self.curves.get(ci).and_then(|c| c.kind.ends()).map_or(Vec::new(), |(a, b)| vec![a, b]);
                moved.extend(ends.into_iter().filter(|p| !self.point_locked(*p)));
                moved.extend(self.inner_points(ci));
                orders.push((ci, self.order_of_pieces(source).cloned()));
            }
        }
        for i in moved {
            if let Some(p) = self.points.get_mut(i) {
                p.pos = to(p.pos);
            }
        }
        for (ci, order) in orders {
            self.set_cut_order(ci, order);
        }
    }

    /// Where a curve with a start of its own has that start once it is reversed: a closed curve of
    /// another sketch where it was. `None` for a model edge, and for an ellipse.
    fn own_start(&self, curve: &Curve) -> Option<f64> {
        let link = self.link(curve.link.as_deref()?)?;
        let drawn = matches!(link.source, LinkSource::SketchCurve { .. });
        (drawn && matches!(curve.kind, CurveKind::Spline { .. } | CurveKind::Conic { .. })).then_some(0.0)
    }

    /// Piece `ci` on `new`, at the shares that `reading` gives for `span`, and where its ends are then.
    /// `None` where `new` has no such piece. Nothing is changed.
    fn cut_piece_on(&self, ci: usize, new: &Source, reading: bspline::Carried, span: [f64; 2]) -> Option<(Piece, [Vec2; 2])> {
        let on = |s: f64| if reading.reversed { reading.shift - s } else { reading.shift + s };
        let mut span = span.map(on);
        if !new.closed {
            if span.iter().any(|s| !(*s >= -SAME_SHARE && *s <= 1.0 + SAME_SHARE)) {
                return None;
            }
            span = span.map(|s| s.clamp(0.0, 1.0));
        }
        let place = |s: f64| {
            let turn = if new.closed { s.floor() } else { 0.0 };
            Some(Place { u: new.at_share(s - turn)?, turn, share: Some(s - turn) })
        };
        let (a, b) = (place(span[0])?, place(span[1])?);
        let piece = new.between(a, b).ok()?;
        let (p, q) = self.curves.get(ci).and_then(|c| c.kind.ends())?;
        // From the source itself, so that two pieces that share an end put it at one place.
        let at = |i: usize, place: Place| if self.point_locked(i) { self.point(i) } else { new.point(place.u).or_else(|| self.point(i)) };
        let (p, q) = (at(p, a)?, at(q, b)?);
        // As the next refresh computes it, from where the ends are: the place found again for a point
        // differs from the one it was put at in the last bit. An end that stays elsewhere has none.
        let piece = new.piece(p, q, span).unwrap_or(piece);
        // All that storing it asks for but room, which was counted, and points in range, which every
        // piece has ([`Source::between`]): it can't fail once others have moved.
        new.span(&piece)?;
        [p, q].into_iter().all(in_range).then_some((piece, [p, q]))
    }

    /// Store `piece` of `new` as piece `ci`, with its ends at `[p, q]`: these last, so that one that can't
    /// be stored is as it was.
    fn place_cut_piece(&mut self, ci: usize, new: &Source, piece: Piece, [p, q]: [Vec2; 2]) -> bool {
        if !self.put_piece(ci, new, piece, true) {
            return false;
        }
        if let Some((a, b)) = self.curves.get(ci).and_then(|c| c.kind.ends()) {
            for (i, at) in [(a, p), (b, q)] {
                if let Some(point) = self.points.get_mut(i) {
                    point.pos = at;
                }
            }
        }
        true
    }

    /// After a solve that failed: every piece as it is in `solved`, ends, inside and all, so that
    /// both are of one state. The source may have another number of points by now, and the piece
    /// with it: it gets as many as it had, which can renumber the sketch's points. Returns whether
    /// there was a piece to put back; where the sketch hasn't room for all of them none is, and nothing
    /// has changed. What is offset from the pieces and what driven dimensions measure
    /// is as they are then.
    pub fn restore_cut_pieces(&mut self, solved: &Sketch) -> bool {
        let all: Vec<usize> = self.cut_splines().into_iter().map(|(ci, _)| ci).collect();
        self.pieces_in(&all, solved).is_some_and(|pieces| self.restore_pieces(pieces))
    }

    /// After a solve that brought the ends of the pieces `met` together
    /// ([`Sketch::refresh_cut_pieces`]): each as it is in `solved`, as after a solve that failed. A
    /// piece that has an end in common with one of them goes back with it, and so on, and so do the
    /// sketch's own points that are held on such an end, so that what was joined stays joined.
    pub fn restore_met_pieces(&mut self, solved: &Sketch, met: &[String]) -> bool {
        let pieces: Vec<(usize, usize, usize)> =
            self.cut_splines().into_iter().filter_map(|(ci, _)| self.curves.get(ci)?.kind.ends().map(|(a, b)| (ci, a, b))).collect();
        let is_met = |ci: usize| self.curves.get(ci).is_some_and(|c| met.contains(&c.id));
        let mut back: BTreeSet<usize> = pieces.iter().filter(|(ci, ..)| is_met(*ci)).flat_map(|(_, a, b)| [*a, *b]).collect();
        let joined: Vec<(usize, usize)> = self
            .constraints
            .iter()
            .filter(|k| !k.driven)
            .filter_map(|k| if let ConstraintKind::Coincident { p, q } = k.kind { Some((p, q)) } else { None })
            .filter(|(p, q)| !self.point_locked(*p) && !self.point_locked(*q))
            .collect();
        loop {
            let have = back.len();
            for (a, b) in pieces.iter().map(|(_, a, b)| (*a, *b)).chain(joined.iter().copied()) {
                if back.contains(&a) || back.contains(&b) {
                    back.extend([a, b]);
                }
            }
            if back.len() == have {
                break;
            }
        }
        let theirs: Vec<usize> = pieces.iter().filter(|(_, a, _)| back.contains(a)).map(|(ci, ..)| *ci).collect();
        let Some(theirs) = self.pieces_in(&theirs, solved) else { return false };
        for p in &back {
            if let Some(point) = self.points.get_mut(*p)
                && let Some(at) = solved.point_index(&point.id).and_then(|i| solved.point(i))
            {
                point.pos = at;
            }
        }
        self.restore_pieces(theirs)
    }

    /// What the `pieces` are in `solved`, to give back in this order: those that give points up come
    /// first, so that the others have their room and their ids whatever order the curves are in. `None`
    /// where none is a piece there, or where the sketch hasn't room for all of them together.
    fn pieces_in<'a>(&self, pieces: &[usize], solved: &'a Sketch) -> Option<Vec<PieceIn<'a>>> {
        let mut found: Vec<PieceIn> = pieces.iter().filter_map(|ci| self.piece_in(*ci, solved)).collect();
        let have = |piece: &PieceIn| self.inner_points(piece.ci).len();
        let more: usize = found.iter().map(|piece| piece.inner.len().saturating_sub(have(piece))).sum();
        let fewer: usize = found.iter().map(|piece| have(piece).saturating_sub(piece.inner.len())).sum();
        let after = self.points.len().saturating_sub(fewer).saturating_add(more);
        if found.is_empty() || (more > 0 && after > crate::limits::max_points()) {
            return None;
        }
        found.sort_by_key(|piece| piece.inner.len() > have(piece));
        Some(found)
    }

    /// Piece `ci` as it is in `solved`: `None` where it is no piece there.
    fn piece_in<'a>(&self, ci: usize, solved: &'a Sketch) -> Option<PieceIn<'a>> {
        let now = self.curves.get(ci)?;
        now.kind.ends()?;
        let was = solved.curves.get(solved.curve_index(&now.id)?).filter(|c| c.cut_from.is_some() && c.cut_from == now.cut_from)?;
        let CurveKind::Spline { pts, .. } = &was.kind else { return None };
        let points: Vec<(&str, Vec2)> = pts.iter().map(|i| solved.points.get(*i).map(|p| (p.id.as_str(), p.pos))).collect::<Option<_>>()?;
        let [(_, start), inner @ .., (_, end)] = points.as_slice() else { return None };
        Some(PieceIn { ci, was, ends: [*start, *end], inner: inner.to_vec() })
    }

    fn restore_pieces(&mut self, pieces: Vec<PieceIn>) -> bool {
        // By index: points are renumbered on the way, curves never.
        let mut restored = false;
        for piece in pieces {
            restored |= self.restore_piece(piece).is_some();
        }
        if restored {
            // The pieces aren't computed again: their source may have another shape by now. An offset
            // that can't be made from the old shape stays as it was.
            let _ = self.refresh_offsets_of_pieces_as_they_are();
            refresh_driven_dimensions(self);
        }
        restored
    }

    fn restore_piece(&mut self, piece: PieceIn) -> Option<()> {
        let PieceIn { ci, was, ends: [start, end], inner } = piece;
        let (a, b) = self.curves.get(ci)?.kind.ends()?;
        let have = self.inner_points(ci);
        let mut kept: Vec<usize> = have.iter().copied().take(inner.len()).collect();
        if !self.grow_inner(&mut kept, inner.iter().skip(have.len()).map(|(id, at)| (Some(*id), *at))) {
            return None;
        }
        let places = inner.iter().map(|(_, at)| *at);
        for (i, at) in [(a, start), (b, end)].into_iter().chain(kept.iter().copied().zip(places)) {
            if let Some(point) = self.points.get_mut(i) {
                point.pos = at;
            }
        }
        for i in &kept {
            if let Some(point) = self.points.get_mut(*i) {
                point.fixed = true;
            }
        }
        if let Some(c) = self.curves.get_mut(ci) {
            c.kind.clone_from(&was.kind);
            if let CurveKind::Spline { pts, .. } = &mut c.kind {
                *pts = std::iter::once(a).chain(kept).chain(std::iter::once(b)).collect();
            }
            c.cut_span = was.cut_span;
            c.cut_order.clone_from(&was.cut_order);
        }
        let surplus: Vec<usize> = have.into_iter().skip(inner.len()).collect();
        self.remove_points(&surplus);
        Some(())
    }

    /// Give piece `ci` the knots, weights, span and order of `from`, the same piece of a solved copy of
    /// this sketch whose positions it has been given: they are one value with them.
    pub fn adopt_cut_piece(&mut self, ci: usize, from: &Curve) {
        let Some(c) = self.curves.get_mut(ci).filter(|c| c.cut_from.is_some() && c.cut_from == from.cut_from) else { return };
        if let (CurveKind::Spline { nurbs, degree, .. }, CurveKind::Spline { nurbs: n, degree: d, .. }) = (&mut c.kind, &from.kind) {
            nurbs.clone_from(n);
            *degree = *d;
            c.cut_span = from.cut_span;
            c.cut_order.clone_from(&from.cut_order);
        }
    }

    /// Is a piece's end `p`, or a point joined to it, held by more than its ties: a cutter, a
    /// dimension, a fixed point? Then those say where it is, and it can't be kept at its place.
    fn cut_end_placed(&self, p: usize) -> bool {
        let mut joined = BTreeSet::from([p]);
        loop {
            let more: Vec<usize> = self
                .constraints
                .iter()
                .filter(|k| !k.driven)
                .filter_map(|k| match k.kind {
                    ConstraintKind::Coincident { p, q } if joined.contains(&p) && !joined.contains(&q) => Some(q),
                    ConstraintKind::Coincident { p, q } if joined.contains(&q) && !joined.contains(&p) => Some(p),
                    _ => None,
                })
                .collect();
            if more.is_empty() {
                break;
            }
            joined.extend(more);
        }
        let own: Vec<usize> = self
            .cut_splines()
            .into_iter()
            .filter(|(ci, _)| self.curves.get(*ci).is_some_and(|c| c.kind.ends().is_some_and(|(a, b)| a == p || b == p)))
            .map(|(_, s)| s)
            .collect();
        joined.iter().any(|p| self.point_locked(*p))
            || self.constraints.iter().any(|k| {
                let tie = matches!(k.kind, ConstraintKind::Coincident { .. })
                    || matches!(k.kind, ConstraintKind::PointOnCurve { c, .. } if own.contains(&c));
                !k.driven && !tie && k.kind.indices().0.iter().any(|p| joined.contains(p))
            })
    }

    /// Solve with the ends of the pieces where they are, and where that fails with only those that
    /// nothing else places. A point slides along a curve for next to nothing, so in a plain solve a
    /// line joined to a free end pulls the end to the line instead of following it. `reference` as
    /// in [`solve_with`]. False, and nothing changed, where neither solves or there is no piece;
    /// the plain solve decides then, and it is what gives the report in any case.
    pub fn solve_holding_cut_ends(&mut self, reference: Option<&[Vec2]>) -> bool {
        let ends = self.cut_piece_ends();
        let free: Vec<usize> = ends.iter().copied().filter(|p| !self.cut_end_placed(*p)).collect();
        for points in [Some(&ends), Some(&free).filter(|free| free.len() < ends.len())].into_iter().flatten() {
            if points.is_empty() {
                continue;
            }
            let mut trial = self.clone();
            let hold = Hold { points: points.clone(), radii: Vec::new() };
            if solve_with(&mut trial, &hold, reference, Analysis::StatusOnly, None).keeps_orientation() {
                *self = trial;
                return true;
            }
        }
        false
    }

    /// This solved sketch with the ends of its pieces put at `ends` and solved holding them
    /// ([`Sketch::solve_holding_cut_ends`]), with the report of the whole sketch after it. `None`,
    /// and nothing changed, where that doesn't solve.
    pub fn solved_with_cut_ends_at(
        &mut self,
        ends: &[(usize, Vec2)],
        stored: &DrivingValues,
        reference: Option<&[Vec2]>,
        analysis: Analysis,
    ) -> Option<SolveReport> {
        let mut trial = self.clone();
        for (p, at) in ends {
            if let Some(point) = trial.points.get_mut(*p) {
                point.pos = *at;
            }
        }
        if !trial.solve_holding_cut_ends(reference) {
            return None;
        }
        let report = solve_after_edit_with_analysis(&mut trial, stored, reference, analysis);
        if !report.keeps_orientation() {
            return None;
        }
        *self = trial;
        Some(report)
    }
}

/// The points of a piece between its ends.
fn inner(points: &[Vec2]) -> &[Vec2] {
    points.get(1..points.len().saturating_sub(1)).unwrap_or(&[])
}
