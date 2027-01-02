//! `sketch.fillet.edit`: rounds already in a sketch take another shape at the radius they have.
//! `lead_in` is also `sketch.fillet`'s.
use cad_geom::lead_in::{LEAD_IN, LENGTHS, reach_of};
use serde_json::Value;
use solidcraft_doc::expr::Kind;
use solidcraft_sketch::{RoundRefusal, RoundShape};

use super::super::features;
use super::super::sketch::{drawn_value, edit};
use super::{length_shown, reply};
use crate::params::{bad, string_list};
use crate::schema::sketch_modify::{FilletEditResult, SketchFilletType};
use crate::{Result, Session};

/// What a fillet's `lead_in` is for, and what asks for that.
pub(super) const ROUND: (&str, &str) = ("a curvature-continuous round", "`type` curvature");

/// How far the curvature-continuous round `p` asks for starts from its corner, over an arc of its
/// radius (`lead_in`, 1 when left out); `None` for an arc. A sketch keeps the number `lead_in` comes
/// to now, not the expression. `(what, how)`: what a `lead_in` is for, and what asks for that.
pub(in crate::cmd) fn reach_asked(
    doc: &solidcraft_doc::Document,
    p: &Value,
    curvature: bool,
    paper: bool,
    cmd: &str,
    (what, how): (&str, &str),
) -> Result<Option<f64>> {
    let given = features::optional_expr(p, "lead_in", cmd)?;
    match (curvature, given) {
        (false, None) => Ok(None),
        (false, Some(_)) => Err(bad(cmd, format!("`lead_in` is for {what}: give it with {how}"))),
        (true, None) => Ok(Some(LEAD_IN)),
        (true, Some(given)) => {
            let length = drawn_value(doc, &given, Kind::Unitless, paper).map_err(|e| bad(cmd, format!("lead_in: {e}")))?;
            let [least, most] = LENGTHS;
            if !(least..=most).contains(&length) {
                return Err(bad(cmd, format!("`lead_in` must be between {least} and {most} (1 is the usual length): it is {length}")));
            }
            Ok(Some(reach_of(length)))
        }
    }
}

/// The longest lead-in that leaves a part of a line with `room` up to the corner, one the sketch does
/// not take for a point, where one of `reach` needs `needs`: as text, rounded down. `None` when none
/// that a round takes does.
pub(super) fn lead_in_that_fits(reach: f64, needs: f64, room: f64) -> Option<String> {
    let usable = room - solidcraft_sketch::ENDPOINT_JOIN_TOL;
    shown_lead_in(cad_geom::lead_in::length_of(reach * usable / needs))
}

/// The longest lead-in that has room, `longest`, as text, rounded down; `None` for one no round takes.
pub(in crate::cmd) fn shown_lead_in(longest: f64) -> Option<String> {
    let shown = (longest * 100.0 - 1e-6).floor() / 100.0;
    (shown >= LENGTHS[0]).then(|| format!("{shown}"))
}

pub(super) fn edit_fillet(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "sketch.fillet.edit";
    let rounds = string_list(cmd, p, "curves")?;
    if rounds.is_empty() {
        return Err(bad(cmd, "`curves` must list the rounds to change"));
    }
    let kind = SketchFilletType::read(p).map_err(|e| bad(cmd, e))?;
    let sized = p.get("lead_in").is_some_and(|v| !v.is_null());
    if kind.is_none() && !sized {
        return Err(bad(cmd, "say what to change: `type`, `lead_in` or both"));
    }
    let paper = s.sheet_sketching();
    let (released, info) = edit(s, p, cmd, true, |sk, doc| {
        let reach = reach_asked(doc, p, kind != Some(SketchFilletType::Constant), paper, cmd, ROUND)?;
        super::super::sketch_group::refuse_members(sk, &rounds, cmd)?;
        let mut asked = Vec::new();
        for id in &rounds {
            let ci = sk.curve_index(id).ok_or_else(|| bad(cmd, format!("unknown curve `{id}`")))?;
            let now = sk.round_shape(ci).ok_or_else(|| bad(cmd, refusal(doc, id, None, &RoundRefusal::NoCorner)))?;
            let shape = match (reach, now) {
                (None, _) => RoundShape::Arc,
                (Some(_), RoundShape::Arc) if kind.is_none() => {
                    return Err(bad(cmd, format!("`{id}` is an arc, which has no lead-in: give `type` curvature too")));
                }
                // The type alone leaves a round that has it as it is.
                (Some(_), RoundShape::LeadIn { .. }) if !sized => now,
                (Some(reach), _) => RoundShape::LeadIn { reach },
            };
            asked.push((id, shape));
        }
        // Two rounds on one line share its length: one that gives some up makes room for the other,
        // whichever is named first.
        let mut released = Vec::new();
        while !asked.is_empty() {
            let mut refused = None;
            let mut waiting = Vec::new();
            let count = asked.len();
            for (id, shape) in asked {
                let ci = sk.curve_index(id).ok_or_else(|| bad(cmd, format!("unknown curve `{id}`")))?;
                match sk.set_round_shape(ci, shape) {
                    Ok(gone) => released.extend(gone),
                    Err(why) => {
                        refused.get_or_insert_with(|| refusal(doc, id, Some(shape), &why));
                        waiting.push((id, shape));
                    }
                }
            }
            if let Some(why) = refused.filter(|_| waiting.len() == count) {
                return Err(bad(cmd, why));
            }
            asked = waiting;
        }
        Ok(released)
    })?;
    reply(cmd, FilletEditResult { curves: rounds, released, sketch: info, param_warnings: Vec::new() })
}

/// Why `round` does not take `shape`, in words.
fn refusal(doc: &solidcraft_doc::Document, round: &str, shape: Option<RoundShape>, why: &RoundRefusal) -> String {
    match why {
        RoundRefusal::NoCorner => format!("`{round}` does not round the corner of two straight lines, tangent to both"),
        RoundRefusal::NoRoom { needs, room } => {
            let shown = |mm: f64| length_shown(doc, mm, || format!("{mm:.3} mm"));
            let fits = match shape {
                Some(RoundShape::LeadIn { reach }) => lead_in_that_fits(reach, *needs, *room),
                _ => None,
            };
            let hint = fits.map_or_else(|| "a smaller radius would".to_string(), |lead_in| format!("`lead_in` {lead_in} or a smaller radius would"));
            format!("`{round}` has no room for that: it would need {} of a line with {} up to the corner; {hint} fit", shown(*needs), shown(*room))
        }
        RoundRefusal::Held(point) => format!("`{round}` cannot change: its point `{point}` is fixed, projected or set by an expression"),
        RoundRefusal::Constraint(id) => {
            format!("`{round}` cannot change: constraint `{id}` holds it by something the other shape does not have; delete it first")
        }
        RoundRefusal::Copied(_) => {
            format!("`{round}` belongs to a pattern or an offset, whose copies follow one shape: change it before making those")
        }
        RoundRefusal::CentreShared => format!("`{round}` cannot change: other geometry shares its centre point"),
        RoundRefusal::Shared(point) => {
            format!("`{round}` cannot change: other geometry ends at its point `{point}`, which the other shape does not have")
        }
        RoundRefusal::Sketch(e) => e.to_string(),
    }
}
