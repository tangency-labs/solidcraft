//! Solids a script or a batch adds one after another, evaluated together before the first (#17793).
//!
//! Each command evaluates the design when it is done, so a thousand holes drilled by a thousand
//! commands evaluated a thousand designs. The features of cuts and joins in a row can be made in
//! one kernel operation where they do not touch ([`solidcraft_doc::Model::evaluate`]), but only
//! where the design has all of them. So a copy of the session takes the commands first without
//! evaluating anything, evaluates the design they leave once, and offers the results
//! ([`Session::prime_also`]): each command then runs as always and finds its feature's result.
//! One the copy did not foresee, or whose design came out otherwise, is evaluated as always.

use serde_json::Value;

use crate::{Evaluated, Session, find_command};

/// The fewest commands worth a copy, and the most evaluated before the first of them runs.
const LEAST: usize = 8;
const MOST: usize = 512;

/// The commands of a run evaluated ahead so far.
#[derive(Default)]
pub(crate) struct SolidsAhead {
    /// The command after the last one evaluated ahead.
    until: usize,
    /// How many models were offered to the session before ([`solidcraft_doc::Model::primed_count`]).
    offered: Option<usize>,
}

impl SolidsAhead {
    /// Before command `i` of a run runs on `session`: evaluates it and those after it ahead, where
    /// they are such solids. `step` gives a command's id and parameters.
    pub(crate) fn before(&mut self, session: &mut Session, i: usize, step: impl Fn(usize) -> Option<(String, Value)>) {
        if i < self.until {
            return;
        }
        self.end(session);
        // A host's check may count the commands it is asked about: it is asked once for each.
        if session.command_check.is_some() {
            return;
        }
        let steps: Vec<(String, Value)> =
            (i..i.saturating_add(MOST)).map_while(&step).take_while(|(id, params)| is_plain_solid(id, params)).collect();
        if steps.len() < LEAST {
            return;
        }
        let (made, evaluated) = session.evaluated_together(&steps);
        self.until = i.saturating_add(made);
        if let Some(evaluated) = evaluated {
            let count = session.model.primed_count();
            self.offered = Some(count);
            session.prime_also(&evaluated);
            // Offers of someone else, that may end sooner, keep each command evaluating again.
            if session.solids_offered == count {
                session.solids_offered = session.model.primed_count();
            }
        }
    }

    /// The run is over: nothing is offered any more.
    pub(crate) fn end(&mut self, session: &mut Session) {
        if let Some(count) = self.offered.take() {
            session.model.unprime_after(count);
            session.solids_offered = session.solids_offered.min(count);
        }
    }
}

/// Whether a command adds a box or a cylinder to a body or takes it away, and reads nothing of the
/// model for it.
fn is_plain_solid(id: &str, params: &Value) -> bool {
    let known: &[&str] = match find_command(id).map(|spec| spec.id) {
        Some("solid.box") => &["corner", "center", "length", "width", "height", "operation", "targets", "name"],
        Some("solid.cylinder") => &["base", "axis", "radius", "diameter", "height", "operation", "targets", "name"],
        _ => return false,
    };
    let Some(params) = params.as_object() else { return false };
    params.get("operation").and_then(Value::as_str).is_some_and(|op| ["cut", "join"].contains(&op))
        && params.keys().all(|k| known.contains(&k.as_str()))
}

impl Session {
    /// How many of `steps` a copy of this session takes, and the model of the design it has then.
    fn evaluated_together(&self, steps: &[(String, Value)]) -> (usize, Option<Evaluated>) {
        let mut copy = self.scratch();
        copy.plugin_state.defer_user_settings();
        copy.construct_only = true;
        copy.hold_refreshes = true;
        let made = steps.iter().take_while(|(id, params)| copy.execute(id, params).is_ok()).count();
        copy.construct_only = false;
        copy.hold_refreshes = false;
        if made < LEAST {
            // (the one it stopped at runs on its own, and says what is wrong)
            return (made, None);
        }
        copy.refresh();
        (made, Some(Evaluated(copy.model)))
    }
}
