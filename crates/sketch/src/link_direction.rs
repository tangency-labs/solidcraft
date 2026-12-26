//! Which way a linked curve runs. A spline of another sketch has a start and an end, and what is
//! held on a projection of it is held by them: a line on its start, a share of its length, the side
//! an offset is on, the stretch that a piece cut from it is. So the copy that a sketch stores runs
//! the way its source does:
//!
//! - Reversing the source turns every stored copy of it in the same edit
//!   ([`Sketch::turn_link_curves`]), and a copy that is frozen then is marked and turned when it is
//!   resumed ([`Sketch::set_link_frozen`]). So a reading of the same curve runs the way the copy
//!   does, wherever the source has moved to, however it was turned or mirrored, and however many
//!   points it has by then: nothing is guessed.
//! - A copy that a release up to 0.73.0 stored may be of a source that was reversed later, as those
//!   left the copies. It is marked when the design is opened ([`SourceRuns::Unknown`]), until the
//!   sketch is stored again, and [`turned`] tells by the shape and then by the places of the ends.
//! - For a curve picked in place of the old one (Repair Link) the places tell.

use std::collections::{BTreeMap, BTreeSet};

use cad_geom::sketch::{Way, which_way};
use cad_values::{Seg2, Vec2};
use serde::{Deserialize, Serialize};
use solidcraft_geom::prelude::*;

use super::rebuild::{match_points, spline_turn};
use super::{LCurve, Layout, LinkGeom, LinkKind, LinkSource, layout, near_point};
use crate::model::{ConstraintKind, Curve, CurveKind, Sketch};

/// What a link's curve is read from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ReadFrom {
    /// The curve of another sketch that the copy is of, which runs the way the copy does.
    SameCurve,
    /// The same curve, which may have been reversed since ([`SourceRuns::Unknown`]).
    UnsureCurve,
    /// A curve picked in its place (Repair Link).
    PickedCurve,
}

/// Which way the source of a stored copy runs, where that may not be the way the copy does
/// ([`super::Link::source_runs`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SourceRuns {
    /// Nothing says: a release up to 0.73.0 stored the copy, and reversing a spline left its copies.
    Unknown,
    /// The other way: it was reversed while the link was frozen.
    OtherWay,
}

/// The way a reading runs, against the copy it takes the place of.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Turned {
    pub other_way: bool,
    /// Another answer was as good: a curve that is its own mirror image, mirrored, or one that is
    /// the same after half a turn, turned half round, has the points it has when it is reversed.
    pub guess: bool,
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

/// `geom` as it reads once its source is reversed. A closed control point spline then starts
/// elsewhere on itself.
fn read_back(geom: &LinkGeom) -> Option<LinkGeom> {
    match geom.clone() {
        LinkGeom::Spline { mut pts, control, degree, periodic, nurbs } => {
            pts.reverse();
            Some(LinkGeom::Spline { pts, control, degree, periodic, nurbs: nurbs.map(|knots| knots.reversed()) })
        }
        LinkGeom::Conic { a, apex, b, rho } => Some(LinkGeom::Conic { a: b, apex, b: a, rho }),
        _ => None,
    }
}

/// The way `new` runs against `old` by the shape of both ([`which_way`]). `None` where that says
/// nothing.
fn way_by_shape(old: &LinkGeom, new: &LinkGeom) -> Option<Way> {
    let [(old, a), (back, c), (new, b)] = [drawn(old)?, drawn(&read_back(new)?)?, drawn(new)?];
    let along = crate::solver::point_along;
    which_way(|share| along(&old, a, share), |share| along(&new, b, share), |share| along(&back, c, share))
}

/// Whether `new`, the reading of a link's curve that takes the place of `old`, runs the other way.
/// `None` for a curve that has no start and end of its own (a circle, an arc, an ellipse, a line),
/// and for a picked curve where nothing tells.
///
/// The same curve runs as it did ([`ReadFrom::SameCurve`]). Where it may have been reversed since:
/// - An open curve whose ends went the same way, and as far, runs as it did, also where that puts
///   one end where the other was.
/// - Then the shape tells: turned, mirrored and moved in any way, a curve still runs as it did.
/// - Where the shape fits both ways or neither, the places tell, as for a picked curve, and that is
///   a guess. Where they don't, it runs as it did.
///
/// By the places:
/// - A closed curve runs the other way where it turns the other way.
/// - The ends of an open one are each where they were, or at the same place in the box around the
///   whole curve ([`match_points`], by which releases up to 0.73.0 found what was joined to an end
///   when the number of points had changed). For the same curve both must agree, or one that didn't
///   move at all: a curve that only turned a quarter can bring one end to the other's side.
pub(crate) fn turned(old: &LinkGeom, new: &LinkGeom, from: ReadFrom) -> Option<Turned> {
    let ((was, closed), (now, closes)) = (run(old)?, run(new)?);
    let as_before = Turned::default();
    let ends = |pts: &[Vec2]| Some([*pts.first()?, *pts.last()?]);
    let ([a, b], [c, d]) = (ends(&was)?, ends(&now)?);
    let open = !(closed || closes);
    if from == ReadFrom::SameCurve || open && near_point(c - a, d - b) {
        return Some(as_before);
    }
    let unsure = from == ReadFrom::UnsureCurve;
    if unsure && closed == closes {
        match way_by_shape(old, new) {
            Some(Way::Same) => return Some(as_before),
            Some(Way::Other) => return Some(Turned { other_way: true, guess: false }),
            Some(Way::Either) | None => {}
        }
    }
    let by_place = if open {
        ends_changed_places(&was, &now, unsure)
    } else {
        turns_left(old).zip(turns_left(new)).filter(|_| closed && closes).map(|(was, now)| was != now)
    };
    match by_place {
        Some(other_way) => Some(Turned { other_way, guess: unsure && other_way }),
        None => unsure.then_some(as_before),
    }
}

/// Whether the ends of an open curve with the points `now` are in each other's places of one with
/// the points `was`. `None` where that isn't told. `both`: one end alone tells only where it is
/// exactly in place.
fn ends_changed_places(was: &[Vec2], now: &[Vec2], both: bool) -> Option<bool> {
    let ([a, .., b], [c, .., d]) = (was, now) else { return None };
    let kinds = |pts: &[Vec2]| (0..pts.len()).map(|i| u8::from(i != 0 && i + 1 != pts.len())).collect::<Vec<u8>>();
    let last = was.len() - 1;
    let map = match_points(was, &kinds(was), now, &kinds(now), &[0, last]);
    let end = |k: usize| map.get(k).copied().flatten();
    // Whether each end is where the other one was, for those that are found.
    match (end(0).map(|i| i != 0), end(last).map(|i| i == 0)) {
        (Some(other), Some(too)) if other == too => Some(other),
        (Some(other), None) if !both || near_point(*a, if other { *d } else { *c }) => Some(other),
        (None, Some(other)) if !both || near_point(*b, if other { *c } else { *d }) => Some(other),
        _ => None,
    }
}

/// The spline that is curve `j` of `lay`.
pub(super) fn spline_of(lay: &Layout, j: usize) -> Option<LinkGeom> {
    let LCurve::Spline(a, b, f, n, control, degree, periodic, nurbs) = lay.curves.get(j)? else { return None };
    let pts = std::iter::once(*a).chain(*f..f + n).chain([*b]).map(|i| lay.pts.get(i).copied()).collect::<Option<_>>()?;
    Some(LinkGeom::Spline { pts, control: *control, degree: *degree, periodic: *periodic, nurbs: nurbs.clone() })
}

impl Sketch {
    /// Say of every copy of a spline of another sketch that nothing tells which way its source runs:
    /// a release that may have left the copy when the source was reversed stored it.
    pub fn doubt_link_directions(&mut self) {
        let ids: Vec<String> = self.links.iter().map(|l| l.id.clone()).collect();
        ids.iter().for_each(|id| self.doubt_link_direction(id));
    }

    /// [`Sketch::doubt_link_directions`] of link `id` alone. A frozen copy of a source that was
    /// reversed since keeps its mark.
    pub fn doubt_link_direction(&mut self, id: &str) {
        let spline = |ci: &usize| self.curves.get(*ci).is_some_and(|c| matches!(c.kind, CurveKind::Spline { .. }));
        if !self.link_curves(id).iter().any(spline) {
            return;
        }
        if let Some(link) = self.links.iter_mut().find(|l| l.id == id)
            && matches!(link.source, LinkSource::SketchCurve { .. })
        {
            link.source_runs = link.source_runs.or(Some(SourceRuns::Unknown));
        }
    }

    /// The source of link `id` was reversed. The copy turns with it ([`Sketch::turn_link_curves`]),
    /// but for a frozen one, which keeps the way it runs until it is resumed.
    pub fn follow_reversed_source(&mut self, id: &str) {
        let Some(link) = self.links.iter_mut().find(|l| l.id == id) else { return };
        if link.frozen {
            link.source_runs = match link.source_runs {
                None => Some(SourceRuns::OtherWay),
                Some(SourceRuns::OtherWay) => None,
                Some(SourceRuns::Unknown) => Some(SourceRuns::Unknown),
            };
        } else if !self.turn_link_curves(id) {
            self.doubt_link_direction(id);
        }
    }

    /// The curves of the links `ids`, and their 3D curves, that will run the other way once their
    /// links are resumed: their source was reversed while they were frozen.
    pub fn reversed_while_frozen(&self, ids: &[String]) -> Vec<String> {
        let links = self.links.iter().filter(|l| ids.contains(&l.id) && l.source_runs == Some(SourceRuns::OtherWay));
        let entities = |l: &super::Link| {
            let curves = self.link_curves(&l.id).into_iter().filter_map(|c| self.curves.get(c)).map(|c| c.id.clone());
            curves.chain(self.link_wires(&l.id).into_iter().filter_map(|w| self.wires.get(w)).map(|w| w.id.clone())).collect::<Vec<_>>()
        };
        links.flat_map(entities).collect()
    }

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

    /// The share of its parameter, which runs through its pieces in equal shares, at which curve
    /// `ci` has the start it had before it was reversed: as [`Sketch::start_from_the_other_end`].
    pub fn start_parameter_from_the_other_end(&self, ci: usize) -> f64 {
        match self.curves.get(ci).map(|c| &c.kind) {
            Some(CurveKind::Spline { pts, control: true, periodic: true, degree, .. }) if !pts.is_empty() => {
                pts.len().saturating_sub(usize::from(*degree)) as f64 / pts.len() as f64
            }
            _ => 1.0,
        }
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
