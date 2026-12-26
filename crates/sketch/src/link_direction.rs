//! Which way a linked curve runs. A spline of another sketch has a start and an end, and what is
//! held on a projection of it is held by them: a line on its start, a share of its length, the side
//! an offset is on, the stretch that a piece cut from it is. So the copy that a sketch stores has to
//! run the way its source does, and before each reading of the source is taken,
//! [`Sketch::face_source`] turns the copy in place where the source runs the other way now:
//!
//! - The copy keeps which points of its source it was made from, in the order the source ran through
//!   them ([`MadeFrom`]). Reversing a spline keeps the ids of its points and turns their order round,
//!   and inserting or removing points keeps the ids of the others. So the ids that both readings have
//!   tell, wherever the source has moved to, however it was turned or mirrored, and whatever happened
//!   to the copy meanwhile (it was frozen, or pasted).
//! - Where they don't, the shape tells and then the places of the ends: for a copy that a release up
//!   to 0.74.0 stored with other points than its source has now, and for a source whose sketch was
//!   replaced by another one with the same ids ([`Sketch::replaced`]). Not for 3D curves: what is held
//!   on those goes by the ids alone ([`Sketch::turn_link_wires`]).
//! - For a curve picked in place of the old one (Repair Link) the places tell.

use std::collections::{BTreeMap, BTreeSet};

use cad_geom::sketch::{Way, which_way};
use cad_values::{Seg2, Vec2};
use serde::{Deserialize, Serialize};
use solidcraft_geom::prelude::*;

use super::rebuild::{match_points, spline_turn};
use super::{LCurve, Layout, LinkGeom, LinkKind, LinkSource, layout, near_point};
use crate::model::{ConstraintKind, Curve, CurveKind, Sketch};

/// The points of a spline by their ids, in the order it runs through them.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SourcePoints {
    pub points: Vec<String>,
    /// It ends where it starts.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub closed: bool,
    /// [`Sketch::replaced`] of its sketch: with another number the same ids are other points.
    #[serde(default, skip_serializing_if = "crate::model::is_zero")]
    pub replaced: u32,
}

/// What the copy that a link holds was made from ([`super::Link::made_from`]).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct MadeFrom {
    pub source: SourcePoints,
    /// Where the copy started and ended then. A release that doesn't know this record keeps it when
    /// it stores the copy again, from the source as that is by then: the copy is elsewhere if the
    /// source ran the other way, and the record says nothing any more.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ends: Option<[Vec2; 2]>,
}

impl SourcePoints {
    /// The points in the order the spline runs through them once it is reversed.
    pub fn reversed(&self) -> SourcePoints {
        SourcePoints { points: self.points.iter().rev().cloned().collect(), ..self.clone() }
    }

    /// Whether the spline with the points `now` runs the other way than when it had these. `None`
    /// where they don't tell.
    pub fn turned_to(&self, now: &SourcePoints) -> Option<bool> {
        if self.replaced != now.replaced {
            return None;
        }
        // A drawn 3D curve, which nothing reverses.
        if self.points.is_empty() && now.points.is_empty() {
            return Some(false);
        }
        // Each point of a closed one once.
        let ring = |points: &[String]| if points.len() > 1 && points.first() == points.last() { points.len() - 1 } else { points.len() };
        let (was, is) = (self.points.get(..ring(&self.points))?, now.points.get(..ring(&now.points))?);
        let places: BTreeMap<&str, usize> = is.iter().enumerate().map(|(i, id)| (id.as_str(), i)).collect();
        let place = |id: &String| places.get(id.as_str()).copied();
        let mut order: Vec<usize> = was.iter().filter_map(place).collect();
        if now.closed {
            // It can start at another of its points: from the first one that both have.
            let (first, rest) = order.split_first()?;
            order = rest.iter().map(|i| (i + is.len() - first) % is.len()).collect();
        } else if let (Some(a), Some(b)) = (was.first().and_then(place), was.last().and_then(place)) {
            return (a != b).then_some(a > b);
        }
        let pairs = order.iter().enumerate().flat_map(|(k, a)| order.iter().skip(k + 1).map(move |b| a < b));
        let (kept, turned) = pairs.fold((0_usize, 0_usize), |(kept, turned), forward| if forward { (kept + 1, turned) } else { (kept, turned + 1) });
        (kept != turned).then_some(turned > kept)
    }
}

/// The points that the source of a link has now ([`Sketch::source_now`]): not part of what a sketch
/// is, so two sketches compare equal whatever it is.
#[derive(Clone, Debug, Default)]
pub struct SourceNow(pub Option<SourcePoints>);

impl PartialEq for SourceNow {
    fn eq(&self, _: &SourceNow) -> bool {
        true
    }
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

/// Whether `new`, the reading of a link's curve that takes the place of `old`, runs the other way,
/// by its shape and place. `None` for a curve that has no start and end of its own (a circle, an arc,
/// an ellipse, a line), and for a curve `picked` in place of the old one where nothing tells.
///
/// For the same curve:
/// - An open one whose ends went the same way, and as far, runs as it did, also where that puts
///   one end where the other was.
/// - Then the shape tells: turned, mirrored and moved in any way, a curve still runs as it did.
/// - Where the shape fits both ways or neither, the places tell, as for a picked curve, and that is
///   a guess. Where they don't, it runs as it did.
///
/// By the places:
/// - A closed curve runs the other way where it turns the other way.
/// - The ends of an open one are each where they were, or at the same place in the box around the
///   whole curve ([`match_points`], by which releases up to 0.74.0 found what was joined to an end
///   when the number of points had changed). For the same curve both must agree, or one that didn't
///   move at all: a curve that only turned a quarter can bring one end to the other's side.
pub(crate) fn turned(old: &LinkGeom, new: &LinkGeom, picked: bool) -> Option<Turned> {
    let ((was, closed), (now, closes)) = (run(old)?, run(new)?);
    let as_before = Turned::default();
    let ends = |pts: &[Vec2]| Some([*pts.first()?, *pts.last()?]);
    let ([a, b], [c, d]) = (ends(&was)?, ends(&now)?);
    let open = !(closed || closes);
    if open && near_point(c - a, d - b) {
        return Some(as_before);
    }
    if !picked && closed == closes {
        match way_by_shape(old, new) {
            Some(Way::Same) => return Some(as_before),
            Some(Way::Other) => return Some(Turned { other_way: true, guess: false }),
            Some(Way::Either) | None => {}
        }
    }
    let by_place = if open {
        ends_changed_places(&was, &now, !picked)
    } else {
        turns_left(old).zip(turns_left(new)).filter(|_| closed && closes).map(|(was, now)| was != now)
    };
    match by_place {
        Some(other_way) => Some(Turned { other_way, guess: !picked && other_way }),
        None => (!picked).then_some(as_before),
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
    /// The points of curve or 3D curve `curve` as a link to it keeps them. `None` for a curve that is
    /// no spline, and where they aren't known. A 3D curve has the points of the spline it is a copy of.
    pub fn source_points(&self, curve: &str) -> Option<SourcePoints> {
        if let Some(ci) = self.curve_index(curve) {
            let CurveKind::Spline { pts, periodic, .. } = &self.curves.get(ci)?.kind else { return None };
            let points = pts.iter().map(|p| self.points.get(*p).map(|p| p.id.clone())).collect::<Option<_>>()?;
            return Some(SourcePoints { points, closed: *periodic || pts.first() == pts.last(), replaced: self.replaced });
        }
        match &self.wires.get(self.wire_index(curve)?)?.link {
            Some(link) => self.made_from(link).map(|made| made.source.clone()),
            None => Some(SourcePoints::default()),
        }
    }

    /// What the copy that link `id` holds was made from, where that is known: not where a release
    /// that doesn't know the record stored the copy again from a source that ran the other way.
    pub fn made_from(&self, id: &str) -> Option<&MadeFrom> {
        let made = self.link(id)?.made_from.as_ref()?;
        let there = match (made.ends, self.link_ends(id)) {
            (Some([a, b]), Some([c, d])) => near_point(a, c) && near_point(b, d),
            (was, now) => was.is_some() == now.is_some(),
        };
        there.then_some(made)
    }

    /// The copy that link `id` holds is of a spline with the points `source` ([`MadeFrom`]). The only
    /// place that writes the record: with the ends of the copy as they are now, so whoever has moved
    /// the copy ends here. Those are an update of the link, [`Sketch::turn_link_curves`],
    /// [`Sketch::move_link_points`] and [`Sketch::take_positions`].
    pub fn set_made_from(&mut self, id: &str, source: Option<SourcePoints>) {
        let ends = self.link_ends(id);
        if let Some(link) = self.links.iter_mut().find(|l| l.id == id) {
            link.made_from = source.map(|source| MadeFrom { source, ends });
        }
    }

    /// Move the points of link `id`, each to `to` of where it is. It is still a copy of the same points.
    pub fn move_link_points(&mut self, id: &str, to: impl Fn(Vec2) -> Vec2) {
        let made = self.made_from(id).map(|made| made.source.clone());
        for i in self.link_points(id) {
            if let Some(p) = self.points.get_mut(i) {
                p.pos = to(p.pos);
            }
        }
        self.set_made_from(id, made);
    }

    /// Take the positions of the points from `solved`, a solution of this sketch with the same points,
    /// and with those of a link's copy what it was made from.
    pub fn take_positions(&mut self, solved: &Sketch) {
        let made: Vec<(String, SourcePoints)> = self
            .links
            .iter()
            .filter(|l| l.made_from.is_some() || solved.link(&l.id).is_some_and(|l| l.made_from.is_some()))
            // The 3D curves of a link aren't taken, so one that has only those keeps what it says.
            .filter(|l| self.link_ends(&l.id).is_some())
            .filter_map(|l| Some((l.id.clone(), solved.made_from(&l.id).or_else(|| self.made_from(&l.id))?.source.clone())))
            .collect();
        for (p, q) in self.points.iter_mut().zip(&solved.points) {
            p.pos = q.pos;
        }
        for (id, source) in made {
            self.set_made_from(&id, Some(source));
        }
    }

    /// The links whose curves or 3D curves run the other way than in `before`, the same sketch before
    /// they were read again.
    pub fn links_turned_since(&self, before: &Sketch) -> BTreeSet<String> {
        let copies: Vec<String> = self.links.iter().filter(|l| l.made_from.is_some() && !l.frozen).map(|l| l.id.clone()).collect();
        if copies.is_empty() {
            return BTreeSet::new();
        }
        let link = |id: &String| match self.curve_index(id) {
            Some(ci) => self.curves.get(ci)?.link.clone(),
            None => self.wires.get(self.wire_index(id)?)?.link.clone(),
        };
        self.turned_since(before, &copies).iter().filter_map(link).collect()
    }

    /// Link `id` holds a copy of its source as that is now: keep what it was made from.
    pub(crate) fn keep_source_now(&mut self, id: &str) {
        let now = std::mem::take(&mut self.source_now).0;
        self.set_made_from(id, now);
    }

    /// Before link `id` takes the reading `geom` of its source, with the points
    /// [`Sketch::source_now`]: turn its curves where the source runs the other way now, so that start
    /// goes to start. `picked`: the source was picked in place of the old one. Whether they were
    /// turned on a guess.
    pub(super) fn face_source(&mut self, id: &str, geom: &[LinkGeom], picked: bool) -> bool {
        let made = self.made_from(id).filter(|_| !picked).zip(self.source_now.0.as_ref());
        let way = match made.map(|(made, now)| made.source.turned_to(now)) {
            Some(Some(other_way)) => Turned { other_way, guess: false },
            // A copy that nothing is known of was read start to start while its number of points
            // stayed, and by the places when it changed.
            unknown => {
                let of_sketch = self.link(id).is_some_and(|l| matches!(l.source, LinkSource::SketchCurve { .. }));
                let ask = of_sketch && (picked || unknown.is_some() || self.link_spline_changes(id, geom));
                let curves = self.link_curves(id);
                let ([ci], [new], true) = (curves.as_slice(), geom, ask) else { return false };
                let Some(way) = self.curve_link_geom(*ci).and_then(|old| turned(&old, new, picked)) else { return false };
                way
            }
        };
        way.other_way && self.turn_link_curves(id) && way.guess
    }

    /// For the one spline that link `id` holds, `cur`, and the one it is read as, `lay`: which inner
    /// point of the new one each inner point of the old one is, by the points of the source they are
    /// copies of. `None` where they aren't copies of its points one for one.
    pub(super) fn inner_points(&self, id: &str, cur: &[LCurve], lay: &Layout) -> Option<Vec<(usize, usize)>> {
        let (was, now) = (&self.made_from(id)?.source, self.source_now.0.as_ref()?);
        was.turned_to(now)?;
        let ([LCurve::Spline(_, _, f, n, ..)], [LCurve::Spline(_, _, g, m, ..)]) = (cur, lay.curves.as_slice()) else { return None };
        if (was.points.len(), now.points.len()) != (n + 2, m + 2) {
            return None;
        }
        let place = |id: &String| now.points.iter().skip(1).take(*m).position(|now| now == id);
        Some(was.points.iter().skip(1).take(*n).enumerate().filter_map(|(i, id)| Some((f + i, g + place(id)?))).collect())
    }

    /// Of the curves and 3D curves of the links `links`, those that run the other way than in
    /// `before`, the same sketch before they were read again (their ids).
    pub fn turned_since(&self, before: &Sketch, links: &[String]) -> Vec<String> {
        let turned = |id: &str| before.source_points(id).zip(self.source_points(id)).and_then(|(was, now)| was.turned_to(&now)) == Some(true);
        let of = |link: &Option<String>| link.as_ref().is_some_and(|link| links.contains(link));
        // The points of a 3D curve are its source's, which say nothing of another source.
        let same = |link: &Option<String>| link.as_deref().and_then(|l| Some(before.link(l)?.source == self.link(l)?.source)) == Some(true);
        let curves = self.curves.iter().filter(|c| of(&c.link)).map(|c| &c.id);
        let wires = self.wires.iter().filter(|w| of(&w.link) && same(&w.link)).map(|w| &w.id);
        curves.chain(wires).filter(|id| turned(id)).cloned().collect()
    }

    /// The points of link `id` in the order its curves run through them, each once, and whether they
    /// end where they start. `None` for a link that isn't splines, each starting where the last ended.
    fn link_run(&self, id: &str) -> Option<(Vec<usize>, bool)> {
        let mut along: Vec<usize> = Vec::new();
        for ci in self.link_curves(id) {
            let CurveKind::Spline { pts, handles, .. } = &self.curves.get(ci)?.kind else { return None };
            if !handles.is_empty() || !(along.is_empty() || along.last() == pts.first()) {
                return None;
            }
            along.pop();
            along.extend(pts);
        }
        // A closed one is read from the same start both ways.
        let closed = along.len() > 1 && along.first() == along.last();
        if closed {
            along.pop();
        }
        (along.len() > 1).then_some((along, closed))
    }

    /// Where the first and the last point of link `id` are ([`MadeFrom::ends`]).
    fn link_ends(&self, id: &str) -> Option<[Vec2; 2]> {
        let (along, _) = self.link_run(id)?;
        Some([self.point(*along.first()?)?, self.point(*along.last()?)?])
    }

    /// The curve of another sketch that link `id` follows was reversed
    /// ([`Sketch::reverse_spline`]): the link's curves stay where they are and run the other way, in
    /// the order and with the points in the order that the next reading has them. Each keeps its id,
    /// and so does each point, so what is held on them stays in place: a line on the point that was
    /// the start is on the end now, a share of the length is the rest from the other end, an offset
    /// is on the side it was, and a piece cut from one is the same stretch of it. False, and nothing
    /// changed, for a link that isn't splines laid out as one curve reads.
    pub fn turn_link_curves(&mut self, id: &str) -> bool {
        let curves = self.link_curves(id);
        let Some((along, closed)) = self.link_run(id) else { return false };
        if along != self.link_points(id) {
            return false;
        }
        let made = self.made_from(id).map(|made| made.source.reversed());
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
        self.set_made_from(id, made);
        let curves: BTreeSet<usize> = curves.into_iter().collect();
        self.follow_turned_curves(&turned, &curves);
        self.turn_cut_spans(&self.starts_from_the_other_end(&curves));
        true
    }

    /// The curve that the 3D curves of link `id` are read from was reversed: they stay where they are
    /// and run the other way, and the next reading has them in the other order (the pieces of one that
    /// a hole cuts). Each keeps its id, and what is held on an end of one stays there: 3D constraints
    /// (`WireConstraintKind::follow_turned_wires`) and blends.
    ///
    /// Both the stored copy and the one a reading replaces ([`Sketch::set_link_wires`]) are turned
    /// here, so that they hold the same. The points and exact curves of each still run as before
    /// after this: the caller turns or replaces them. What the link was made from is reversed here
    /// if it has no curves in the plane, else by [`Sketch::turn_link_curves`].
    pub fn turn_link_wires(&mut self, id: &str) {
        let slots = self.link_wires(id);
        for (a, b) in slots.iter().zip(slots.iter().rev()).filter(|(a, b)| a < b) {
            self.wires.swap(*a, *b);
        }
        let turned: BTreeSet<String> = slots.iter().filter_map(|w| self.wires.get(*w)).filter(|w| w.pts.len() > 1).map(|w| w.id.clone()).collect();
        for k in &mut self.wire_constraints {
            k.kind.follow_turned_wires(&turned);
        }
        for blend in self.wires.iter_mut().filter_map(|w| w.blend.as_mut()) {
            for (wire, end) in [(&blend.a, &mut blend.a_end), (&blend.b, &mut blend.b_end)] {
                if turned.contains(wire) {
                    *end = end.other();
                }
            }
        }
        if self.link_curves(id).is_empty() {
            let made = self.made_from(id).map(|made| made.source.reversed());
            self.set_made_from(id, made);
        }
    }

    /// Whether the source of link `id`, with the points [`Sketch::source_now`], runs the other way
    /// than the copy was made from. False where the points don't tell.
    pub(crate) fn source_turned(&self, id: &str) -> bool {
        self.made_from(id).zip(self.source_now.0.as_ref()).and_then(|(made, now)| made.source.turned_to(now)) == Some(true)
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
