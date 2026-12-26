//! Which way a linked curve runs. A spline of another sketch has a start and an end, and what is
//! held on a projection of it is held by them: a line on its start, a share of its length, the side
//! an offset is on, the stretch that a piece cut from it is. So the copy that a sketch stores runs the way its source does:
//!
//! - Reversing the source turns every stored copy of it in the same edit
//!   ([`Sketch::turn_link_curves`]). The next reading then finds the ends where they belong,
//!   wherever the source has moved to and however many points it has by then.
//! - Every reading asks [`turned`] whether the curve runs the other way than the stored copy: of a
//!   design that a release reversed it in, which left the copies, and for a curve picked in place of
//!   the old one (Repair Link).

use std::collections::{BTreeMap, BTreeSet};

use cad_values::{Seg2, Vec2};
use solidcraft_geom::prelude::*;

use super::rebuild::{match_points, spline_turn};
use super::{LCurve, Layout, LinkGeom, LinkKind, LinkSource, layout, near_point};
use crate::model::{ConstraintKind, Curve, CurveKind, Sketch};

/// What a link's curve is read from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ReadFrom {
    /// The curve of another sketch that it was read from before.
    SameCurve,
    /// A curve picked in its place (Repair Link).
    PickedCurve,
}

/// What a closed curve's control polygon encloses, as a part of the square of its length, must be
/// more than this for the way it turns to say anything: of a circle it is 1 / 4π, of a slit 200
/// times as long as wide about this. One that crosses itself can enclose as much one way as the
/// other, and a small change of it then turns the sum round.
const TURNS: f64 = 1e-3;

/// A spline or conic as the points that say which way it runs, start first, and whether it is
/// closed.
fn run(geom: &LinkGeom) -> Option<(Vec<Vec2>, bool)> {
    match geom {
        LinkGeom::Spline { pts, periodic, .. } => {
            let (first, last) = (pts.first()?, pts.last()?);
            Some((pts.clone(), *periodic || near_point(*first, *last)))
        }
        LinkGeom::Conic { a, apex, b, .. } => Some((vec![*a, *apex, *b], false)),
        _ => None,
    }
}

/// Which way a closed spline turns: `Some(true)` for anticlockwise, `None` where that says nothing
/// ([`TURNS`]).
fn turns_left(geom: &LinkGeom) -> Option<bool> {
    let lay = layout(std::slice::from_ref(geom), LinkKind::Project).ok()?;
    let turn = spline_turn(lay.curves.first()?, &lay.pts)?;
    let (pts, _) = run(geom)?;
    let around: f64 = pts.iter().zip(pts.iter().cycle().skip(1)).map(|(p, q)| p.dist(*q)).sum();
    (turn.abs() > 2.0 * TURNS * around * around).then_some(turn > 0.0)
}

/// `geom` as a curve of a sketch of its own.
fn drawn(geom: &LinkGeom) -> Option<(Sketch, usize)> {
    let mut sk = Sketch::new();
    let source = LinkSource::SketchCurve { sketch: 0, curve: String::new() };
    let link = sk.add_link(LinkKind::Project, source, std::slice::from_ref(geom)).ok()?;
    let curve = sk.link_curves(&link).first().copied()?;
    Some((sk, curve))
}

/// Whether open curve `new` is `old` turned half round and moved, rather than `old` read from its
/// other end ([`cad_geom::sketch::turned_half_round`]). `was` and `now`: the ends of each.
fn turned_half_round(old: &LinkGeom, new: &LinkGeom, was: [Vec2; 2], now: [Vec2; 2]) -> bool {
    let (Some((old, a)), Some((new, b))) = (drawn(old), drawn(new)) else { return false };
    // How far the ends went, read from the other end: the move leaves them in each other's places.
    let moved = ((now[0] - was[1]) + (now[1] - was[0])) * 0.5;
    let at = |share: f64| crate::solver::point_along(&new, b, share).map(|p| p - moved);
    cad_geom::sketch::turned_half_round(was, |share| crate::solver::point_along(&old, a, share), at)
}

/// Whether `new`, the reading of a link's curve that takes the place of `old`, runs the other way.
/// `None` for a curve that has no start and end of its own (a circle, an arc, an ellipse, a line),
/// and for a picked curve where nothing tells.
///
/// - A closed curve runs the other way where it turns the other way.
/// - An open one whose ends went the same way, and as far, runs as it did, also where that puts one
///   end where the other was.
/// - Otherwise the ends of an open one tell by their places: where they were, or the same place in
///   the box around the whole curve ([`match_points`], by which releases up to 0.73.0 found what was
///   joined to an end when the number of points had changed). For the same curve both must agree, or
///   one that didn't move at all: a curve that only turned a quarter can bring one end to the
///   other's side.
/// - Half a turn exchanges the ends too. The same curve turned half round runs as it did, unless it
///   is the same after half a turn: then nothing tells it from a reversed one, and it counts as that.
/// - Otherwise the same curve runs as it did.
pub(crate) fn turned(old: &LinkGeom, new: &LinkGeom, from: ReadFrom) -> Option<bool> {
    let ((was, closed), (now, closes)) = (run(old)?, run(new)?);
    let as_before = (from == ReadFrom::SameCurve).then_some(false);
    if closed || closes {
        let ways = turns_left(old).zip(turns_left(new)).filter(|_| closed && closes);
        return ways.map(|(was, now)| was != now).or(as_before);
    }
    let ends = |pts: &[Vec2]| Some([*pts.first()?, *pts.last()?]);
    let ([a, b], [c, d]) = (ends(&was)?, ends(&now)?);
    if near_point(c - a, d - b) {
        return Some(false);
    }
    let kinds = |pts: &[Vec2]| (0..pts.len()).map(|i| u8::from(i != 0 && i + 1 != pts.len())).collect::<Vec<u8>>();
    let last = was.len() - 1;
    let map = match_points(&was, &kinds(&was), &now, &kinds(&now), &[0, last]);
    let end = |k: usize| map.get(k).copied().flatten();
    // Whether each end is where the other one was, for those that are found.
    let (start, end) = (end(0).map(|i| i != 0), end(last).map(|i| i == 0));
    let other_way = match (start, end) {
        (Some(other), Some(too)) if other == too => other,
        (Some(other), None) if from == ReadFrom::PickedCurve || near_point(a, if other { d } else { c }) => other,
        (None, Some(other)) if from == ReadFrom::PickedCurve || near_point(b, if other { c } else { d }) => other,
        _ => return as_before,
    };
    let both = start.is_some() && end.is_some();
    Some(other_way && !(both && from == ReadFrom::SameCurve && turned_half_round(old, new, [a, b], [c, d])))
}

/// The spline that is curve `j` of `lay`.
pub(super) fn spline_of(lay: &Layout, j: usize) -> Option<LinkGeom> {
    let LCurve::Spline(a, b, f, n, control, degree, periodic, nurbs) = lay.curves.get(j)? else { return None };
    let pts = std::iter::once(*a).chain(*f..f + n).chain([*b]).map(|i| lay.pts.get(i).copied()).collect::<Option<_>>()?;
    Some(LinkGeom::Spline { pts, control: *control, degree: *degree, periodic: *periodic, nurbs: nurbs.clone() })
}

impl Sketch {
    /// The curve of another sketch that link `id` follows was reversed
    /// ([`Sketch::reverse_spline`]): the link's curves stay where they are and run the other way, in
    /// the order and with the points in the order that the next reading has them. Each keeps its id,
    /// and so does each point, so what is held on them stays in place: a line on the point that was
    /// the start is on the end now, a share of the length is the rest from the other end, an offset
    /// is on the side it was, and a piece cut from one is the same stretch of it. False, and nothing changed, for a link that isn't splines laid
    /// out as one curve reads.
    pub fn turn_link_curves(&mut self, id: &str) -> bool {
        let curves = self.link_curves(id);
        // The points in the order the curves run through them. A curve starts where the last ended.
        let mut along: Vec<usize> = Vec::new();
        for ci in &curves {
            let Some(CurveKind::Spline { pts, handles, .. }) = self.curves.get(*ci).map(|c| &c.kind) else { return false };
            if !handles.is_empty() || !(along.is_empty() || along.last() == pts.first()) {
                return false;
            }
            along.pop();
            along.extend(pts);
        }
        if along.len() < 2 {
            return false;
        }
        // A closed one is read from the same start both ways.
        let closed = along.first() == along.last();
        if closed {
            along.pop();
        }
        if along != self.link_points(id) {
            return false;
        }
        let there: Vec<usize> =
            if closed { along.iter().take(1).chain(along.iter().skip(1).rev()).copied().collect() } else { along.iter().rev().copied().collect() };
        let places: BTreeMap<usize, usize> = along.iter().copied().zip(there).collect();
        let slots: BTreeMap<usize, usize> = curves.iter().copied().zip(curves.iter().rev().copied()).collect();
        let point = |p: usize| places.get(&p).copied().unwrap_or(p);
        let curve = |c: usize| slots.get(&c).copied().unwrap_or(c);

        let (points, held): (_, Vec<Curve>) = (self.points.clone(), curves.iter().filter_map(|ci| self.curves.get(*ci).cloned()).collect());
        for (from, to) in &places {
            if let (Some(p), Some(slot)) = (points.get(*from), self.points.get_mut(*to)) {
                slot.clone_from(p);
            }
        }
        for c in &mut self.curves {
            c.kind.map_points(&point);
        }
        let mut turned: BTreeSet<String> = BTreeSet::new();
        for (from, mut c) in curves.iter().zip(held) {
            c.kind.map_points(&point);
            if let CurveKind::Spline { pts, nurbs, .. } = &mut c.kind {
                pts.reverse();
                if let Some(knots) = nurbs {
                    *knots = knots.reversed();
                }
            }
            turned.insert(c.id.clone());
            if let Some(slot) = self.curves.get_mut(curve(*from)) {
                *slot = c;
            }
        }
        for k in &mut self.constraints {
            k.kind.remap(&|p| Some(point(p)), &|c| Some(curve(c)));
        }
        if let Some(link) = self.links.iter_mut().find(|l| l.id == id) {
            link.curve_edges.reverse();
        }
        let curves: BTreeSet<usize> = curves.into_iter().collect();
        self.follow_turned_curves(&turned, &curves);
        self.turn_cut_spans(&self.starts_from_the_other_end(&curves));
        true
    }

    /// Curves `ids`, at the indices `curves`, run the other way now, in place. What goes by the way
    /// they run goes with them: the side of an offset of one, and a share of the length from its
    /// start, which is the rest from the other end.
    pub(super) fn follow_turned_curves(&mut self, ids: &BTreeSet<String>, curves: &BTreeSet<usize>) {
        for (source, forward) in self.offsets.iter_mut().flat_map(|o| &mut o.sources) {
            *forward ^= ids.contains(source);
        }
        for offset in &mut self.freeform_offsets {
            offset.forward ^= ids.contains(&offset.source);
        }
        for (source, forward) in self.freeform_chain_offsets.iter_mut().flat_map(|o| &mut o.sources) {
            *forward ^= ids.contains(source);
        }
        let starts = self.starts_from_the_other_end(curves);
        for k in &mut self.constraints {
            if let ConstraintKind::PointAlong { c, at, .. } = &mut k.kind
                && let Some(start) = starts.get(c)
            {
                let left = start - *at;
                *at = if left < 0.0 { left + 1.0 } else { left };
            }
        }
    }

    /// [`Sketch::start_from_the_other_end`] of each of `curves`.
    fn starts_from_the_other_end(&self, curves: &BTreeSet<usize>) -> BTreeMap<usize, f64> {
        curves.iter().map(|ci| (*ci, self.start_from_the_other_end(*ci))).collect()
    }

    /// The share of its length at which curve `ci`, as it runs now, has the start it had before it
    /// was reversed: 1, its end. But a closed control point spline starts at the joint after its
    /// first `degree` points, and those were its last ones: of its `n` equal knot spans, one for each
    /// point, that joint is the one after the first `n - degree`.
    fn start_from_the_other_end(&self, ci: usize) -> f64 {
        let Some(CurveKind::Spline { pts, control: true, periodic: true, degree, .. }) = self.curves.get(ci).map(|c| &c.kind) else { return 1.0 };
        let spans: Vec<f64> = self.exact_segs(ci).unwrap_or_default().iter().map(Seg2::length).collect();
        let whole: f64 = spans.iter().sum();
        if spans.len() != pts.len() || !(whole > 0.0) {
            return 1.0;
        }
        spans.iter().take(pts.len().saturating_sub(usize::from(*degree))).sum::<f64>() / whole
    }
}
