//! Which timeline features built each body (#11945): the data behind `model.body_features` and
//! the Browser's optional features-under-bodies tree.

use std::collections::{BTreeMap, HashMap, HashSet};

use serde_json::Value;
use solidcraft_doc::ModelState;
use solidcraft_doc::kernel::Body;

use crate::params::{bad, str_};
use crate::schema::inspect::{BodyFeature, BodyFeatures, ModelBodyFeatures};
use crate::{Result, Session};

impl Session {
    /// The features that built each body of the evaluated model, by the body's model name, in
    /// timeline order: the feature that created it, every later feature that changed its
    /// geometry, and the features of the bodies a feature consumed while it made or changed this
    /// one (a Combine's tools, a body joined in). A piece a cut split off keeps the features of
    /// the body it was cut from. Features behind the history marker, which built nothing yet,
    /// are not listed.
    ///
    /// Decided on exact body identity (a body a feature passed through unchanged is the same
    /// record), never on a mesh.
    pub fn body_features(&self) -> BTreeMap<String, Vec<u64>> {
        let order: HashMap<u64, usize> = self.doc.features.iter().enumerate().map(|(i, f)| (f.id, i)).collect();
        // Each body before the feature being looked at: its creator and its features. Kept from
        // one feature to the next and changed only where a body changed: most features change one
        // body, and copying every body's entry at every feature cost features × bodies (a quarter
        // of a second at 1,500 features and 743 bodies, #33250). Which bodies those are is kept
        // from one command to the next (#24011).
        let mut before: HashMap<&str, (u64, Vec<u64>)> = HashMap::new();
        let mut changed: Vec<(&str, (u64, Vec<u64>))> = Vec::new();
        for (r, step) in self.model.results.iter().zip(self.model.body_steps()) {
            let id = r.id;
            // What the feature consumed: bodies there before and gone after.
            let consumed: Vec<u64> =
                step.gone.iter().filter_map(|name| before.get(name.as_str())).flat_map(|(_, list)| list.iter().copied()).collect();
            // Every entry is worked out from the bodies before this feature, then applied.
            changed.clear();
            for b in step.changed.iter().filter_map(|&i| r.state.bodies.get(i)) {
                let list = match before.get(b.name.as_str()) {
                    // Changed: it keeps what built it so far.
                    Some((creator, list)) if *creator == b.feature => touched(list.clone(), &consumed, id, &order),
                    // Made by this feature.
                    _ if b.feature == id => touched(Vec::new(), &consumed, id, &order),
                    // A piece of a body made earlier (a split): what built the bodies of its creator.
                    _ => {
                        let inherited =
                            before.values().filter(|(creator, _)| *creator == b.feature).flat_map(|(_, list)| list.iter().copied()).collect();
                        touched(inherited, &consumed, id, &order)
                    }
                };
                changed.push((&b.name, (b.feature, list)));
            }
            for name in &step.gone {
                before.remove(name.as_str());
            }
            before.extend(changed.drain(..));
        }
        // The model as it stands (a sketch shown live keeps its last results).
        self.model
            .state()
            .bodies
            .iter()
            .map(|b| (b.name.clone(), before.get(b.name.as_str()).map(|(_, list)| list.clone()).unwrap_or_else(|| vec![b.feature])))
            .collect()
    }

    /// What feature `id` did to the bodies: the model `after` it against the model `before` it,
    /// by body name and exact body identity, never a mesh. The creating commands' reply and
    /// `timeline.inspect` both read it. A body is created when `id` made it or its name is new (a
    /// piece a cut left keeps its body's feature), changed when it was there and is not the same
    /// record, and removed when it is gone. With `existing` (a feature built again by an edit),
    /// the feature's own bodies count as created only when new, and a B-rep built again equal to
    /// the one before is unchanged.
    pub(crate) fn body_changes(id: u64, before: &ModelState, after: &ModelState, existing: bool) -> BodyChanges {
        Self::body_changes_by(id, before, after, existing, existing)
    }

    /// [`Session::body_changes`] of states that may come from different builds: a B-rep equal to
    /// the one before is unchanged even when it is another record. `timeline.inspect` reads this,
    /// since on a reopened design a feature's saved state can hold its own copy of a body an
    /// earlier feature built again, which is no change of that feature's (#33876).
    pub(crate) fn body_changes_read(id: u64, before: &ModelState, after: &ModelState) -> BodyChanges {
        Self::body_changes_by(id, before, after, false, true)
    }

    /// With `by_content`, a B-rep equal to the one before is unchanged though it is another record.
    fn body_changes_by(id: u64, before: &ModelState, after: &ModelState, existing: bool, by_content: bool) -> BodyChanges {
        let old: HashMap<&str, &Body> = before.bodies.iter().map(|b| (b.name.as_str(), &b.body)).collect();
        let now: HashSet<&str> = after.bodies.iter().map(|b| b.name.as_str()).collect();
        let differs = |o: &Body, b: &Body| !o.same(b) && !(by_content && !o.is_mesh() && !b.is_mesh() && o.same_content(b));
        BodyChanges {
            created: after
                .bodies
                .iter()
                .filter(|b| (b.feature == id && !existing) || !old.contains_key(b.name.as_str()))
                .map(|b| b.name.clone())
                .collect(),
            changed: after
                .bodies
                .iter()
                .filter(|b| (b.feature != id || existing) && old.get(b.name.as_str()).is_some_and(|o| differs(o, &b.body)))
                .map(|b| b.name.clone())
                .collect(),
            removed: before.bodies.iter().filter(|b| !now.contains(b.name.as_str())).map(|b| b.name.clone()).collect(),
        }
    }
}

/// The bodies a feature created, changed and removed, by model name ([`Session::body_changes`]).
#[derive(Debug, Default)]
pub(crate) struct BodyChanges {
    pub created: Vec<String>,
    pub changed: Vec<String>,
    pub removed: Vec<String>,
}

impl BodyChanges {
    /// Leave out of the changed bodies those that `after` passes on from `step`, the model the
    /// feature itself started from: the very same record, so a mesh body counts too. One that
    /// was built again since `before` and came out differently stays listed.
    pub(crate) fn keep_changed_since(&mut self, before: &ModelState, step: &ModelState, after: &ModelState) {
        self.changed.retain(|name| {
            let (Some(old), Some(was), Some(now)) = (before.body(name), step.body(name), after.body(name)) else { return true };
            let equal = now.body.is_mesh() || (!old.body.is_mesh() && old.body.same_content(&now.body));
            !(was.body.same(&now.body) && equal)
        });
    }
}

/// `list` with the features of what was consumed and the feature `id` added, once each, in
/// timeline order.
fn touched(mut list: Vec<u64>, consumed: &[u64], id: u64, order: &HashMap<u64, usize>) -> Vec<u64> {
    list.extend(consumed.iter().copied());
    list.push(id);
    list.sort_by_key(|f| order.get(f).copied().unwrap_or(usize::MAX));
    list.dedup();
    list
}

/// `model.body_features`: the features that built each body, or one body (a placed copy's name
/// means the body it shows).
pub(super) fn model_body_features(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "model.body_features";
    let all = s.body_features();
    let wanted = match str_(p, "body") {
        Some(name) => {
            let st = s.world_state()?;
            let b = st.body(name).ok_or_else(|| bad(cmd, format!("no body `{name}`")))?;
            Some((b.name.clone(), b.definition_name().to_string()))
        }
        None => None,
    };
    let feature = |id: &u64| BodyFeature { id: *id, name: s.doc.feature(*id).map(|f| f.name.clone()).unwrap_or_default() };
    let bodies = match wanted {
        Some((shown, definition)) => {
            vec![BodyFeatures { body: shown, features: all.get(&definition).map(|l| l.iter().map(feature).collect()).unwrap_or_default() }]
        }
        None => s
            .model
            .state()
            .bodies
            .iter()
            .map(|b| BodyFeatures { body: b.name.clone(), features: all.get(&b.name).map(|l| l.iter().map(feature).collect()).unwrap_or_default() })
            .collect(),
    };
    serde_json::to_value(ModelBodyFeatures { bodies, param_warnings: Vec::new() }).map_err(|e| bad(cmd, e.to_string()))
}
