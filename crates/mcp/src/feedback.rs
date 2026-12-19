//! What a tool call did to the design, and what changed in it between two calls, told back to the
//! agent with the call's result (docs/mcp.md, "Design feedback").
//!
//! Off unless [`crate::Options::design_feedback`] is on. Then the server reads `model.health`
//! before and after each tool call. Comparing the two says which
//! features the call broke or mended and which warnings it raised; comparing
//! the reading before a call with the one after the previous call says whether someone else (the
//! person at the app, or another client) changed the design in between, and how. When there is
//! anything to tell, the result gets one more text block: `Design feedback:` and a JSON object.

use std::collections::BTreeMap;

use serde_json::{Map, Value, json};

use crate::backend::Backend;

/// The first words of the feedback block, so an agent (and a test) can find it.
pub const PREFIX: &str = "Design feedback: ";

/// Most features listed under one heading (the count says how many there are).
const MAX_LISTED: usize = 20;

/// One `model.health` reading.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Health {
    /// The open design (`document.revision`'s id): another one means another design was opened.
    document_id: String,
    features: u64,
    /// By feature id: (name, message).
    errors: BTreeMap<u64, (String, String)>,
    warnings: BTreeMap<u64, (String, String)>,
    parameter_errors: BTreeMap<String, String>,
    undo: Vec<String>,
    undo_depth: u64,
    redo_depth: u64,
    path: Option<String>,
}

impl Health {
    fn read(b: &mut dyn Backend) -> Option<Health> {
        let v = b.call("engine.execute", json!({"command": "model.health", "params": {}})).ok()?;
        let messages = |key: &str, field: &str| -> BTreeMap<u64, (String, String)> {
            v[key]
                .as_array()
                .map(|a| {
                    a.iter()
                        .filter_map(|e| {
                            let id = e["feature"].as_u64()?;
                            Some((id, (e["name"].as_str().unwrap_or_default().to_string(), e[field].as_str().unwrap_or_default().to_string())))
                        })
                        .collect()
                })
                .unwrap_or_default()
        };
        Some(Health {
            document_id: v["document_id"].as_str().unwrap_or_default().to_string(),
            features: v["features"].as_u64()?,
            errors: messages("errors", "error"),
            warnings: messages("warnings", "warning"),
            parameter_errors: v["parameter_errors"]
                .as_object()
                .map(|o| o.iter().map(|(k, w)| (k.clone(), w.as_str().unwrap_or_default().to_string())).collect())
                .unwrap_or_default(),
            undo: v["undo"].as_array().map(|a| a.iter().filter_map(|l| l.as_str().map(str::to_string)).collect()).unwrap_or_default(),
            undo_depth: v["undo_depth"].as_u64().unwrap_or(0),
            redo_depth: v["redo_depth"].as_u64().unwrap_or(0),
            path: v["path"].as_str().map(str::to_string),
        })
    }
}

/// Features as `[{feature, name, error|warning}]`, at most [`MAX_LISTED`].
fn listed(m: &BTreeMap<u64, (String, String)>, ids: impl Iterator<Item = u64>, field: &str) -> Value {
    Value::Array(ids.filter_map(|id| m.get(&id).map(|(name, msg)| json!({"feature": id, "name": name, field: msg}))).take(MAX_LISTED).collect())
}

impl Health {
    /// The design itself changed between the two readings: its history moved, another design
    /// was opened, or features came, went, broke or mended. (`model.health`'s `revision` also
    /// moves when only the view changes, a body hidden say, so it is not used.)
    fn differs(&self, b: &Health) -> bool {
        let Health { document_id, features, errors, warnings, parameter_errors, undo, undo_depth, redo_depth, path } = self;
        *document_id != b.document_id
            || *features != b.features
            || *errors != b.errors
            || *warnings != b.warnings
            || *parameter_errors != b.parameter_errors
            || *undo != b.undo
            || *undo_depth != b.undo_depth
            || *redo_depth != b.redo_depth
            || *path != b.path
    }
}

/// What changed from `a` to `b` in the features' errors and warnings and in the parameters.
fn changes(a: &Health, b: &Health, out: &mut Map<String, Value>) {
    let new = |x: &BTreeMap<u64, (String, String)>, y: &BTreeMap<u64, (String, String)>| -> Vec<u64> {
        y.iter().filter(|(id, m)| x.get(id) != Some(m)).map(|(id, _)| *id).collect()
    };
    let new_errors = new(&a.errors, &b.errors);
    if !new_errors.is_empty() {
        out.insert("new_errors".into(), listed(&b.errors, new_errors.into_iter(), "error"));
    }
    let fixed: Vec<Value> = a.errors.iter().filter(|(id, _)| !b.errors.contains_key(id)).take(MAX_LISTED).map(|(_, (name, _))| json!(name)).collect();
    if !fixed.is_empty() {
        out.insert("fixed".into(), Value::Array(fixed));
    }
    let new_warnings = new(&a.warnings, &b.warnings);
    if !new_warnings.is_empty() {
        out.insert("new_warnings".into(), listed(&b.warnings, new_warnings.into_iter(), "warning"));
    }
    let params: Map<String, Value> =
        b.parameter_errors.iter().filter(|(k, w)| a.parameter_errors.get(*k) != Some(*w)).map(|(k, w)| (k.clone(), json!(w))).collect();
    if !params.is_empty() {
        out.insert("parameter_errors".into(), Value::Object(params));
    }
}

/// The feedback for one call, from the readings after the previous call (`last`), before this
/// one (`pre`) and after it (`post`). `None` when there is nothing to tell.
pub(crate) fn report(last: Option<&Health>, pre: &Health, post: &Health) -> Option<Value> {
    let mut out = Map::new();
    match last {
        // Someone else changed the design since the agent's last call.
        Some(last) if last.differs(pre) => {
            let mut outside = Map::new();
            if last.document_id != pre.document_id || last.path != pre.path {
                // Another design: what fails in it, not a comparison with the one before.
                outside.insert("opened".into(), json!(pre.path));
                if !pre.errors.is_empty() {
                    outside.insert("failing_features".into(), listed(&pre.errors, pre.errors.keys().copied(), "error"));
                }
            } else {
                if pre.undo_depth > last.undo_depth {
                    let n = usize::try_from(pre.undo_depth - last.undo_depth).unwrap_or(usize::MAX).min(pre.undo.len());
                    outside.insert("done".into(), json!(pre.undo.iter().skip(pre.undo.len() - n).collect::<Vec<_>>()));
                } else if pre.undo_depth < last.undo_depth {
                    outside.insert("undone".into(), json!(last.undo_depth - pre.undo_depth));
                }
                if pre.redo_depth < last.redo_depth && pre.undo_depth > last.undo_depth {
                    outside.insert("redone".into(), json!(last.redo_depth - pre.redo_depth));
                }
                changes(last, pre, &mut outside);
            }
            outside.insert(
                "note".into(),
                json!("the design changed outside your calls (in the app, or by another client) since your last call; inspect it before relying on what you knew"),
            );
            out.insert("changed_since_your_last_call".into(), Value::Object(outside));
        }
        Some(_) => {}
        // The first call: say what is already broken.
        None if !pre.errors.is_empty() => {
            out.insert("failing_features".into(), listed(&pre.errors, pre.errors.keys().copied(), "error"));
        }
        None => {}
    }
    if pre.differs(post) {
        out.insert("features".into(), json!(post.features));
        changes(pre, post, &mut out);
        if !post.errors.is_empty() {
            out.insert("failing".into(), json!(post.errors.len()));
        }
    }
    (!out.is_empty()).then_some(Value::Object(out))
}

/// What one session keeps between calls: the reading after the agent's last call, and whether
/// the agent has been told what the block is.
#[derive(Default)]
pub(crate) struct Feedback {
    last: Option<Health>,
    /// The server's instructions, or an earlier block, said what the block holds.
    explained: bool,
}

impl Feedback {
    /// The server's instructions describe the block, so it needs no explaining.
    pub(crate) fn explained(&mut self) {
        self.explained = true;
    }

    /// The reading before a call; `None` from a backend without `model.health` (an app from
    /// before it) or one that cannot be reached, and the call then gets no block.
    pub(crate) fn before(&mut self, b: &mut dyn Backend) -> Option<Health> {
        let pre = Health::read(b);
        if pre.is_none() {
            self.last = None;
        }
        pre
    }

    /// After the call: add the block to `result` when there is something to tell. `done`: the
    /// call ran to its end (not cancelled, not still running in the app), so the design it left
    /// can be read.
    pub(crate) fn after(&mut self, b: &mut dyn Backend, pre: Health, done: bool, result: &mut Value) {
        let post = if done { Health::read(b) } else { None };
        let Some(post) = post else {
            // The next call compares with nothing rather than with a design read mid-call.
            self.last = None;
            return;
        };
        if let Some(mut fb) = report(self.last.as_ref(), &pre, &post)
            && let Some(content) = result.get_mut("content").and_then(Value::as_array_mut)
        {
            if !self.explained
                && let Some(o) = fb.as_object_mut()
            {
                o.insert("about".into(), json!(ABOUT));
                self.explained = true;
            }
            content.push(json!({"type": "text", "text": format!("{PREFIX}{fb}")}));
        }
        self.last = Some(post);
    }
}

/// What the block holds, for the server's instructions and, when they did not say it (design
/// feedback turned on in the app after the agent connected), the first block.
pub(crate) const ABOUT: &str = "A result may end with a \"Design feedback:\" block: features the call broke (new_errors) \
or mended (fixed), new warnings, and changed_since_your_last_call when the person at the app (or another client) changed the \
design between your calls; act on it before going on.";

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::panic)]
    use super::*;

    /// A reading with `steps` undo steps.
    fn health(steps: u64) -> Health {
        Health { features: 3, undo_depth: steps, ..Default::default() }
    }

    #[test]
    fn nothing_to_tell_when_nothing_changed() {
        let h = health(4);
        assert_eq!(report(Some(&h), &h, &h), None);
        assert_eq!(report(None, &h, &h), None);
    }

    #[test]
    fn a_change_reports_what_it_broke_and_mended() {
        let mut pre = health(4);
        pre.errors.insert(2, ("Fillet1".into(), "the radius is too big".into()));
        let mut post = health(5);
        post.errors.insert(3, ("Shell1".into(), "the wall is too thick".into()));
        post.warnings.insert(1, ("Extrude1".into(), "the profile is open".into()));
        let r = report(Some(&pre), &pre, &post).unwrap();
        assert_eq!(r["features"], 3);
        assert_eq!(r["new_errors"], json!([{"feature": 3, "name": "Shell1", "error": "the wall is too thick"}]));
        assert_eq!(r["fixed"], json!(["Fillet1"]));
        assert_eq!(r["new_warnings"][0]["name"], "Extrude1");
        assert_eq!(r["failing"], 1);
        assert!(r.get("changed_since_your_last_call").is_none(), "{r}");
    }

    #[test]
    fn a_change_between_calls_is_reported_as_someone_elses() {
        let mut last = health(1);
        last.undo = vec!["Box".into()];
        let mut pre = health(3);
        pre.undo = vec!["Box".into(), "Extrude".into(), "Fillet".into()];
        pre.errors.insert(7, ("Fillet1".into(), "no edge".into()));
        let r = report(Some(&last), &pre, &pre).unwrap();
        let outside = &r["changed_since_your_last_call"];
        assert_eq!(outside["done"], json!(["Extrude", "Fillet"]));
        assert_eq!(outside["new_errors"][0]["name"], "Fillet1");
        assert!(r.get("features").is_none(), "this call changed nothing: {r}");
        // Undone in the app.
        let undone = health(0);
        assert_eq!(report(Some(&last), &undone, &undone).unwrap()["changed_since_your_last_call"]["undone"], 1);
    }

    #[test]
    fn opening_another_design_is_reported() {
        let last = Health { document_id: "a".into(), ..health(2) };
        let mut pre = Health { document_id: "b".into(), path: Some("/d/other.solidcraft".into()), ..health(0) };
        pre.errors.insert(4, ("Shell1".into(), "the wall is too thick".into()));
        let r = report(Some(&last), &pre, &pre).unwrap();
        let outside = &r["changed_since_your_last_call"];
        assert_eq!(outside["opened"], "/d/other.solidcraft");
        assert_eq!(outside["failing_features"][0]["name"], "Shell1");
        assert!(outside.get("undone").is_none() && outside.get("new_errors").is_none(), "{r}");
    }

    #[test]
    fn the_first_call_names_the_features_already_failing() {
        let mut pre = health(1);
        pre.errors.insert(5, ("Loft1".into(), "the sections cross".into()));
        let r = report(None, &pre, &pre).unwrap();
        assert_eq!(r["failing_features"][0]["name"], "Loft1");
    }
}
