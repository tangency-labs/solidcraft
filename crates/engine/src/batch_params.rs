//! Parameter edits in a batch, rebuilt once (#5822).
//!
//! An agent often sends a batch of `parameters.change` steps, one parameter each. Every step
//! evaluates the design again, and an edit early in the timeline rebuilds nearly all of it: a
//! batch of 21 such edits ran for minutes. `parameters.change {changes}` sets several parameters
//! with one rebuild. With `coalesce_parameters`, a batch runner sends each run of consecutive
//! plain edits (a name and an expression, or `changes`) as one such step. When that combined
//! step is refused (a step makes a new parameter, which `changes` can't; an expression is
//! wrong), the runner runs the run's steps one by one as before, so a refused edit is still
//! named by its own step. Any other step (a sketch, an extrude, a rename) ends a run, so it sees
//! the design up to date. A run skips the states between its edits: an edit refused on its own
//! can go through together with the run's later edits.

use serde_json::{Map, Value, json};

/// How a batch's steps run.
#[derive(Clone, Debug, PartialEq)]
pub enum BatchRun {
    /// One step as it is (its index).
    Step(usize),
    /// Consecutive plain parameter edits (their indices, at least two) as one
    /// `parameters.change {changes}`: the parameters and expressions they set, the later of two
    /// for one parameter.
    Params { steps: Vec<usize>, changes: Map<String, Value> },
}

/// A step's command id (`command`, or `id` as the control channel also takes).
fn command(step: &Value) -> Option<&str> {
    step.get("command").or_else(|| step.get("id")).and_then(Value::as_str)
}

/// Whether `id` is on the strict positive list of commands whose rebuilds `coalesce_edits` may
/// defer to the next deferrable edit (`parameters.change`, `timeline.edit`, `timeline.delete`).
/// Everything else (reads, measures, inspections, picks, feature creation, sketch commands,
/// renames, checkpoints…) forces an immediate rebuild before it runs, but for a run of sketch
/// moves ([`evaluate_together`]).
pub fn is_coalesced_edit_command(id: Option<&str>) -> bool {
    id.and_then(crate::find_command).is_some_and(|spec| matches!(spec.id, "parameters.change" | "timeline.edit" | "timeline.delete"))
}

/// Whether a batch's step leaves the design for the one after it (each its command and parameters)
/// to evaluate: the two are edits of one run ([`evaluate_together`]), or with `coalesce_edits` both
/// are on the strict positive list ([`is_coalesced_edit_command`]).
pub fn defers_to_next(step: (&str, &Value), next: (&str, &Value), coalesce_edits: bool) -> bool {
    evaluate_together(step, next) || (coalesce_edits && [step, next].iter().all(|(id, _)| is_coalesced_edit_command(Some(id))))
}

/// [`defers_to_next`] for step `i` of `steps` and step `i + 1`.
pub fn defers_to_next_edit(steps: &[Value], i: usize, coalesce_edits: bool) -> bool {
    let edit = |i: usize| {
        let step = steps.get(i)?;
        Some((command(step)?, step.get("params").unwrap_or(&Value::Null)))
    };
    edit(i).zip(edit(i + 1)).is_some_and(|(step, next)| defers_to_next(step, next, coalesce_edits))
}

/// The edits a batch evaluates once for a run of them ([`crate::Session::set_defer_edit_refreshes`]).
#[derive(Clone, Copy, PartialEq)]
enum EditRun {
    /// `timeline.edit` steps.
    Timeline,
    /// Moves of points of sketches the steps name (#39688).
    SketchMoves,
}

fn edit_run(id: &str, params: &Value) -> Option<EditRun> {
    match crate::find_command(id)?.id {
        "timeline.edit" => Some(EditRun::Timeline),
        "sketch.move_point" | "sketch.move_points" if params.get("sketch").is_some_and(|s| !s.is_null()) => Some(EditRun::SketchMoves),
        _ => None,
    }
}

/// Whether a batch's step and the one after it (each its command and parameters) are edits of one
/// run, so that the first leaves the design for the last of the run to evaluate.
pub fn evaluate_together(step: (&str, &Value), next: (&str, &Value)) -> bool {
    edit_run(step.0, step.1).is_some_and(|run| edit_run(next.0, next.1) == Some(run))
}

/// [`evaluate_together`] for a run of moves of sketch points: a host that runs its steps one by one
/// (a script, a batch without `rollback`, a background tab's batch) evaluates each of them.
pub fn moves_together(step: (&str, &Value), next: (&str, &Value)) -> bool {
    [step, next].iter().all(|(id, params)| edit_run(id, params) == Some(EditRun::SketchMoves))
}

/// The parameters a plain `parameters.change` step sets, with their expressions: `{name,
/// expression}` (or `value`), or `{changes}`. `None` for any other step or form (a rename, a
/// unit, a comment, a deletion), which then runs as it is.
fn plain_edit(step: &Value) -> Option<Map<String, Value>> {
    if command(step)? != "parameters.change" {
        return None;
    }
    let p = step.get("params")?.as_object()?;
    let expression = |v: &Value| matches!(v, Value::Number(_) | Value::String(_));
    if let Some(changes) = p.get("changes") {
        let changes = changes.as_object().filter(|c| !c.is_empty() && c.values().all(expression))?;
        return (p.len() == 1).then(|| changes.clone());
    }
    let name = p.get("name")?.as_str()?.trim();
    let e = p.get("expression").or_else(|| p.get("value")).filter(|e| expression(e))?;
    let plain = p.keys().all(|k| matches!(k.as_str(), "name" | "expression" | "value")) && !name.is_empty();
    plain.then(|| Map::from_iter([(name.to_string(), e.clone())]))
}

/// How `steps` run: each on its own, or with `coalesce` each run of two or more consecutive
/// plain parameter edits as one.
pub fn plan(steps: &[Value], coalesce: bool) -> Vec<BatchRun> {
    let mut out = Vec::new();
    let mut run: Vec<(usize, Map<String, Value>)> = Vec::new();
    let flush = |run: &mut Vec<(usize, Map<String, Value>)>, out: &mut Vec<BatchRun>| match run.len() {
        0 => {}
        1 => out.extend(run.drain(..).map(|(i, _)| BatchRun::Step(i))),
        _ => {
            let mut changes = Map::new();
            let mut indices = Vec::with_capacity(run.len());
            for (i, edit) in run.drain(..) {
                indices.push(i);
                // A later edit of a parameter replaces an earlier one, as it would have.
                for (name, e) in edit {
                    changes.remove(&name);
                    changes.insert(name, e);
                }
            }
            out.push(BatchRun::Params { steps: indices, changes });
        }
    };
    for (i, step) in steps.iter().enumerate() {
        match plain_edit(step).filter(|_| coalesce) {
            Some(edit) => run.push((i, edit)),
            None => {
                flush(&mut run, &mut out);
                out.push(BatchRun::Step(i));
            }
        }
    }
    flush(&mut run, &mut out);
    out
}

/// The combined step: `parameters.change {changes}`.
pub fn combined_params(changes: &Map<String, Value>) -> Value {
    json!({"changes": changes})
}

/// Walk `steps` under [`plan`] for an off-thread computed batch: a coalesced `parameters.change`
/// run falls back to its individual steps on error so the failing step is named. Returns the
/// first failing `(index, raw_command, error)`. A batch in place has a loop of its own, which can
/// leave a run of edits to one rebuild (`coalesce_edits`).
#[allow(clippy::too_many_arguments)]
pub fn run_planned<C, T>(
    ctx: &mut C,
    steps: &[Value],
    coalesce: bool,
    mut on_step_start: impl FnMut(&mut C, usize),
    mut run_combined: impl FnMut(&mut C, &[usize], &Map<String, Value>) -> Result<T, ()>,
    mut on_combined: impl FnMut(&mut C, &[usize], T),
    mut run_step: impl FnMut(&mut C, usize, Option<&str>, &Value) -> Result<T, String>,
    mut on_step: impl FnMut(&mut C, usize, T),
) -> Option<(usize, Option<String>, String)> {
    for run_of in plan(steps, coalesce) {
        let singles = match run_of {
            BatchRun::Step(i) => vec![i],
            BatchRun::Params { steps: indices, changes } => {
                if let Some(&first) = indices.first() {
                    on_step_start(ctx, first);
                }
                match run_combined(ctx, &indices, &changes) {
                    Ok(done) => {
                        on_combined(ctx, &indices, done);
                        continue;
                    }
                    Err(()) => indices,
                }
            }
        };
        for i in singles {
            on_step_start(ctx, i);
            let Some(step) = steps.get(i) else { continue };
            let cmd_raw = command(step);
            match run_step(ctx, i, cmd_raw, step) {
                Ok(done) => on_step(ctx, i, done),
                Err(err) => return Some((i, cmd_raw.map(str::to_owned), err)),
            }
        }
    }
    None
}

/// Each step's result from the combined step's `result`: what it set, the value now, and what
/// the one rebuild did (`coalesced`: how many steps it took). In the steps' order.
pub fn step_results(steps: &[Value], indices: &[usize], result: &Value) -> Vec<Value> {
    let changed = result.get("changed").and_then(Value::as_object);
    indices
        .iter()
        .map(|i| {
            let set = steps.get(*i).and_then(plain_edit).unwrap_or_default();
            let values: Map<String, Value> =
                set.keys().map(|n| (n.clone(), changed.and_then(|c| c.get(n)).cloned().unwrap_or(Value::Null))).collect();
            let mut r = json!({
                "changed": values,
                "coalesced": indices.len(),
                "recomputed": result.get("recomputed").cloned().unwrap_or(Value::Null),
                "restored": result.get("restored").cloned().unwrap_or(Value::Null),
                "errors": result.get("errors").cloned().unwrap_or(Value::Null),
            });
            // The features whose warning the run changed and the sketches whose corners it turned
            // over, as the combined step lists them.
            for key in ["warnings", "sketch_notes"] {
                if let (Some(v), Some(o)) = (result.get(key), r.as_object_mut()) {
                    o.insert(key.into(), v.clone());
                }
            }
            // So with what went with a sketch pattern's copies (#39672).
            if let (Some(lost), Some(o)) = (result.get("lost_with_copies"), r.as_object_mut()) {
                o.insert("lost_with_copies".into(), lost.clone());
            }
            // A one-parameter step answers as `parameters.change {name, expression}` does.
            if let (Some((name, e)), 1) = (set.iter().next(), set.len())
                && let Some(o) = r.as_object_mut()
            {
                o.insert("name".into(), json!(name));
                o.insert("expression".into(), e.clone());
                o.insert("value".into(), values.get(name).cloned().unwrap_or(Value::Null));
            }
            r
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn edit(name: &str, e: Value) -> Value {
        json!({"command": "parameters.change", "params": {"name": name, "expression": e}})
    }

    #[test]
    fn runs_of_plain_edits_join_and_anything_else_ends_them() {
        let steps = vec![
            edit("a", json!("2 mm")),
            edit("b", json!(3)),
            json!({"command": "solid.box", "params": {"length": 1, "width": 1, "height": 1}}),
            edit("c", json!("4")),
            json!({"id": "parameters.change", "params": {"changes": {"d": "5", "a": "6 mm"}}}),
            edit("a", json!("7 mm")),
            json!({"command": "parameters.change", "params": {"name": "e", "new_name": "f"}}),
            edit("g", json!("1")),
        ];
        let got = plan(&steps, true);
        let mut changes = Map::new();
        changes.insert("c".into(), json!("4"));
        changes.insert("d".into(), json!("5"));
        changes.insert("a".into(), json!("7 mm"));
        let mut first = Map::new();
        first.insert("a".into(), json!("2 mm"));
        first.insert("b".into(), json!(3));
        assert_eq!(
            got,
            vec![
                BatchRun::Params { steps: vec![0, 1], changes: first },
                BatchRun::Step(2),
                BatchRun::Params { steps: vec![3, 4, 5], changes },
                BatchRun::Step(6),
                BatchRun::Step(7),
            ]
        );
        // Off (the default): every step on its own.
        assert_eq!(plan(&steps, false), (0..steps.len()).map(BatchRun::Step).collect::<Vec<_>>());
    }

    /// #39688: moves of sketch points that name their sketch join in a run, `timeline.edit` steps in
    /// another, and nothing else does.
    #[test]
    fn edits_of_one_kind_are_evaluated_together() {
        let named = json!({"sketch": "Base", "moves": [{"near": [0, 0], "to": [1, 0]}]});
        let open = json!({"sketch": null, "moves": [{"near": [0, 0], "to": [1, 0]}]});
        let edit = json!({"feature": 1, "set": {"height": "2"}});
        let (points, point, timeline) = ("sketch.move_points", "sketch.move_point", "timeline.edit");
        assert!(evaluate_together((points, &named), (points, &named)));
        assert!(evaluate_together((point, &named), (points, &named)));
        assert!(evaluate_together((timeline, &edit), (timeline, &edit)));
        assert!(moves_together((point, &named), (points, &named)));
        assert!(!moves_together((timeline, &edit), (timeline, &edit)));
        assert!(!moves_together((points, &named), (points, &open)));
        assert!(!evaluate_together((points, &named), (points, &open)));
        assert!(!evaluate_together((points, &open), (points, &named)));
        assert!(!evaluate_together((points, &named), (timeline, &edit)));
        assert!(!evaluate_together((timeline, &edit), (points, &named)));
        assert!(!evaluate_together((points, &named), ("inspect.measure", &Value::Null)));
        assert!(!evaluate_together(("no.such_command", &named), ("no.such_command", &named)));
    }

    #[test]
    fn edits_with_more_than_a_name_and_an_expression_run_as_they_are() {
        for params in [
            json!({"name": "a", "expression": "1", "unit": "mm"}),
            json!({"name": "a", "expression": "1", "comment": "x"}),
            json!({"name": "a", "expression": [1]}),
            json!({"delete": "a"}),
            json!({"changes": {}}),
            json!({"changes": {"a": "1"}, "unit": "mm"}),
            json!({"name": " ", "expression": "1"}),
        ] {
            let steps = vec![edit("b", json!("1")), json!({"command": "parameters.change", "params": params}), edit("c", json!("1"))];
            assert_eq!(plan(&steps, true), vec![BatchRun::Step(0), BatchRun::Step(1), BatchRun::Step(2)], "{params}");
        }
    }

    #[test]
    fn each_step_gets_its_own_result() {
        let steps = vec![edit("a", json!("2 mm")), json!({"command": "parameters.change", "params": {"changes": {"b": "3", "c": "4"}}})];
        let warnings = json!([{"feature": "Extrude1", "warning": null}]);
        let notes = json!(["sketch `Profile`: a corner turned"]);
        let changed = json!({"a": 2.0, "b": 3.0, "c": 4.0});
        let result = json!({"changed": changed, "recomputed": 5, "restored": 0, "errors": [], "warnings": warnings, "sketch_notes": notes});
        let rows = step_results(&steps, &[0, 1], &result);
        assert!(rows.iter().all(|r| r["warnings"] == warnings && r["sketch_notes"] == notes), "{rows:?}");
        assert_eq!(rows[0]["name"], "a");
        assert_eq!(rows[0]["value"], 2.0);
        assert_eq!(rows[0]["coalesced"], 2);
        assert_eq!(rows[1]["changed"], json!({"b": 3.0, "c": 4.0}));
        assert_eq!(rows[1]["recomputed"], 5);
        assert!(rows[1].get("name").is_none());
        assert!(rows.iter().all(|r| r.get("lost_with_copies").is_none()));
        // What went with a sketch pattern's copies is said too (#39672).
        let mut lost = result;
        lost["lost_with_copies"] = json!([{"sketch": "Holes", "constraint": "k9", "type": "Coincident"}]);
        let rows = step_results(&steps, &[0, 1], &lost);
        assert!(rows.iter().all(|r| r["lost_with_copies"] == lost["lost_with_copies"]), "{rows:?}");
    }

    #[test]
    fn coalesce_edits_positive_list_defers_only_allowed_commands() {
        let steps = vec![
            json!({"command": "parameters.change", "params": {"name": "a", "expression": "10"}}),
            json!({"command": "timeline.edit", "params": {"feature": 1, "set": {"height": "12"}}}),
            json!({"command": "timeline.delete", "params": {"feature": 2}}),
            json!({"command": "inspect.measure", "params": {}}),
            json!({"command": "parameters.add", "params": {"name": "b", "expression": "5"}}),
            json!({"command": "timeline.rename", "params": {"feature": 1, "name": "Renamed"}}),
            json!({"command": "solid.box", "params": {"length": 1, "width": 1, "height": 1}}),
            json!({"command": "sketch.line", "params": {"from": [0, 0], "to": [1, 0]}}),
            json!({"command": "selection.delete", "params": {}}),
        ];
        // With coalesce_edits: true, consecutive positive-list edits defer up to the first reading.
        assert!(defers_to_next_edit(&steps, 0, true));
        assert!(defers_to_next_edit(&steps, 1, true));
        assert!(!defers_to_next_edit(&steps, 2, true), "must rebuild before inspect.measure");
        for i in 3..steps.len() {
            assert!(!defers_to_next_edit(&steps, i, true), "step {i} must not defer");
        }
        // With coalesce_edits: false (default), param -> edit does not defer.
        assert!(!defers_to_next_edit(&steps, 0, false));
        assert!(!defers_to_next_edit(&steps, 1, false));
    }
}
