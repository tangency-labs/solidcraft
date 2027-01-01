//! The rebuilt features in the design the body is in (#37754): a component of their own, and
//! everything else as it was. A plan given can name what it likes, and what one makes alone in a
//! design is not yet all it does among other bodies.

use std::collections::BTreeSet;
use std::sync::Arc;

use serde_json::{Value, json};
use solidcraft_doc::{Document, ModelBody};

use super::{REBUILD, build, cancelled, driving, faces_of, matching, names_in};
use crate::params::bad;
use crate::schema::timeline_rebuild::{PlanCommand, RebuiltTimeline};
use crate::{Result, Session};

/// The features in a new component of the design, once they have matched the body in one of their
/// own. The command's one undo step takes them all away again, as does its refusal.
pub(super) fn rebuilt(s: &mut Session, p: &Value) -> Result<RebuiltTimeline> {
    if s.active_sketch.is_some() {
        return Err(bad(REBUILD, "finish the sketch first"));
    }
    let (made, mut check) = matching(s, p)?;
    cancelled(REBUILD)?;
    let no = |why: &str| bad(REBUILD, format!("`{}` was not rebuilt: {why}", check.proposal.body));
    let title = format!("{} rebuilt", check.proposal.body);
    let before = Before::of(s);
    let (component, (names, body)) = in_new_component(s, &title, |s| {
        let names = names_in(s, &check.proposal);
        let body = build(s, &made.source, &made.from, &check.proposal, &names, &mut None)?;
        Ok((names, body))
    })?;
    if let Some(what) = before.changed(s) {
        return Err(no(&format!("its steps would change {what}, which is not theirs")));
    }
    let state = s.world_state()?;
    let new = state.body(&body).ok_or_else(|| bad(REBUILD, "the rebuilt component has no body"))?;
    let faces = faces_of(&new.body, REBUILD).map_err(|why| bad(REBUILD, why))?;
    let same = made.source.again(&new.body, &faces).is_some_and(|again| made.source.unlike(&again, &check.proposal, made.near).is_empty());
    if !same {
        let met = check.proposal.plan.iter().flat_map(|p| &p.steps).find(|s| s.commands.iter().any(runs_on));
        return Err(no(&met.map_or_else(
            || "it came out otherwise in this design".to_owned(),
            |s| format!("`{}` runs on to the next body, which is another one in this design: make a design of its own", s.label),
        )));
    }
    let parameters = driving(&check.proposal).map(|d| names.of(&d.id)).collect();
    check.trials.clear();
    Ok(RebuiltTimeline { path: None, body, component, parameters, check })
}

/// Whether a command makes a wall that ends at the next face there is, whichever body that is of.
fn runs_on(c: &PlanCommand) -> bool {
    matches!(c.command.as_str(), "solid.rib" | "solid.web") && c.params.get("depth").is_none()
}

/// `make` in a new grounded component called `title`, with the component that was active active
/// again after it, whether or not it could be made; the new component's id with what was made.
pub(super) fn in_new_component<T>(s: &mut Session, title: &str, make: impl FnOnce(&mut Session) -> Result<T>) -> Result<(Option<u64>, T)> {
    let active = (s.active_component, s.active_occurrence_path.clone());
    let made = s
        .execute("component.create", &json!({"name": title, "parent": 0, "activate": true, "grounded": true}))
        .and_then(|component| Ok((component["component"].as_u64(), make(s)?)));
    (s.active_component, s.active_occurrence_path) = active;
    made
}

/// A design before something is made beside what it has.
struct Before {
    doc: Arc<Document>,
    bodies: Vec<ModelBody>,
}

impl Before {
    fn of(s: &Session) -> Before {
        Before { doc: s.doc.clone(), bodies: s.model.state().bodies.clone() }
    }

    /// What of it is no longer as it was in `s`; what `s` has besides is not looked at.
    fn changed(&self, s: &Session) -> Option<String> {
        let state = s.model.state();
        // The very same, or evaluated again from what it was made of.
        let same = |now: &ModelBody, b: &ModelBody| now.body.same(&b.body) || now.geometry_key().is_some_and(|key| b.geometry_key() == Some(key));
        let as_it_was = |b: &&ModelBody| state.body(&b.name).is_some_and(|now| now.component == b.component && same(now, b));
        if let Some(b) = self.bodies.iter().find(|b| !as_it_was(b)) {
            return Some(format!("the body `{}`", b.name));
        }
        let now = self.without_new(&s.doc);
        if let Some(p) = self.doc.params.iter().find(|p| !now.params.contains(p)) {
            return Some(format!("the parameter `{}`", p.name));
        }
        let feature = self.doc.features.iter().find(|f| now.feature(f.id) != Some(*f));
        if let Some(f) = feature {
            return Some(format!("the feature `{}`", f.name));
        }
        (now != *self.doc).then(|| "something else in the design".into())
    }

    /// `doc` without what this one has none of.
    fn without_new(&self, doc: &Document) -> Document {
        let (old, mut now) = (&*self.doc, doc.clone());
        let features: BTreeSet<u64> = old.features.iter().map(|f| f.id).collect();
        let ahead = |to: usize| doc.features.iter().take(to).filter(|f| !features.contains(&f.id)).count();
        now.marker = now.marker.map(|to| to - ahead(to));
        now.features.retain(|f| features.contains(&f.id));
        now.params.retain(|p| old.params.iter().any(|o| o.name == p.name));
        now.components.retain(|c| old.components.iter().any(|o| o.id == c.id));
        now.occurrences.retain(|c| old.occurrences.iter().any(|o| o.id == c.id));
        now.timeline_groups.retain(|g| old.timeline_groups.iter().any(|o| o.id == g.id));
        now.design_notes.entries.retain(|n| old.design_notes.entries.iter().any(|o| o.id == n.id));
        now.body_components.retain(|body, _| old.body_components.contains_key(body));
        now.browser_order.retain(|folder, _| old.browser_order.contains_key(folder));
        now.plane_extents.retain(|id, _| old.plane_extents.contains_key(id));
        // Kept of what was: names given once, and features deleted again.
        now.reserved_body_names.retain(|name| old.reserved_body_names.contains(name));
        now.deleted_feature_names.retain(|id, _| old.deleted_feature_names.contains_key(id));
        now.next_id = old.next_id;
        now.next_component_color_index = old.next_component_color_index;
        now
    }
}
