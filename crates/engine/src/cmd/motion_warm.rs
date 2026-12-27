//! Warm starts for a motion study's steps. A step is solved by following the study's driven
//! values from where the design has them (`drive_with_contact`), so a step late in a crank's
//! turn followed the whole turn again: on the Workshop radial engine that took seconds a step. A
//! copy left posed at the step before is a far shorter way: the next step follows the values from
//! there, a few degrees, and the loop solver's work (which grows with the travel) stays small.
//!
//! A warm start must give the pose the solve from the design gives. Following the driven values
//! from the design to step `n`, or from the design to step `n - 1` and on to `n`, keeps the loops
//! on the same branch, so a copy is taken up only when nothing about it could tell the two apart:
//! the same study over the same design and the same uncaptured moves, no contact sets and no
//! exploded view (both stop or carry parts by the path taken, not by the pose), a step that solved
//! cleanly (no contact, loop or budget stop, no conflict, every keyed joint moved something), the
//! keyed joints' other values still where the design has them, and the driven values nearer this
//! step's than the design's are. Anything else solves from the design, as before.

use std::collections::BTreeMap;
use std::sync::Arc;

use serde_json::{Value, json};
use solidcraft_doc::{Document, Mat};

use super::motion::{keyed, resolve_study, study_index, values_at};
use crate::Session;

/// A copy of the design left posed at a study's step, for a later step to start from
/// ([`study_step_copy`]). Made by [`warm_start_after`] from a step that solved cleanly.
#[derive(Clone, Debug)]
pub struct WarmStart {
    study: u64,
    step: f64,
    /// The design and uncaptured moves the step was solved over: a warm start is for those only.
    design: Arc<Document>,
    pending: BTreeMap<u64, Mat>,
    /// The copy as the step left it.
    posed: Arc<Document>,
    moves: BTreeMap<u64, Mat>,
    records: Vec<crate::PendingMoveRecord>,
}

impl WarmStart {
    /// The step the copy is posed at.
    pub fn step(&self) -> f64 {
        self.step
    }
}

/// The study `study` (an id or name, as `motion.play` takes it) on `s` and its driven values at
/// `step`, with the values each keyed joint has on `doc`.
fn driven(s: &Session, study: &Value, step: f64) -> Option<(u64, Vec<(u64, Vec<f64>)>, std::collections::BTreeSet<(u64, usize)>)> {
    let cmd = "motion.play";
    let i = study_index(s, &json!({ "study": study }), cmd).ok()?;
    let raw = s.doc.assembly.studies.get(i)?;
    if raw.has_model_keys() {
        return None;
    }
    let m = resolve_study(s, raw, cmd).ok()?;
    let want = values_at(s, &m, step.clamp(0.0, f64::from(m.steps)), cmd).ok()?;
    Some((m.id, want, keyed(&m)))
}

/// Whether `s` could take up a warm start at all: no contact sets, no exploded view.
fn can_warm(s: &Session) -> bool {
    !s.doc.assembly.contact_enabled && s.exploded.is_empty()
}

/// A copy of `s` to solve `step` of `study` on: `warm`'s posed copy when it may stand in for the
/// design (see the module), else a plain copy of `s`. `s` is the session the study is played on,
/// with the study made on it.
pub fn study_step_copy(s: &Session, study: &Value, step: f64, warm: Option<&WarmStart>) -> Session {
    let mut sc = s.scratch();
    let Some(w) = warm else { return sc };
    if !can_warm(s) || !Arc::ptr_eq(&w.design, &s.doc) || w.pending != s.pending_moves {
        return sc;
    }
    let Some((id, want, given)) = driven(s, study, step) else { return sc };
    if id != w.study {
        return sc;
    }
    let joint = |doc: &Document, id: u64| doc.assembly.joints.iter().find(|j| j.id == id).map(|j| j.values.clone()).unwrap_or_default();
    let (mut from_design, mut from_warm) = (0.0, 0.0);
    for (jid, q) in &want {
        let (cold, hot) = (joint(&s.doc, *jid), joint(&w.posed, *jid));
        for (i, target) in q.iter().enumerate() {
            let (c, h) = (cold.get(i).copied().unwrap_or(0.0), hot.get(i).copied().unwrap_or(0.0));
            if given.contains(&(*jid, i)) {
                from_design += (target - c).abs();
                from_warm += (target - h).abs();
            } else if (c - h).abs() > 1e-9 {
                // A value the study does not key moved with the loops: the design's own is what a
                // solve from the design starts the joint at.
                return sc;
            }
        }
    }
    if from_warm >= from_design {
        return sc;
    }
    sc.doc = w.posed.clone();
    sc.pending_moves.clone_from(&w.moves);
    sc.pending_move_records.clone_from(&w.records);
    sc
}

/// What a later step may start from after `sc` (made by [`study_step_copy`] from `s`) played
/// `step` of `study` with `reply` (`motion.play`'s): `None` unless the step solved cleanly.
pub fn warm_start_after(s: &Session, study: &Value, step: f64, sc: &Session, reply: &Value) -> Option<WarmStart> {
    let clean = reply["stopped_by_contact"].is_null()
        && reply["stopped_by_loop"].is_null()
        && reply.get("stopped_by_budget").is_none_or(Value::is_null)
        && reply["conflicts"].as_u64() == Some(0)
        && reply.get("unmoved").and_then(Value::as_array).is_none_or(Vec::is_empty);
    if !clean || !can_warm(s) || !can_warm(sc) {
        return None;
    }
    let (id, ..) = driven(s, study, step)?;
    Some(WarmStart {
        study: id,
        step,
        design: s.doc.clone(),
        pending: s.pending_moves.clone(),
        posed: sc.doc.clone(),
        moves: sc.pending_moves.clone(),
        records: sc.pending_move_records.clone(),
    })
}
