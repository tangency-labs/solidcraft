//! Straight slots that change: their round ends get lead-ins, lose them or get other ones, about the
//! same centres and at the same width.
//!
//! A slot is known by where its curves lie, not by what holds them, so one drawn by hand or made by
//! Mirror, which only its symmetry holds, is a slot too.

use std::collections::{BTreeMap, BTreeSet};

use cad_geom::circle_lead_in::{CircleLeadIn, SlotRoom};
use cad_geom::sketch::line_direction;
use cad_values::Vec2;
use solidcraft_geom::prelude::*;

use crate::{ConstraintKind, CurveKind, RoundRefusal, RoundShape, Sketch};

/// Where a round end of a slot meets one of its sides.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Joint {
    /// The side.
    side: usize,
    /// The side's end point here.
    at: usize,
    /// The lead-in between the side and the arc.
    lead: Option<usize>,
}

/// A round end of a slot.
#[derive(Clone, Copy, Debug, PartialEq)]
struct SlotEnd {
    arc: usize,
    centre: usize,
    /// At the arc's start and at its end.
    joints: [Joint; 2],
    /// The point that is kept at the middle of the arc, as Overall Slot draws one at both.
    outer: Option<usize>,
}

/// The curves of a straight slot, by their places among the sketch's: two sides and two arcs of one
/// size bulging away from each other, each arc tangent to both sides or joined to them by lead-ins.
#[derive(Clone, Debug, PartialEq)]
pub struct StraightSlot {
    ends: [SlotEnd; 2],
    centre_line: Option<usize>,
    shape: RoundShape,
    /// Half its width.
    half: f64,
}

impl StraightSlot {
    /// What its round ends are: arcs tangent to its sides, or arcs with lead-ins.
    pub fn shape(&self) -> RoundShape {
        self.shape
    }

    /// Its two sides and its two arcs.
    pub fn outline(&self) -> [usize; 4] {
        let [first, last] = self.ends;
        let [from, to] = first.joints;
        [from.side, first.arc, to.side, last.arc]
    }

    /// Its lead-ins, each with the side it leaves and the arc it runs into.
    pub fn lead_ins(&self) -> impl Iterator<Item = (usize, usize, usize)> + '_ {
        self.ends.iter().flat_map(|end| end.joints.iter().filter_map(|joint| Some((joint.lead?, joint.side, end.arc))))
    }

    /// The line from the centre of the one arc to that of the other, or from the outer end of the one
    /// to that of the other, where the sketch has one.
    pub fn centre_line(&self) -> Option<usize> {
        self.centre_line
    }

    /// All of its curves.
    fn curves(&self) -> impl Iterator<Item = usize> + '_ {
        self.outline().into_iter().chain(self.lead_ins().map(|(lead, ..)| lead)).chain(self.centre_line)
    }

    fn joints(&self) -> impl Iterator<Item = (&SlotEnd, &Joint)> {
        self.ends.iter().flat_map(|end| end.joints.iter().map(move |joint| (end, joint)))
    }
}

/// Where a round end about `centre` meets the sides, `out` leading from there along the slot to as
/// far as a side is from the middle: anticlockwise round the end, where the first side ends, where
/// the arc starts, where it ends and where the other side starts.
fn end_points(lead_in: Option<&CircleLeadIn>, centre: Vec2, out: Vec2) -> [Vec2; 4] {
    lead_in.map_or_else(
        || {
            let across = out.perp();
            [centre - across, centre - across, centre + across, centre + across]
        },
        |lead_in| lead_in.slot_end(centre, out),
    )
}

/// The lead-in a round end of `shape` has; `None` for an arc.
fn lead_in_of(shape: RoundShape) -> Result<Option<CircleLeadIn>, RoundRefusal> {
    match shape {
        RoundShape::Arc => Ok(None),
        RoundShape::LeadIn { reach } => CircleLeadIn::new(reach).map(Some).ok_or(RoundRefusal::NoCorner),
    }
}

impl Sketch {
    /// The straight slots drawn in the sketch.
    pub fn straight_slots(&self) -> Vec<StraightSlot> {
        // Where a side can meet an arc: at the arc's end, or where a lead-in into that end starts.
        let mut into: BTreeMap<usize, Vec<(usize, usize)>> = BTreeMap::new();
        for (i, c) in self.curves.iter().enumerate() {
            if let Some([start, end]) = c.kind.circle_lead_in().map(|l| l.ends()) {
                into.entry(end).or_default().push((i, start));
            }
        }
        let mut meets: BTreeMap<usize, Vec<(usize, usize, Option<usize>)>> = BTreeMap::new();
        for (i, c) in self.curves.iter().enumerate() {
            let CurveKind::Arc { a, b, .. } = c.kind else { continue };
            for (which, end) in [a, b].into_iter().enumerate() {
                match into.get(&end) {
                    Some(leads) => leads.iter().for_each(|&(lead, start)| meets.entry(start).or_default().push((i, which, Some(lead)))),
                    None => meets.entry(end).or_default().push((i, which, None)),
                }
            }
        }
        let mut lines: BTreeMap<(usize, usize), Vec<(usize, [Meet; 2])>> = BTreeMap::new();
        let mut across: BTreeMap<(usize, usize), usize> = BTreeMap::new();
        for (i, c) in self.curves.iter().enumerate() {
            let CurveKind::Line { a, b } = c.kind else { continue };
            across.entry((a.min(b), a.max(b))).or_insert(i);
            let on = |p: usize| meets.get(&p).into_iter().flatten().map(move |&(arc, which, lead)| (arc, Meet { which, at: p, lead }));
            for (first, x) in on(a) {
                for (second, y) in on(b) {
                    match first.cmp(&second) {
                        std::cmp::Ordering::Less => lines.entry((first, second)).or_default().push((i, [x, y])),
                        std::cmp::Ordering::Greater => lines.entry((second, first)).or_default().push((i, [y, x])),
                        std::cmp::Ordering::Equal => {}
                    }
                }
            }
        }
        let outer_ends = self.constraints.iter().filter(|k| !k.driven).filter_map(|k| match k.kind {
            ConstraintKind::Midpoint { p, l } if self.arc_ends(l).is_some() => Some((l, p)),
            _ => None,
        });
        let outer_ends = outer_ends.collect();
        lines.into_iter().filter_map(|((first, second), sides)| self.slot_between([first, second], &sides, &across, &outer_ends)).collect()
    }

    /// The slot whose round ends are `arcs`, where the lines `sides` run between them, each with how
    /// it meets the one and the other; `across`: the lines by their end points; `outer_ends`: the
    /// point kept at the middle of an arc, by the arc.
    fn slot_between(
        &self,
        arcs: [usize; 2],
        sides: &[(usize, [Meet; 2])],
        across: &BTreeMap<(usize, usize), usize>,
        outer_ends: &BTreeMap<usize, usize>,
    ) -> Option<StraightSlot> {
        let [one, other] = sides else { return None };
        let end = |k: usize| {
            let arc = *arcs.get(k)?;
            let CurveKind::Arc { c, .. } = self.curves.get(arc)?.kind else { return None };
            let joint = |which: usize| {
                [one, other].into_iter().find_map(|(side, meets)| {
                    let meet = meets.get(k).filter(|meet| meet.which == which)?;
                    Some(Joint { side: *side, at: meet.at, lead: meet.lead })
                })
            };
            let outer = outer_ends.get(&arc).copied();
            Some(SlotEnd { arc, centre: c, joints: [joint(0)?, joint(1)?], outer })
        };
        let ends = [end(0)?, end(1)?];
        let mut shapes = ends.iter().flat_map(|e| e.joints).map(|j| match j.lead {
            None => Some(None),
            Some(lead) => self.curves.get(lead)?.kind.circle_lead_in().map(|l| Some(l.shape)),
        });
        let lead_in = shapes.next()??;
        let same = |other: Option<CircleLeadIn>| match (lead_in, other) {
            (None, None) => true,
            (Some(l), Some(other)) => (l.reach() - other.reach()).abs() <= 1e-9,
            _ => false,
        };
        if !shapes.all(|other| other.is_some_and(same)) {
            return None;
        }
        let centres = [self.point(ends[0].centre)?, self.point(ends[1].centre)?];
        let radius = centres[0].dist(self.point(self.arc_ends(ends[0].arc)?[0])?);
        let half = radius / lead_in.map_or(1.0, |l| l.radius());
        // Both ends have to lie where a slot's do.
        let near = |p: usize, at: Vec2| self.point(p).is_some_and(|p| p.dist(at) <= crate::ENDPOINT_JOIN_TOL);
        for (end, [c, from]) in ends.iter().zip([centres, [centres[1], centres[0]]]) {
            let [first, start, stop, last] = end_points(lead_in.as_ref(), c, line_direction(from, c)? * half);
            let ([a, b], [j, k]) = (self.arc_ends(end.arc)?, end.joints);
            if !(near(j.at, first) && near(a, start) && near(b, stop) && near(k.at, last)) {
                return None;
            }
        }
        let line = |p: usize, q: usize| across.get(&(p.min(q), p.max(q))).copied();
        let [first, last] = ends;
        let centre_line = line(first.centre, last.centre).or_else(|| line(first.outer?, last.outer?));
        let shape = lead_in.map_or(RoundShape::Arc, |l| RoundShape::LeadIn { reach: l.reach() });
        Some(StraightSlot { ends, centre_line, shape, half })
    }

    fn arc_ends(&self, arc: usize) -> Option<[usize; 2]> {
        match self.curves.get(arc)?.kind {
            CurveKind::Arc { a, b, .. } => Some([a, b]),
            _ => None,
        }
    }

    /// The straight slot `curve` is part of: one of its sides, arcs or lead-ins, or its centre line.
    pub fn slot_of(&self, curve: usize) -> Option<StraightSlot> {
        self.straight_slots().into_iter().find(|slot| slot.curves().any(|c| c == curve))
    }

    /// Gives the round ends of the straight slot `curve` is part of another shape. The slot keeps its
    /// place, its width and its curves, and what dimensions it has keep their values: one on a round
    /// end's size, which was the slot's, is on its width from then on, and one on its overall length
    /// moves the centres, as the arcs are of another size. So do points kept at its outer ends, which
    /// stay where they are. Slots that symmetry ties its outline to change with it. The answer is the
    /// ids of the constraints that went with points only the old shape had.
    ///
    /// Other constraints are not looked at: solve the sketch afterwards.
    ///
    /// # Errors
    /// Why not, the sketch left as it was. [`RoundRefusal::NoRoom`] is about how far apart the
    /// centres of the round ends are.
    pub fn set_slot_shape(&mut self, curve: usize, shape: RoundShape) -> Result<Vec<String>, RoundRefusal> {
        let slot = self.slot_of(curve).ok_or(RoundRefusal::NoCorner)?;
        if slot.shape == shape {
            return Ok(Vec::new());
        }
        let mut next = self.clone();
        let released = next.reshape_slots(&next.symmetric_slots(slot), shape)?;
        *self = next;
        Ok(released)
    }

    /// `slot` and the slots that a symmetry ties to it by a point of their outlines other than the
    /// centres, which stay where they are, and so on from those.
    fn symmetric_slots(&self, slot: StraightSlot) -> Vec<StraightSlot> {
        let ties: Vec<(usize, usize)> =
            self.constraints.iter().filter_map(|c| if let ConstraintKind::Symmetric { p, q, .. } = c.kind { Some((p, q)) } else { None }).collect();
        let mut group = vec![slot];
        if ties.is_empty() {
            return group;
        }
        let moving = |slot: &StraightSlot| -> BTreeSet<usize> {
            let curves = slot.ends.iter().map(|end| end.arc).chain(slot.lead_ins().map(|(lead, ..)| lead));
            let mut points: BTreeSet<usize> = curves.filter_map(|c| self.curves.get(c)).flat_map(|c| c.kind.point_ids()).collect();
            points.extend(slot.joints().map(|(_, joint)| joint.at));
            points.retain(|p| slot.ends.iter().all(|end| end.centre != *p));
            points
        };
        let mut others: Vec<(StraightSlot, BTreeSet<usize>)> = self
            .straight_slots()
            .into_iter()
            .filter(|other| group.iter().all(|slot| slot.ends != other.ends))
            .map(|s| (moving(&s), s))
            .map(|(m, s)| (s, m))
            .collect();
        let mut next = 0;
        while let Some(mine) = group.get(next).map(moving) {
            next += 1;
            let tied: BTreeSet<usize> =
                ties.iter().flat_map(|&(p, q)| [(p, q), (q, p)]).filter_map(|(p, q)| mine.contains(&p).then_some(q)).collect();
            let (with, rest) = others.into_iter().partition(|(_, points)| !points.is_disjoint(&tied));
            others = rest;
            let with: Vec<(StraightSlot, BTreeSet<usize>)> = with;
            group.extend(with.into_iter().map(|(slot, _)| slot));
        }
        group
    }

    /// Gives all of `slots` the shape `shape`. A refusal may leave it half done.
    fn reshape_slots(&mut self, slots: &[StraightSlot], shape: RoundShape) -> Result<Vec<String>, RoundRefusal> {
        let lead_in = lead_in_of(shape)?;
        let locked = self.locked_points();
        // Whether each joint had what holds it: its side's tangency.
        let mut joints = Vec::new();
        let (mut gone, mut gone_points) = (BTreeMap::new(), BTreeSet::new());
        let changing: Vec<&StraightSlot> = slots.iter().filter(|slot| slot.shape != shape).collect();
        let mut kept = Vec::new();
        for slot in &changing {
            self.slot_is_free(slot)?;
            kept.push(self.keep_overall_length(slot, slot.half * lead_in.as_ref().map_or(1.0, CircleLeadIn::radius), &locked)?);
        }
        self.move_mirrored_centres(&changing, kept, &locked)?;
        for slot in changing {
            if let (Some(lead_in), [from, to]) = (&lead_in, slot.ends.map(|end| self.point(end.centre))) {
                let centres = from.zip(to).ok_or(RoundRefusal::NoCorner)?;
                let SlotRoom { apart, needs } = lead_in.slot_room(centres.into(), slot.half);
                if apart <= needs + crate::ENDPOINT_JOIN_TOL {
                    return Err(RoundRefusal::NoRoom { needs, room: apart });
                }
            }
            if lead_in.is_some() && slot.shape == RoundShape::Arc {
                self.measure_slot_itself(slot);
            }
            let [first, last] = slot.ends.map(|end| end.centre);
            for (end, from) in slot.ends.iter().zip([last, first]) {
                let at = |sk: &Sketch, p: usize| sk.point(p).ok_or(RoundRefusal::NoCorner);
                let (c, from) = (at(self, end.centre)?, at(self, from)?);
                let out = line_direction(from, c).ok_or(RoundRefusal::NoCorner)? * slot.half;
                let [p, q, s, t] = end_points(lead_in.as_ref(), c, out);
                let ends = self.arc_ends(end.arc).ok_or(RoundRefusal::NoCorner)?;
                let [from, to] = end.joints;
                let place = |sk: &mut Sketch, i: usize, to: Vec2| {
                    let point = sk.points.get_mut(i).ok_or(RoundRefusal::NoCorner)?;
                    if locked.get(i) != Some(&false) || point.exprs.is_some() {
                        return Err(RoundRefusal::Held(point.id.clone()));
                    }
                    point.pos = to;
                    Ok(())
                };
                place(self, from.at, p)?;
                place(self, to.at, t)?;
                let arc_ends = match (&lead_in, from.lead.is_some()) {
                    // The arc runs from side to side again.
                    (None, _) => {
                        gone_points.extend(ends);
                        [from.at, to.at]
                    }
                    (Some(_), true) => {
                        place(self, ends[0], q)?;
                        place(self, ends[1], s)?;
                        ends
                    }
                    (Some(_), false) => [self.add_point(q, None)?, self.add_point(s, None)?],
                };
                let like = self.curves.get_mut(end.arc).ok_or(RoundRefusal::NoCorner)?;
                like.kind = CurveKind::Arc { c: end.centre, a: arc_ends[0], b: arc_ends[1] };
                let (construction, centerline) = (like.construction, like.centerline);
                for (joint, (on, left)) in end.joints.iter().zip(arc_ends.into_iter().zip([true, false])) {
                    let beside = |lead: Option<usize>| lead.unwrap_or(end.arc);
                    let lead = match (&lead_in, joint.lead) {
                        (Some(lead_in), Some(lead)) => {
                            self.set_circle_lead_in(lead, left, lead_in)?;
                            Some(lead)
                        }
                        (Some(lead_in), None) => {
                            let lead = self.add_circle_lead_in(joint.at, on, left, lead_in)?;
                            if let Some(curve) = self.curves.get_mut(lead) {
                                (curve.construction, curve.centerline) = (construction, centerline);
                            }
                            Some(lead)
                        }
                        (None, Some(lead)) => {
                            gone.insert(lead, end.arc);
                            gone_points.extend(self.curves.get(lead).and_then(|c| c.kind.circle_lead_in()).iter().flat_map(|l| l.inner()));
                            None
                        }
                        (None, None) => None,
                    };
                    let (was, now) = (beside(joint.lead), beside(lead));
                    let mut held = false;
                    for k in &mut self.constraints {
                        if let ConstraintKind::Tangent { a, b } = k.kind
                            && ((a, b) == (joint.side, was) || (b, a) == (joint.side, was))
                        {
                            k.kind = ConstraintKind::Tangent { a: joint.side, b: now };
                            held |= !k.driven;
                        }
                    }
                    let new = lead.filter(|_| joint.lead.is_none());
                    if held && let Some(lead) = new {
                        self.add_constraint(ConstraintKind::Smooth { a: lead, b: end.arc }, None)?;
                    }
                    joints.push(Reshaped { side: joint.side, at: joint.at, on, arc: end.arc, lead, new: new.is_some(), held });
                }
            }
        }
        self.hold_joints(joints)?;
        self.drop_lead_ins(&gone, &gone_points)
    }

    /// Moves the centres of `slot`'s round ends to where they are for the overall length that a driving
    /// dimension gives it, once the arcs about them have `radius`: both as far, or the one that is free.
    /// Without one, the centre of an end with a point at the middle of its arc moves so that this point
    /// stays, unless the centre is the one that is held; then the point moves. The answer is whether
    /// the slot has either.
    fn keep_overall_length(&mut self, slot: &StraightSlot, radius: f64, locked: &[bool]) -> Result<bool, RoundRefusal> {
        let arcs = slot.ends.map(|end| end.arc);
        let overall = self.constraints.iter().filter(|k| !k.driven).find_map(|k| match k.kind {
            ConstraintKind::SlotOverallLength { a, b, value } if arcs == [a, b] || arcs == [b, a] => Some((k.id.clone(), value - 2.0 * radius)),
            _ => None,
        });
        if overall.is_none() && slot.ends.iter().all(|end| end.outer.is_none()) {
            return Ok(false);
        }
        let centres = slot.ends.map(|end| end.centre);
        let [Some(from), Some(to)] = centres.map(|c| self.point(c)) else { return Err(RoundRefusal::NoCorner) };
        let along = line_direction(from, to).ok_or(RoundRefusal::NoCorner)?;
        let is_free = |p: usize| locked.get(p) == Some(&false) && self.points.get(p).is_some_and(|p| p.exprs.is_none());
        let free = centres.map(is_free);
        // How far out each centre moves.
        let by = if let Some((id, apart)) = overall {
            let more = apart - from.dist(to);
            if apart <= crate::ENDPOINT_JOIN_TOL {
                return Err(RoundRefusal::Constraint(id));
            }
            match free {
                [true, true] => [0.5 * more, 0.5 * more],
                [true, false] => [more, 0.0],
                [false, true] => [0.0, more],
                [false, false] => return Err(RoundRefusal::Constraint(id)),
            }
        } else {
            let was = lead_in_of(slot.shape)?.map_or(1.0, |l| l.radius()) * slot.half;
            let [first, last] = slot.ends.map(|end| end.outer.is_some());
            [(first && free[0], was - radius), (last && free[1], was - radius)].map(|(moves, by)| if moves { by } else { 0.0 })
        };
        for ((end, at), (by, out)) in slot.ends.iter().zip([from, to]).zip([(by[0], along * -1.0), (by[1], along)]) {
            let centre = at + out * by;
            let mut place = |p: usize, to: Vec2| {
                let point = self.points.get_mut(p).ok_or(RoundRefusal::NoCorner)?;
                if point.pos.dist(to) > crate::ENDPOINT_JOIN_TOL {
                    if locked.get(p) != Some(&false) || point.exprs.is_some() {
                        return Err(RoundRefusal::Held(point.id.clone()));
                    }
                    point.pos = to;
                }
                Ok(())
            };
            place(end.centre, centre)?;
            if let Some(outer) = end.outer {
                place(outer, centre + out * radius)?;
            }
        }
        Ok(true)
    }

    /// Moves the centres of the slots whose length nothing of their own keeps with those of the slots
    /// they mirror, whose length something does. `kept`: which of `slots` have something that does.
    fn move_mirrored_centres(&mut self, slots: &[&StraightSlot], mut kept: Vec<bool>, locked: &[bool]) -> Result<(), RoundRefusal> {
        let centres: Vec<[usize; 2]> = slots.iter().map(|slot| slot.ends.map(|end| end.centre)).collect();
        let of = |p: usize| centres.iter().position(|ends| ends.contains(&p));
        let ties: Vec<(usize, usize, usize)> = self
            .constraints
            .iter()
            .filter_map(|k| if let ConstraintKind::Symmetric { p, q, l } = k.kind { Some([(p, q, l), (q, p, l)]) } else { None })
            .flatten()
            .collect();
        loop {
            let is = |p: usize, wanted: bool| of(p).filter(|&slot| kept.get(slot) == Some(&wanted));
            let Some((from, to)) = ties.iter().find_map(|&(p, q, _)| is(p, true).zip(is(q, false))) else { return Ok(()) };
            for &(p, q, l) in ties.iter().filter(|&&(p, q, _)| of(p) == Some(from) && of(q) == Some(to)) {
                let image = self.point(p).and_then(|p| self.mirrored_in(p, l)).ok_or(RoundRefusal::NoCorner)?;
                if let Some(point) = self.points.get_mut(q).filter(|point| locked.get(q) == Some(&false) && point.exprs.is_none()) {
                    point.pos = image;
                }
            }
            if let Some(done) = kept.get_mut(to) {
                *done = true;
            }
        }
    }

    /// Whether `slot` can change on its own: none of its curves is one a pattern or an offset copies.
    fn slot_is_free(&self, slot: &StraightSlot) -> Result<(), RoundRefusal> {
        let copied = |id: &str| {
            self.patterns.iter().any(|p| p.contains(id))
                || self.offsets.iter().any(|o| o.sources.iter().any(|(s, _)| s == id) || o.owns_output(id))
                || self.freeform_offsets.iter().any(|o| o.source == id || o.output == id)
                || self.freeform_chain_offsets.iter().any(|o| o.sources.iter().any(|(s, _)| s == id) || o.outputs.iter().any(|out| out == id))
        };
        match slot.curves().filter_map(|c| self.curves.get(c)).find(|c| copied(&c.id)) {
            Some(curve) => Err(RoundRefusal::Copied(curve.id.clone())),
            None => Ok(()),
        }
    }

    /// Dimensions of a slot with plain ends that lead-ins would change what they measure of it: the
    /// size of a round end, which is the slot's width or half of it, is measured from its sides, and
    /// the length of a side, which is how far apart the centres are, between those.
    fn measure_slot_itself(&mut self, slot: &StraightSlot) {
        let [first, last] = slot.ends;
        let [one, other] = first.joints;
        let centres = [first.centre, last.centre];
        let sides = [one.side, other.side];
        // The ends of a side, at the first round end and at the last.
        let runs = first.joints.map(|j| [Some(j.at), last.joints.iter().find(|k| k.side == j.side).map(|k| k.at)]);
        let centres_for = |p: usize, q: usize| {
            let [c, d] = centres;
            runs.iter().find_map(|&run| if run == [Some(p), Some(q)] { Some((c, d)) } else { (run == [Some(q), Some(p)]).then_some((d, c)) })
        };
        for k in &mut self.constraints {
            use ConstraintKind::{Diameter, Distance, DistanceX, DistanceY, Length, PointLineDistance, Radius};
            let round = |c: usize| [first, last].into_iter().find(|end| end.arc == c);
            let now = match k.kind {
                Radius { c, value } => round(c).map(|end| PointLineDistance { p: end.centre, l: one.side, value }),
                Diameter { c, value } => round(c).map(|_| PointLineDistance { p: one.at, l: other.side, value }),
                Length { l, value } if sides.contains(&l) => Some(Distance { p: centres[0], q: centres[1], value }),
                Distance { p, q, value } => centres_for(p, q).map(|(p, q)| Distance { p, q, value }),
                DistanceX { p, q, value } => centres_for(p, q).map(|(p, q)| DistanceX { p, q, value }),
                DistanceY { p, q, value } => centres_for(p, q).map(|(p, q)| DistanceY { p, q, value }),
                _ => None,
            };
            if let Some(now) = now {
                // A radius's text is placed about the arc, a distance's about its line.
                if matches!(k.kind, Radius { .. } | Diameter { .. }) {
                    k.text = None;
                }
                k.kind = now;
            }
        }
    }

    /// Hold the round ends that nothing holds to their sides: one whose side ends where the mirror
    /// image of another's does is its mirror image from there on, and any other is tangent to its
    /// side, as those the slot tools draw are.
    fn hold_joints(&mut self, mut joints: Vec<Reshaped>) -> Result<(), RoundRefusal> {
        let ties: Vec<(usize, usize, usize)> =
            self.constraints.iter().filter_map(|c| if let ConstraintKind::Symmetric { p, q, l } = c.kind { Some((p, q, l)) } else { None }).collect();
        loop {
            // The image of a joint that is held.
            let image = joints.iter().enumerate().filter(|(_, j)| !j.held).find_map(|(i, joint)| {
                ties.iter().find_map(|&(p, q, l)| {
                    let other = if p == joint.at { q } else { (q == joint.at).then_some(p)? };
                    joints.iter().find(|j| j.held && j.at == other).map(|source| (i, source.on, l))
                })
            });
            if let Some((i, source, l)) = image {
                let Some(joint) = joints.get_mut(i) else { return Ok(()) };
                joint.held = true;
                if joint.new {
                    self.add_constraint(ConstraintKind::Symmetric { p: source, q: joint.on, l }, None)?;
                }
                continue;
            }
            let Some(joint) = joints.iter_mut().find(|j| !j.held) else { return Ok(()) };
            joint.held = true;
            self.add_constraint(ConstraintKind::Tangent { a: joint.side, b: joint.lead.unwrap_or(joint.arc) }, None)?;
            if let Some(lead) = joint.lead {
                self.add_constraint(ConstraintKind::Smooth { a: lead, b: joint.arc }, None)?;
            }
        }
    }

    /// Removes the lead-ins `leads`, each given with the arc it ran into, and the points `points` only
    /// they had, with what held them to those arcs: the ids of the other constraints that went, the
    /// symmetries of those points.
    fn drop_lead_ins(&mut self, leads: &BTreeMap<usize, usize>, points: &BTreeSet<usize>) -> Result<Vec<String>, RoundRefusal> {
        let mut released = Vec::new();
        for (i, curve) in self.curves.iter().enumerate() {
            if !leads.contains_key(&i)
                && let Some(p) = points.iter().find(|&&p| curve.kind.uses(p)).and_then(|&p| self.points.get(p))
            {
                return Err(RoundRefusal::Shared(p.id.clone()));
            }
        }
        for k in &self.constraints {
            let (on, of) = k.kind.indices();
            if !on.iter().any(|p| points.contains(p)) && !of.iter().any(|c| leads.contains_key(c)) {
                continue;
            }
            match k.kind {
                ConstraintKind::Smooth { a, b } if leads.get(&a) == Some(&b) || leads.get(&b) == Some(&a) => {}
                ConstraintKind::Symmetric { p, q, .. } if points.contains(&p) && points.contains(&q) => {}
                ConstraintKind::Symmetric { .. } => released.push(k.id.clone()),
                _ => return Err(RoundRefusal::Constraint(k.id.clone())),
            }
        }
        if !leads.is_empty() {
            self.remove_curves(&leads.keys().copied().collect::<Vec<_>>());
        }
        Ok(released)
    }
}

/// How a line meets an arc or the lead-in into it: at the arc's start (0) or its end (1).
#[derive(Clone, Copy, Debug)]
struct Meet {
    which: usize,
    at: usize,
    lead: Option<usize>,
}

/// A joint of a slot that has changed.
struct Reshaped {
    side: usize,
    /// The side's end.
    at: usize,
    /// The arc's end.
    on: usize,
    arc: usize,
    lead: Option<usize>,
    /// Whether the lead-in was not there before.
    new: bool,
    /// Whether anything holds the round end to the side.
    held: bool,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::solve;
    use cad_geom::lead_in::reach_of;

    const HALF: f64 = 5.0;

    /// A slot with plain ends from the origin to (`length`, 0), as the slot tools draw it but for its
    /// centre line: its sides and its arcs, the first of those at the far end.
    fn plain(length: f64) -> (Sketch, [usize; 2], [usize; 2]) {
        let mut sk = Sketch::new();
        let v = Vec2::new;
        let corners = [v(0.0, -HALF), v(length, -HALF), v(length, HALF), v(0.0, HALF)];
        let [p0, p1, p2, p3] = corners.map(|p| sk.add_point(p, None).unwrap());
        let below = sk.add_line_pts(p0, p1, None).unwrap();
        let far = sk.add_arc(v(length, 0.0), corners[1], corners[2], [None, Some(p1), Some(p2)], None).unwrap();
        let above = sk.add_line_pts(p2, p3, None).unwrap();
        let near = sk.add_arc(Vec2::ZERO, corners[3], corners[0], [None, Some(p3), Some(p0)], None).unwrap();
        for (a, b) in [(below, far), (above, far), (below, near), (above, near)] {
            sk.add_constraint(ConstraintKind::Tangent { a, b }, None).unwrap();
        }
        sk.add_constraint(ConstraintKind::Equal { a: near, b: far }, None).unwrap();
        (sk, [below, above], [far, near])
    }

    fn centres(sk: &Sketch, slot: &StraightSlot) -> [Vec2; 2] {
        slot.ends.map(|end| sk.point(end.centre).unwrap())
    }

    fn lead_in(length: f64) -> RoundShape {
        RoundShape::LeadIn { reach: reach_of(length) }
    }

    fn check(sk: &Sketch, curve: usize, shape: RoundShape, half: f64, what: &str) -> StraightSlot {
        let slot = sk.slot_of(curve).unwrap_or_else(|| panic!("{what}: still a slot"));
        match (slot.shape, shape) {
            (RoundShape::LeadIn { reach }, RoundShape::LeadIn { reach: asked }) => assert!((reach - asked).abs() < 1e-9, "{what}"),
            (now, asked) => assert_eq!(now, asked, "{what}"),
        }
        assert!((slot.half - half).abs() < 1e-7, "{what}: {} is half its width, not {half}", slot.half);
        slot
    }

    /// A slot goes from plain ends to lead-ins, to shorter and longer ones, and back: about the same
    /// centres, at the same width, the same curves, with the freedom it had and nothing over.
    #[test]
    fn a_placed_slot_changes_its_ends_where_it_is() {
        let (mut sk, sides, arcs) = plain(40.0);
        let free = solve(&mut sk).dof;
        assert_eq!(free, 5);
        let ids = [sides[0], sides[1], arcs[0], arcs[1]].map(|c| sk.curves[c].id.clone());
        let counts = (sk.points.len(), sk.curves.len(), sk.constraints.len());
        let at = centres(&sk, &sk.slot_of(sides[0]).unwrap());
        for shape in [lead_in(1.0), lead_in(0.3), lead_in(2.0), RoundShape::Arc, lead_in(0.5), RoundShape::Arc] {
            for curve in [arcs[1], sides[1]] {
                // the second time it has that shape
                assert_eq!(sk.set_slot_shape(curve, shape), Ok(Vec::new()), "{shape:?}");
            }
            for solved in [false, true] {
                if solved {
                    let rep = solve(&mut sk);
                    assert!(rep.ok() && rep.redundant.is_empty(), "{shape:?}: {rep:?}");
                    assert_eq!(rep.dof, free, "{shape:?}");
                }
                let slot = check(&sk, arcs[0], shape, HALF, &format!("{shape:?} {solved}"));
                let now = centres(&sk, &slot);
                assert!(at.iter().zip(now).all(|(a, b)| a.dist(b) < 1e-7), "{shape:?}: {now:?}");
                assert_eq!(ids.clone().map(|id| sk.curve_index(&id).unwrap()), [sides[0], sides[1], arcs[0], arcs[1]]);
                assert_eq!(slot.lead_ins().count(), if shape == RoundShape::Arc { 0 } else { 4 });
            }
        }
        assert_eq!((sk.points.len(), sk.curves.len(), sk.constraints.len()), counts, "nothing is left over");
    }

    /// Every dimension keeps its value and the slot its size, whatever of it was dimensioned: a round
    /// end, a side, or from end to end of one.
    #[test]
    fn dimensions_of_a_slot_keep_their_values() {
        let ends = |sk: &Sketch, side: usize| sk.curves[side].kind.ends().unwrap();
        type Dimension = fn(&Sketch, [usize; 2], [usize; 2], (usize, usize)) -> ConstraintKind;
        let cases: [(&str, f64, Dimension); 6] = [
            ("a round end's radius", 5.0, |_, _, arcs, _| ConstraintKind::Radius { c: arcs[1], value: 5.0 }),
            ("its diameter", 10.0, |_, _, arcs, _| ConstraintKind::Diameter { c: arcs[0], value: 10.0 }),
            ("a side", 40.0, |_, sides, _, _| ConstraintKind::Length { l: sides[1], value: 40.0 }),
            ("its two ends", 40.0, |_, _, _, (p, q)| ConstraintKind::Distance { p, q, value: 40.0 }),
            ("across", 40.0, |_, _, _, (p, q)| ConstraintKind::DistanceX { p, q, value: 40.0 }),
            ("its two ends the other way", 40.0, |_, _, _, (p, q)| ConstraintKind::Distance { p: q, q: p, value: 40.0 }),
        ];
        for (what, value, dimension) in cases {
            for driven in [false, true] {
                let (mut sk, sides, arcs) = plain(40.0);
                let ends = ends(&sk, sides[0]);
                let id = sk.add_constraint(dimension(&sk, sides, arcs, ends), Some("d1".into())).unwrap();
                sk.constraints.iter_mut().find(|c| c.id == id).unwrap().driven = driven;
                let free = solve(&mut sk).dof;
                sk.set_slot_shape(arcs[0], lead_in(1.0)).unwrap();
                let rep = solve(&mut sk);
                assert!(rep.ok() && rep.redundant.is_empty() && rep.dof == free, "{what}: {rep:?}");
                let slot = check(&sk, arcs[0], lead_in(1.0), HALF, what);
                let [a, b] = centres(&sk, &slot);
                assert!((a.dist(b) - 40.0).abs() < 1e-7, "{what}: {a:?} {b:?}");
                let kept = sk.constraints.iter().find(|c| c.id == id).unwrap();
                assert_eq!((kept.kind.value(), kept.param.as_deref(), kept.driven), (Some(value), Some("d1"), driven), "{what}");
                let measured = crate::measure_dimension(&sk, &kept.kind).unwrap();
                assert!((measured - value).abs() < 1e-7, "{what} measures {measured}");
            }
        }
    }

    /// A slot of a given overall length keeps that: its arcs are of another size, so the centres move,
    /// both as far or the one that is free. With both fixed the refusal names the dimension.
    #[test]
    fn a_slot_keeps_its_overall_length() {
        let radius = |shape: RoundShape| match shape {
            RoundShape::Arc => HALF,
            RoundShape::LeadIn { reach } => HALF * CircleLeadIn::new(reach).unwrap().radius(),
        };
        for fixed in [None, Some(0), Some(1)] {
            let (mut sk, _, arcs) = plain(40.0);
            let overall = ConstraintKind::SlotOverallLength { a: arcs[0], b: arcs[1], value: 50.0 };
            let id = sk.add_constraint(overall, Some("d1".into())).unwrap();
            if let Some(k) = fixed {
                let slot = sk.slot_of(arcs[0]).unwrap();
                sk.points[slot.ends[k].centre].fixed = true;
            }
            let free = solve(&mut sk).dof;
            for shape in [lead_in(1.0), lead_in(0.3), RoundShape::Arc, lead_in(2.0), RoundShape::Arc] {
                assert_eq!(sk.set_slot_shape(arcs[0], shape), Ok(Vec::new()), "{fixed:?} {shape:?}");
                for solved in [false, true] {
                    if solved {
                        let rep = solve(&mut sk);
                        assert!(rep.ok() && rep.redundant.is_empty() && rep.dof == free, "{fixed:?} {shape:?}: {rep:?}");
                    }
                    let slot = check(&sk, arcs[0], shape, HALF, &format!("{fixed:?} {shape:?} {solved}"));
                    let mut now = centres(&sk, &slot);
                    now.sort_by(|p, q| p.x.total_cmp(&q.x));
                    // 50 from end to end, as far in from each of those as the arcs' radius
                    let apart = 50.0 - 2.0 * radius(shape);
                    let first = match fixed.map(|k| centres(&sk, &slot)[k].x) {
                        None => 20.0 - 0.5 * apart,
                        Some(x) if x < 20.0 => 0.0,
                        Some(_) => 40.0 - apart,
                    };
                    let want = [first, first + apart].map(|x| Vec2::new(x, 0.0));
                    assert!(now.iter().zip(want).all(|(p, q)| p.dist(q) < 1e-7), "{fixed:?} {shape:?} {solved}: {now:?} for {want:?}");
                    let kept = sk.constraints.iter().find(|c| c.id == id).unwrap();
                    assert_eq!((kept.kind.value(), kept.param.as_deref()), (Some(50.0), Some("d1")));
                    assert!((crate::measure_dimension(&sk, &kept.kind).unwrap() - 50.0).abs() < 1e-7);
                }
            }
            let slot = sk.slot_of(arcs[0]).unwrap();
            slot.ends.iter().for_each(|end| sk.points[end.centre].fixed = true);
            let before = sk.clone();
            assert_eq!(sk.set_slot_shape(arcs[0], lead_in(1.0)), Err(RoundRefusal::Constraint(id)));
            assert_eq!(sk, before);
        }
    }

    /// A slot with points at its outer ends, as Overall Slot draws it, keeps those where they are: the
    /// centres move, as the arcs are of another size. Where a centre is fixed its outer end moves, and
    /// with both fixed the slot is left as it was. Its centre line, between the outer ends, names it.
    #[test]
    fn a_slot_keeps_its_outer_ends() {
        let radius = |shape: RoundShape| match shape {
            RoundShape::Arc => HALF,
            RoundShape::LeadIn { reach } => HALF * CircleLeadIn::new(reach).unwrap().radius(),
        };
        // the near end's centre fixed, and its outer end
        for fixed in [[false, false], [true, false], [false, true], [true, true]] {
            let (mut sk, _, [far, near]) = plain(40.0);
            let outer = [(near, -HALF), (far, 40.0 + HALF)].map(|(arc, x)| {
                let p = sk.add_point(Vec2::new(x, 0.0), None).unwrap();
                sk.add_constraint(ConstraintKind::Midpoint { p, l: arc }, None).unwrap();
                p
            });
            let line = sk.add_line_pts(outer[0], outer[1], None).unwrap();
            sk.curves[line].construction = true;
            let slot = sk.slot_of(line).expect("the centre line names the slot");
            assert_eq!(slot.centre_line(), Some(line));
            let near_centre = slot.ends.iter().find(|end| end.arc == near).unwrap().centre;
            sk.points[near_centre].fixed = fixed[0];
            sk.points[outer[0]].fixed = fixed[1];
            let free = solve(&mut sk).dof;
            if fixed == [true, true] {
                let before = sk.clone();
                assert_eq!(sk.set_slot_shape(line, lead_in(1.0)), Err(RoundRefusal::Held(sk.points[outer[0]].id.clone())));
                assert_eq!(sk, before);
                continue;
            }
            for shape in [lead_in(1.0), lead_in(0.3), RoundShape::Arc, lead_in(2.0), RoundShape::Arc] {
                assert_eq!(sk.set_slot_shape(line, shape), Ok(Vec::new()), "{fixed:?} {shape:?}");
                for solved in [false, true] {
                    if solved {
                        let rep = solve(&mut sk);
                        assert!(rep.ok() && rep.redundant.is_empty() && rep.dof == free, "{fixed:?} {shape:?}: {rep:?}");
                    }
                    check(&sk, far, shape, HALF, &format!("{fixed:?} {shape:?} {solved}"));
                    let r = radius(shape);
                    let (centre, end) = if fixed[0] { (0.0, -r) } else { (r - HALF, -HALF) };
                    let at = |p: usize| sk.point(p).unwrap();
                    assert!(at(near_centre).dist(Vec2::new(centre, 0.0)) < 1e-7, "{fixed:?} {shape:?} {solved}: {:?}", at(near_centre));
                    assert!(at(outer[0]).dist(Vec2::new(end, 0.0)) < 1e-7, "{fixed:?} {shape:?} {solved}: {:?}", at(outer[0]));
                    assert!(at(outer[1]).dist(Vec2::new(40.0 + HALF, 0.0)) < 1e-7, "{fixed:?} {shape:?} {solved}: {:?}", at(outer[1]));
                }
            }
        }
    }

    /// The mirror image of a slot changes with it, whichever is named, and stays its image: only the
    /// symmetry holds it. A slot symmetric about its own middle changes as any other.
    #[test]
    fn a_mirrored_slot_changes_with_its_source() {
        let (mut sk, sides, arcs) = plain(40.0);
        let axis = sk.add_line(Vec2::new(-20.0, -30.0), Vec2::new(-20.0, 30.0), None, None, None).unwrap();
        sk.curves[axis].construction = true;
        let image: BTreeMap<usize, usize> = (1..=6)
            .map(|p| {
                let at = sk.points[p].pos;
                let q = sk.add_point(Vec2::new(-40.0 - at.x, at.y), None).unwrap();
                sk.add_constraint(ConstraintKind::Symmetric { p, q, l: axis }, None).unwrap();
                (p, q)
            })
            .collect();
        let mut copies = Vec::new();
        for c in [sides[0], arcs[0], sides[1], arcs[1]] {
            let kind = match sk.curves[c].kind {
                CurveKind::Line { a, b } => CurveKind::Line { a: image[&a], b: image[&b] },
                CurveKind::Arc { c, a, b } => CurveKind::Arc { c: image[&c], a: image[&b], b: image[&a] },
                _ => panic!("a slot has none"),
            };
            copies.push(sk.add_curve(kind, None).unwrap());
        }
        let free = solve(&mut sk).dof;
        let counts = (sk.points.len(), sk.curves.len(), sk.constraints.len());
        for (named, shape) in [(arcs[0], lead_in(1.0)), (copies[0], lead_in(0.4)), (copies[1], RoundShape::Arc)] {
            assert_eq!(sk.set_slot_shape(named, shape), Ok(Vec::new()), "{shape:?}");
            let rep = solve(&mut sk);
            assert!(rep.ok(), "{shape:?}: {rep:?}");
            assert_eq!(rep.dof, free, "{shape:?}");
            let [source, copy] = [arcs[0], copies[1]].map(|arc| centres(&sk, &check(&sk, arc, shape, HALF, "mirrored")));
            assert!(source.iter().all(|p| copy.iter().any(|q| q.dist(Vec2::new(-40.0 - p.x, p.y)) < 1e-6)), "{source:?} {copy:?}");
            assert!(source.iter().any(|p| p.dist(Vec2::ZERO) < 1e-6), "{shape:?}: it stays where it is: {source:?}");
        }
        assert_eq!((sk.points.len(), sk.curves.len(), sk.constraints.len()), counts, "nothing is left over");
        // one whose source keeps its outer ends moves its centres as that does, whichever is named
        for (arc, x) in [(arcs[1], -HALF), (arcs[0], 40.0 + HALF)] {
            let p = sk.add_point(Vec2::new(x, 0.0), None).unwrap();
            sk.add_constraint(ConstraintKind::Midpoint { p, l: arc }, None).unwrap();
        }
        for (named, shape, radius) in [(copies[1], lead_in(1.0), CircleLeadIn::new(reach_of(1.0)).unwrap().radius()), (arcs[0], RoundShape::Arc, 1.0)]
        {
            assert_eq!(sk.set_slot_shape(named, shape), Ok(Vec::new()), "{shape:?}");
            for solved in [false, true] {
                assert!(!solved || solve(&mut sk).ok());
                let (near, far) = (HALF * (radius - 1.0), 40.0 + HALF * (1.0 - radius));
                for (arc, want) in [(arcs[0], [near, far]), (copies[1], [-40.0 - near, -40.0 - far])] {
                    let now = centres(&sk, &check(&sk, arc, shape, HALF, "mirrored"));
                    let there = |x: f64| now.iter().any(|p| p.dist(Vec2::new(x, 0.0)) < 1e-7);
                    assert!(want.into_iter().all(there), "{shape:?} {solved}: {now:?} for {want:?}");
                }
            }
        }
        // about its own middle
        let (mut sk, sides, arcs) = plain(40.0);
        let axis = sk.add_line(Vec2::new(20.0, -30.0), Vec2::new(20.0, 30.0), None, None, None).unwrap();
        let (p, q) = sk.curves[sides[0]].kind.ends().unwrap();
        sk.add_constraint(ConstraintKind::Symmetric { p, q, l: axis }, None).unwrap();
        for shape in [lead_in(1.0), RoundShape::Arc] {
            assert_eq!(sk.set_slot_shape(arcs[1], shape), Ok(Vec::new()));
            assert!(solve(&mut sk).ok());
            check(&sk, arcs[1], shape, HALF, "symmetric in itself");
        }
    }

    /// A slot drawn without constraints is one too, and its new ends are held as a slot tool's are.
    #[test]
    fn a_slot_without_constraints_gets_the_ones_its_ends_need() {
        let (mut sk, _, arcs) = plain(40.0);
        sk.constraints.clear();
        sk.set_slot_shape(arcs[0], lead_in(1.0)).unwrap();
        let of = |sk: &Sketch, smooth: bool| {
            sk.constraints
                .iter()
                .filter(|c| if smooth { matches!(c.kind, ConstraintKind::Smooth { .. }) } else { matches!(c.kind, ConstraintKind::Tangent { .. }) })
                .count()
        };
        assert_eq!((of(&sk, false), of(&sk, true)), (4, 4));
        assert!(solve(&mut sk).ok());
        check(&sk, arcs[0], lead_in(1.0), HALF, "held");
    }

    /// What is no slot, what has no room and what something else holds is left as it was.
    #[test]
    fn a_slot_that_cannot_change_says_why() {
        // the usual lead-in starts 1.139 half widths behind a centre: 11.39 for both
        let (mut sk, sides, arcs) = plain(11.0);
        let before = sk.clone();
        let refused = sk.set_slot_shape(arcs[0], lead_in(1.0));
        let Err(RoundRefusal::NoRoom { needs, room }) = refused else { panic!("{refused:?}") };
        assert!((needs - 11.389).abs() < 1e-3 && (room - 11.0).abs() < 1e-9, "{needs} of {room}");
        assert_eq!(sk, before);
        assert!(sk.set_slot_shape(sides[0], lead_in(0.5)).is_ok());
        let (sk, sides, arcs) = plain(40.0);
        // an end that is fixed
        let mut held = sk.clone();
        let (p, _) = held.curves[sides[0]].kind.ends().unwrap();
        held.points[p].fixed = true;
        assert_eq!(held.set_slot_shape(arcs[0], lead_in(1.0)), Err(RoundRefusal::Held(held.points[p].id.clone())));
        // something else at an end of an arc that goes, or held to one
        let mut long = sk.clone();
        long.set_slot_shape(arcs[0], lead_in(1.0)).unwrap();
        let [on, _] = long.arc_ends(arcs[0]).unwrap();
        let far = long.add_point(Vec2::new(0.0, 50.0), None).unwrap();
        let mut drawn = long.clone();
        drawn.add_line_pts(on, far, None).unwrap();
        assert_eq!(drawn.set_slot_shape(arcs[0], RoundShape::Arc), Err(RoundRefusal::Shared(long.points[on].id.clone())));
        let id = long.add_constraint(ConstraintKind::Distance { p: on, q: far, value: 50.0 }, None).unwrap();
        assert_eq!(long.set_slot_shape(arcs[0], RoundShape::Arc), Err(RoundRefusal::Constraint(id)));
        // a spline that runs on smoothly from where a lead-in leaves its side
        let (mut smooth, sides, arcs) = plain(40.0);
        smooth.set_slot_shape(arcs[0], lead_in(1.0)).unwrap();
        let (start, _) = smooth.curves[sides[0]].kind.ends().unwrap();
        let lead = smooth.slot_of(arcs[0]).unwrap().lead_ins().map(|(lead, ..)| lead).find(|&l| smooth.curves[l].kind.uses(start)).unwrap();
        let from = smooth.point(start).unwrap();
        let mut pts = vec![start];
        for off in [Vec2::new(-5.0, 0.0), Vec2::new(-10.0, 0.0), Vec2::new(-20.0, -9.0)] {
            pts.push(smooth.add_point(from + off, None).unwrap());
        }
        let kind = CurveKind::Spline { pts, control: true, degree: 3, periodic: false, nurbs: None, handles: Vec::new() };
        let spline = smooth.add_curve(kind, None).unwrap();
        let id = smooth.add_constraint(ConstraintKind::Smooth { a: spline, b: lead }, None).unwrap();
        let before = smooth.clone();
        assert_eq!(smooth.set_slot_shape(arcs[0], RoundShape::Arc), Err(RoundRefusal::Constraint(id)));
        assert_eq!(smooth, before);
        assert_eq!(smooth.set_slot_shape(arcs[0], lead_in(0.5)), Ok(Vec::new()), "another lead-in can stay smooth with it");
        // ends of two sizes, ends bulging the same way, and a lone line are no slots
        let mut other = sk.clone();
        other.add_line(Vec2::new(0.0, 20.0), Vec2::new(5.0, 20.0), None, None, None).unwrap();
        assert_eq!(other.set_slot_shape(other.curves.len() - 1, lead_in(1.0)), Err(RoundRefusal::NoCorner));
        let CurveKind::Arc { c, a, b } = other.curves[arcs[0]].kind else { panic!("not an arc") };
        other.curves[arcs[0]].kind = CurveKind::Arc { c, a: b, b: a };
        assert!(other.straight_slots().is_empty());
    }
}
