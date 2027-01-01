//! The round ends of a straight slot that meet its sides without a jump in curvature
//! (`continuity` g2 of the straight slot commands): each is an arc with the lead-in of a
//! curvature-continuous fillet on both sides of it ([`cad_geom::circle_lead_in`]). And
//! `sketch.slot.edit`, which gives slots already in a sketch such ends or takes them away.
use std::collections::BTreeMap;

use cad_geom::circle_lead_in::{CircleLeadIn, SlotRoom, longest};
use cad_geom::lead_in::reach_of;
use cad_geom::sketch::line_direction;
use cad_values::Vec2;
use serde_json::{Value, json};
use solidcraft_sketch::{ConstraintKind, CurveKind, RoundRefusal, RoundShape, Sketch};

use super::sketch::{add_c, edit, ids_of, placed_arg};
use super::sketch_modify::{length_shown, plain_millimetres, reach_asked, shown_lead_in};
use super::sketch_store;
use crate::params::{bad, string_list};
use crate::schema::sketch_modify::{EditedSlot, SlotEditResult};
use crate::schema::sketch_shapes::SlotContinuity;
use crate::{Result, Session};

/// What a slot's `lead_in` is for, and what asks for that.
const ENDS: (&str, &str) = ("curvature-continuous ends", "`continuity` g2");

/// What the ends of the slot `p` asks for have between their arc and the sides; `None` for plain
/// round ends, tangent to the sides.
pub(super) fn asked(s: &Session, p: &Value, cmd: &str) -> Result<Option<CircleLeadIn>> {
    let curvature = SlotContinuity::read(p).map_err(|e| bad(cmd, e))? == SlotContinuity::Curvature;
    let reach = reach_asked(&s.doc, p, curvature, s.sheet_sketching(), cmd, ENDS)?;
    reach.map(|reach| CircleLeadIn::new(reach).ok_or_else(|| bad(cmd, "`lead_in` is no lead-in a round has"))).transpose()
}

/// Refuse a slot whose sides would have no length left between the lead-ins: its arcs are about
/// `centres` and its sides `half` from the middle. `overall`: the outermost ends of an Overall Slot,
/// which stay where they are whatever size the arcs between them have.
pub(super) fn check_room(
    doc: &solidcraft_doc::Document,
    cmd: &str,
    shape: &CircleLeadIn,
    centres: [Vec2; 2],
    overall: Option<[Vec2; 2]>,
    half: f64,
) -> Result<()> {
    let room = shape.slot_room(centres, half);
    if has_room(room) {
        return Ok(());
    }
    let fits = longest(|other| {
        let centres = overall.map_or(Some(centres), |ends| other.overall_centres(ends, half));
        centres.is_some_and(|centres| has_room(other.slot_room(centres, half)))
    });
    Err(bad(cmd, format!("the slot is {}", too_short(doc, room, fits))))
}

/// Whether the sides of a slot with that `room` keep a length that is one.
fn has_room(room: SlotRoom) -> bool {
    room.apart > room.needs + solidcraft_sketch::ENDPOINT_JOIN_TOL
}

/// How a slot with that room is too short for its lead-ins; `fits`: how long they can be at most.
fn too_short(doc: &solidcraft_doc::Document, SlotRoom { apart, needs }: SlotRoom, fits: Option<f64>) -> String {
    let shown = |v: f64| length_shown(doc, v, || format!("{} mm", plain_millimetres(v)));
    let instead = match fits.and_then(shown_lead_in) {
        Some(lead_in) => format!("give it `lead_in` {lead_in} or less, or make it longer or narrower"),
        None => "make it longer or narrower, or give it tangent ends (`continuity` g1)".to_string(),
    };
    format!(
        "too short for curvature-continuous ends of this width: the centres of its round ends are {} apart and have to be more than {}; {instead}",
        shown(apart),
        shown(needs)
    )
}

/// The curves of a slot with lead-ins, as [`outline`] draws them.
pub(super) struct Outline {
    /// The two sides: from the first round end to the second, and back.
    pub sides: [usize; 2],
    /// The arcs of the second round end and of the first.
    pub arcs: [usize; 2],
    /// The lead-ins beside those, two each: each with the side it leaves and the arc it runs into.
    pub leads: [(usize, usize, usize); 4],
}

/// Draw the outline of the slot whose arcs are centred at `c0` and `c1`, its sides `out` long from the
/// line between those, `out` leading from `c0` toward `c1`. Nothing holds it yet ([`hold`]).
pub(super) fn outline(sk: &mut Sketch, shape: &CircleLeadIn, c0: Vec2, c1: Vec2, out: Vec2) -> Result<Outline> {
    // Round each end anticlockwise: where a side ends, where the arc starts and ends, and where the
    // other side starts.
    let mut joints = |c: Vec2, out: Vec2| -> Result<[(usize, Vec2); 4]> {
        let mut at = shape.slot_end(c, out).map(|p| (0, p));
        for (i, p) in &mut at {
            *i = sk.add_point(*p, None)?;
        }
        Ok(at)
    };
    let ([(p1, _), from1, to1, (p2, _)], [(p3, _), from0, to0, (p0, _)]) = (joints(c1, out)?, joints(c0, -out)?);
    let l1 = sk.add_line_pts(p0, p1, None)?;
    let a1 = sk.add_arc(c1, from1.1, to1.1, [None, Some(from1.0), Some(to1.0)], None)?;
    let l2 = sk.add_line_pts(p2, p3, None)?;
    let a0 = sk.add_arc(c0, from0.1, to0.1, [None, Some(from0.0), Some(to0.0)], None)?;
    // The lead-in into an arc's start turns as the arc does; the one into its end is that one's
    // mirror image, so it turns the other way as it runs from its side.
    let mut lead =
        |start: usize, on: usize, left: bool, side: usize, arc: usize| sk.add_circle_lead_in(start, on, left, shape).map(|lead| (lead, side, arc));
    let leads =
        [lead(p1, from1.0, true, l1, a1)?, lead(p2, to1.0, false, l2, a1)?, lead(p3, from0.0, true, l2, a0)?, lead(p0, to0.0, false, l1, a0)?];
    Ok(Outline { sides: [l1, l2], arcs: [a1, a0], leads })
}

impl Outline {
    /// Hold each lead-in to its side and its arc: tangent to the one, and of the other's curvature
    /// where it runs into it. Returns the constraints' ids. The lead-ins' inner points go to `held`:
    /// they are nothing to join to a point they happen to land on.
    pub(super) fn hold(&self, sk: &mut Sketch, held: &mut Vec<usize>) -> Result<Vec<String>> {
        let mut cons = Vec::new();
        for (lead, side, arc) in self.leads {
            cons.push(add_c(sk, ConstraintKind::Tangent { a: side, b: lead })?);
            cons.push(add_c(sk, ConstraintKind::Smooth { a: lead, b: arc })?);
            held.extend(sk.curves.get(lead).and_then(|c| c.kind.circle_lead_in()).iter().flat_map(|l| l.inner()));
        }
        Ok(cons)
    }
}

/// The outline a straight slot command draws for curvature-continuous ends with a lead-in `length`
/// long, for the preview while it is drawn: `ends` are the arcs' centres or, with `overall`, the ends
/// of the whole slot. `None` where the command would refuse it.
pub fn curvature_slot_outline(ends: [Vec2; 2], overall: bool, width: f64, length: f64) -> Option<Sketch> {
    let [lowest, highest] = cad_geom::lead_in::LENGTHS;
    let shape = CircleLeadIn::new(reach_of(length)).filter(|_| (lowest..=highest).contains(&length))?;
    // A width a slot can have ([`super::sketch::slot_width`]).
    let half = (width > 1e-9 && width < 1e9).then_some(0.5 * width)?;
    let [c0, c1] = if overall { shape.overall_centres(ends, half)? } else { ends };
    let along = line_direction(c0, c1).filter(|_| has_room(shape.slot_room([c0, c1], half)))?;
    let mut sk = Sketch::new();
    outline(&mut sk, &shape, c0, c1, along * half).ok()?;
    let [from, to] = if overall { ends } else { [c0, c1] };
    let axis = sk.add_line(from, to, None, None, None).ok()?;
    sk.curves.get_mut(axis)?.construction = true;
    sk.add_point((c0 + c1) * 0.5, None).ok()?;
    if overall {
        sk.add_point(from, None).ok()?;
        sk.add_point(to, None).ok()?;
    }
    Some(sk)
}

/// The centre of arc `c`, and at each of its ends the end point of a slot's side there: its own end,
/// or where the lead-in that runs into it starts, with that lead-in.
pub(super) fn cap(sk: &Sketch, c: usize) -> Option<(Vec2, [(usize, Option<usize>); 2])> {
    let CurveKind::Arc { c: centre, a, b } = sk.curves.get(c)?.kind else { return None };
    let leads: Vec<_> = sk.lead_ins_into(c).into_iter().filter_map(|i| Some((i, sk.curves.get(i)?.kind.circle_lead_in()?.ends()))).collect();
    let side = |end: usize| leads.iter().find(|(_, [_, on])| *on == end).map_or((end, None), |(i, [start, _])| (*start, Some(*i)));
    Some((sk.point(centre)?, [side(a), side(b)]))
}

/// Whether a constraint holds line `line` tangent to lead-in `lead`.
pub(super) fn leads_from(sk: &Sketch, line: usize, lead: usize) -> bool {
    sk.constraints.iter().any(|c| matches!(c.kind, ConstraintKind::Tangent { a, b } if (a, b) == (line, lead) || (a, b) == (lead, line)))
}

/// Draw a slot with curvature-continuous ends at the sizes typed with it, not at those it was
/// clicked at: at those there may be no room for the lead-ins it has room for when it is sized. A
/// point that an expression places stays, and the other one moves.
pub(super) fn draw_at_typed_size(s: &Session, create: &str, params: &mut Value, length: Option<f64>, width: Option<f64>) {
    if SlotContinuity::read(params) != Ok(SlotContinuity::Curvature) {
        return;
    }
    if let Some(width) = width {
        params["width"] = json!(width);
    }
    let (from, to, share) = match create {
        "sketch.slot.center_to_center" | "sketch.slot.overall" => ("p0", "p1", 1.0),
        "sketch.slot.center_point" => ("center", "end", 0.5),
        _ => return,
    };
    // Where each point is, and whether an expression holds it there. One the command does not take is
    // left for it to refuse.
    let at = |k: &str| placed_arg(s, params, k, create).ok().map(|(at, e)| (at, e.x.is_some() || e.y.is_some()));
    if let (Some(length), Some((a, a_held)), Some((b, b_held))) = (length, at(from), at(to))
        && let Some(along) = line_direction(a, b)
    {
        let by = along * (length * share);
        let (moved, p) = match (a_held, b_held) {
            (_, false) => (to, a + by),
            (false, true) => (from, b - by),
            (true, true) => return,
        };
        params[moved] = json!([p.x, p.y]);
    }
}

pub(super) fn edit_slot(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "sketch.slot.edit";
    let named = string_list(cmd, p, "curves")?;
    if named.is_empty() {
        return Err(bad(cmd, "`curves` must list the slots to change, each by one of its curves"));
    }
    let given = |k: &str| p.get(k).is_some_and(|v| !v.is_null());
    let continuity = if given("continuity") { Some(SlotContinuity::read(p).map_err(|e| bad(cmd, e))?) } else { None };
    let sized = given("lead_in");
    if continuity.is_none() && !sized {
        return Err(bad(cmd, "say what to change: `continuity`, `lead_in` or both"));
    }
    let paper = s.sheet_sketching();
    let sketch = if paper { None } else { Some(sketch_store::target(s, p, cmd)?) };
    let ((slots, released), info) = edit(s, p, cmd, true, |sk, doc| {
        let reach = reach_asked(doc, p, continuity != Some(SlotContinuity::Tangent), paper, cmd, ENDS)?;
        // Each slot by an arc of it, which it keeps, and what it was named by.
        let mut asked: Vec<(String, &String, RoundShape)> = Vec::new();
        for id in &named {
            let ci = sk.curve_index(id).ok_or_else(|| bad(cmd, format!("unknown curve `{id}`")))?;
            let slot = sk.slot_of(ci).ok_or_else(|| bad(cmd, refusal(doc, id, &RoundRefusal::NoCorner, None)))?;
            let [_, arc, ..] = slot.outline();
            let arc = ids_of(sk, &[arc]).pop().unwrap_or_default();
            if asked.iter().any(|(seen, ..)| *seen == arc) {
                continue;
            }
            super::sketch_group::refuse_members(sk, &curves_of(sk, &slot).curves, cmd)?;
            let shape = match (reach, slot.shape()) {
                (None, _) => RoundShape::Arc,
                (Some(_), RoundShape::Arc) if continuity.is_none() => {
                    return Err(bad(cmd, format!("the slot of `{id}` has tangent ends, which have no lead-in: give `continuity` g2 too")));
                }
                // The continuity alone leaves ends that have it as they are.
                (Some(_), now @ RoundShape::LeadIn { .. }) if !sized => now,
                (Some(reach), _) => RoundShape::LeadIn { reach },
            };
            asked.push((arc, id, shape));
        }
        let before = lead_ins(sk);
        let mut released = Vec::new();
        for (arc, id, shape) in &asked {
            let ci = sk.curve_index(arc).ok_or_else(|| bad(cmd, format!("unknown curve `{arc}`")))?;
            released.extend(sk.set_slot_shape(ci, *shape).map_err(|why| {
                // The longest the slot would take as it is: one that keeps its outer ends has other
                // centres with each.
                let takes = |l: &CircleLeadIn| sk.clone().set_slot_shape(ci, RoundShape::LeadIn { reach: l.reach() }).is_ok();
                let fits = if matches!(why, RoundRefusal::NoRoom { .. }) { longest(takes) } else { None };
                bad(cmd, refusal(doc, id, &why, fits))
            })?);
        }
        if let Some(sketch) = sketch {
            let after = lead_ins(sk);
            let made: Vec<[String; 3]> = after
                .iter()
                .filter(|(lead, _)| !before.contains_key(*lead))
                .map(|(lead, [side, arc])| [lead, side, arc].map(String::clone))
                .collect();
            let gone: Vec<String> = before.into_keys().filter(|lead| !after.contains_key(lead)).collect();
            doc.follow_lead_ins(sketch, &made, &gone);
        }
        let slots = asked.iter().filter_map(|(arc, ..)| Some(curves_of(sk, &sk.slot_of(sk.curve_index(arc)?)?))).collect();
        Ok((slots, released))
    })?;
    let result = SlotEditResult { slots, released, sketch: info, param_warnings: Vec::new() };
    serde_json::to_value(result).map_err(|e| crate::EngineError::Other(e.to_string()))
}

/// The curves of `slot` by their ids.
fn curves_of(sk: &Sketch, slot: &solidcraft_sketch::StraightSlot) -> EditedSlot {
    let lead_ins = ids_of(sk, &slot.lead_ins().map(|(lead, ..)| lead).collect::<Vec<_>>());
    let mut curves = ids_of(sk, &slot.outline());
    curves.extend(lead_ins.iter().cloned());
    EditedSlot { curves, lead_ins }
}

/// The lead-ins of every straight slot of the sketch, each with the side and the arc it is between,
/// all by their ids.
fn lead_ins(sk: &Sketch) -> BTreeMap<String, [String; 2]> {
    let id = |c: usize| sk.curves.get(c).map(|c| c.id.clone());
    let slots = sk.straight_slots();
    slots.iter().flat_map(|slot| slot.lead_ins()).filter_map(|(lead, side, arc)| Some((id(lead)?, [id(side)?, id(arc)?]))).collect()
}

/// Why the slot that `curve` is part of does not take a shape, in words; `fits`: how long its
/// lead-ins can be at most, where they are too long.
fn refusal(doc: &solidcraft_doc::Document, curve: &str, why: &RoundRefusal, fits: Option<f64>) -> String {
    let cannot = |because: String| format!("the slot of `{curve}` cannot change: {because}");
    match why {
        RoundRefusal::NoCorner => {
            format!("`{curve}` is not part of a straight slot: two parallel lines joined at both ends by a round end that runs on from them")
        }
        RoundRefusal::NoRoom { needs, room } => {
            format!("the slot of `{curve}` is {}", too_short(doc, SlotRoom { apart: *room, needs: *needs }, fits))
        }
        RoundRefusal::Held(point) => cannot(format!("its point `{point}` is fixed, projected or set by an expression")),
        RoundRefusal::Constraint(id) => cannot(format!("constraint `{id}` holds it by something the other ends do not have; delete it first")),
        RoundRefusal::Shared(point) => cannot(format!("other geometry ends at its point `{point}`, which the other ends do not have")),
        RoundRefusal::Copied(_) => {
            cannot("it belongs to a pattern or an offset, whose copies follow one shape: change it before making those".into())
        }
        RoundRefusal::CentreShared => cannot("other geometry shares its centre point".into()),
        RoundRefusal::Sketch(e) => e.to_string(),
    }
}
