//! Fillets and chamfers that take their edges from a named selection (#40203): `edges:
//! {"selection": name}`. The feature keeps the edges as it keeps picked ones, and the selection's
//! name beside them (`Feature::edge_selection`); a change of the selection gives every feature
//! that uses it its edges anew, in the same undo step.

use std::collections::BTreeSet;

use cad_values::Vec3;
use serde_json::{Value, json};
use solidcraft_doc::{EdgeRef, Feature, FeatureKind, ModelState, NamedSelection};

use crate::params::{bad, str_, vec3};
use crate::schema::edit::FailingFeature;
use crate::schema::named_selection::SelectionUser;
use crate::{Result, Session};

/// The edges of a named selection on the model before the feature that takes them, as that
/// feature keeps them.
#[derive(Clone)]
pub(super) struct LinkedEdges {
    pub selection: String,
    pub body: String,
    /// A point on each edge, in the body's own frame; of one that is gone, where it was picked.
    pub points: Vec<Vec3>,
    pub names: Vec<String>,
    /// One an edge, or none.
    pub refs: Vec<EdgeRef>,
}

/// The selection `edges` names, when it is `{"selection": name}` rather than a list of picks.
pub(crate) fn selection_of(edges: &Value) -> Option<&Value> {
    edges.as_object().and_then(|o| o.get("selection"))
}

/// The edges a fillet or chamfer command takes from a named selection; `None` when its `edges`
/// are picks. A feature edited with the selection it has keeps its edges: every change of the
/// selection has given it new ones already.
pub(super) fn of_command(s: &Session, p: &Value, cmd: &str) -> Result<Option<LinkedEdges>> {
    let Some(name) = p.get("edges").and_then(selection_of) else { return Ok(None) };
    let name = name.as_str().ok_or_else(|| bad(cmd, "`edges.selection` must be the name of a named selection"))?;
    let held = selection(s, name).ok_or_else(|| bad(cmd, format!("no named selection `{name}`")))?;
    if p.get("edge_radii").is_some_and(|v| !v.is_null()) {
        return Err(bad(cmd, "`edge_radii` gives each picked edge its own radius: pick the edges, not a named selection"));
    }
    let edited = s.redefining.and_then(|id| s.doc.feature(id));
    let kept = edited.filter(|f| f.edge_selection.as_deref() == Some(name)).and_then(of_feature);
    let linked = match kept {
        Some(kept) => kept,
        None => {
            let end = s.doc.marker.unwrap_or(s.doc.features.len());
            let place = edited.and_then(|f| s.doc.feature_index(f.id)).unwrap_or(end);
            let (linked, lost) = resolve(s, held, &s.model.state(), place).map_err(|why| bad(cmd, why))?;
            if lost == held.items.len() {
                let edges = if lost == 1 { "edge" } else { "edges" };
                return Err(bad(cmd, format!("none of the {lost} {edges} in named selection `{name}` is in the model here")));
            }
            linked
        }
    };
    match str_(p, "body") {
        Some(body) if body != linked.body => {
            Err(bad(cmd, format!("named selection `{name}` is on `{}`, but `body` is `{body}`: give one", linked.body)))
        }
        _ => Ok(Some(linked)),
    }
}

fn selection<'a>(s: &'a Session, name: &str) -> Option<&'a NamedSelection> {
    s.doc.named_selections.iter().find(|x| x.name == name)
}

/// The edges a feature with a link has.
fn of_feature(f: &Feature) -> Option<LinkedEdges> {
    let (FeatureKind::Fillet { edges, body, .. } | FeatureKind::Chamfer { edges, body, .. }) = &f.kind else { return None };
    Some(LinkedEdges {
        selection: f.edge_selection.clone()?,
        body: body.as_ref()?.0.clone(),
        points: solidcraft_doc::plain(edges),
        names: f.edge_names.clone(),
        refs: f.edge_refs.clone(),
    })
}

/// The edges of `held` in `state`, the model before the feature at `place` in the timeline, and
/// how many of its items are gone there (kept as they were picked, so they are found again when
/// they come back). An item is refused with why when it is no edge, when a feature at `place` or
/// after it makes the edge or its body, and when the edges lie on several bodies.
fn resolve(s: &Session, held: &NamedSelection, state: &ModelState, place: usize) -> std::result::Result<(LinkedEdges, usize), String> {
    struct Item {
        body: String,
        at: Vec3,
        name: String,
        found: Option<Vec3>,
    }
    let text = |item: &Value, key: &str| item.get(key).and_then(Value::as_str).unwrap_or_default().to_string();
    let which = |k: usize| format!("item {} of named selection `{}`", k + 1, held.name);
    let later = |k: usize, maker: &Feature| {
        format!("{} is made by `{}`, which is not before this feature in the timeline: leave it out, or move the feature", which(k), maker.name)
    };
    if held.items.is_empty() || held.items.len() > crate::schema::MAX_EDGE_PICKS {
        return Err(crate::schema::edge_count_message(held.items.len()));
    }
    // Items hold world points and the names the world shows; a feature works in its body's frame.
    let frames = s.placed_document().body_frames_with_source(state);
    let mut items: Vec<Item> = Vec::new();
    for (k, item) in held.items.iter().enumerate() {
        let kind = text(item, "type");
        if kind != "edge" {
            return Err(format!("{} is a {kind}, not an edge: a fillet or chamfer takes a selection of edges only", which(k)));
        }
        let (shown, name) = (text(item, "body"), text(item, "name"));
        let at = item.get("point").and_then(vec3).ok_or_else(|| format!("{} has no point", which(k)))?;
        let gone = item.get("gone").and_then(Value::as_bool) == Some(true) || name.is_empty();
        if let Some(maker) = solidcraft_doc::later_edge_maker(&s.doc, place, &name) {
            return Err(later(k, maker));
        }
        let frame = frames.iter().find(|(world, ..)| *world == shown);
        let body = frame.map_or(shown, |(_, own, ..)| own.clone());
        let at = frame.and_then(|(.., m)| solidcraft_doc::mat_inverse(m)).map_or(at, |inverse| solidcraft_doc::apply_point(&inverse, at));
        let Some(b) = state.body(&body) else {
            let maker = item.get("made_by").and_then(Value::as_u64);
            if let Some(maker) = maker.and_then(|id| s.doc.features.iter().skip(place).find(|f| f.id == id)) {
                return Err(later(k, maker));
            }
            items.push(Item { body, at, name, found: None });
            continue;
        };
        if b.body.is_mesh() {
            return Err(format!("{} is on mesh body `{body}`, which has no edges to blend", which(k)));
        }
        let found = if gone { None } else { solidcraft_doc::naming::find_edge(b, &name, at).ok() };
        items.push(Item { body, at, name, found });
    }
    let bodies: BTreeSet<&str> = items.iter().filter(|i| i.found.is_some()).map(|i| i.body.as_str()).collect();
    if bodies.len() > 1 {
        let named = bodies.iter().map(|b| format!("`{b}`")).collect::<Vec<_>>().join(", ");
        return Err(format!("the edges of named selection `{}` are on {} bodies, {named}: use one selection a body", held.name, bodies.len()));
    }
    let body = bodies.first().copied().or(items.first().map(|i| i.body.as_str())).unwrap_or_default().to_string();
    let on = Some(solidcraft_doc::BodyName::from(body.clone()));
    let found: Vec<Vec3> = items.iter().filter_map(|i| i.found).collect();
    let mut names = solidcraft_doc::edge_names_for(state, &on, &found).into_iter();
    let refs = solidcraft_doc::edge_refs(state, &on, &found);
    let bounds = refs.first().map(|r| (r.min, r.max));
    let measured = refs.len() == found.len();
    let mut refs = refs.into_iter();
    let mut out = LinkedEdges { selection: held.name.clone(), body, points: Vec::new(), names: Vec::new(), refs: Vec::new() };
    let mut lost = 0;
    for item in &items {
        let (name, kept) = if item.found.is_some() {
            (names.next().filter(|n| !n.is_empty()).unwrap_or_else(|| item.name.clone()), refs.next())
        } else {
            // A reference's box holds its pick, or its name is not trusted.
            lost += 1;
            let (min, max) = bounds.unwrap_or((item.at, item.at));
            let around: solidcraft_geom::Aabb3 = [min, max, item.at].into_iter().collect();
            (item.name.clone(), Some(EdgeRef { dir: Vec3::ZERO, min: around.min, max: around.max }))
        };
        // Two items can be pieces of one edge that a later feature splits.
        if item.found.is_some() && out.names.contains(&name) {
            continue;
        }
        out.points.push(item.found.unwrap_or(item.at));
        out.names.push(name);
        out.refs.extend(kept.filter(|_| measured));
    }
    Ok((out, lost))
}

/// The features that take their edges from the named selection `name`, in timeline order.
pub(super) fn users(s: &Session, name: &str) -> Vec<SelectionUser> {
    let uses = |f: &&Feature| f.edge_selection.as_deref() == Some(name);
    s.doc.features.iter().filter(uses).map(|f| SelectionUser { feature: f.id, name: f.name.clone() }).collect()
}

/// What a changed selection did to the features that use it.
#[derive(Default)]
pub(super) struct Followed {
    pub rebuilt: Vec<SelectionUser>,
    pub warnings: Vec<String>,
    pub failing: Vec<FailingFeature>,
}

/// Give every feature that uses the named selection `name` the edges the selection has now, in
/// timeline order, each on the model before it with the ones before already changed. Refused,
/// naming the feature, where one can't take them: an edge made by a later feature, or a blend
/// that builds now and would not with these edges (unless the session keeps failed features).
pub(super) fn follow(s: &mut Session, name: &str, cmd: &str) -> Result<Followed> {
    let users = users(s, name);
    if users.is_empty() {
        return Ok(Followed::default());
    }
    s.flush_deferred_edits();
    let worked = super::working_features(s);
    // As an edit of a feature: worked out on a scratch session, whose results the session's own
    // evaluation takes. Features past the history marker are built there too.
    let kept = s.model.kept();
    let shared = kept.clone().unwrap_or_default();
    let mut trial = s.scratch();
    trial.model.keep(Some(shared.clone()));
    trial.doc_mut().marker = None;
    trial.refresh();
    let built = super::working_features(&trial);
    let mut out = Followed::default();
    for user in users {
        let state = trial.model.state_before(user.feature);
        let (Some(held), Some(place)) = (selection(&trial, name), trial.doc.feature_index(user.feature)) else { continue };
        let refused = |why: String| bad(cmd, format!("`{}` uses this selection: {why}", user.name));
        let (linked, _) = resolve(&trial, held, &state, place).map_err(refused)?;
        let Some(f) = trial.doc.feature(user.feature) else { continue };
        if of_feature(f).is_some_and(|now| now.names == linked.names && now.body == linked.body) {
            continue;
        }
        if let Some(f) = trial.doc_mut().feature_mut(user.feature) {
            linked.put_on(f);
        }
        trial.refresh();
        let result = trial.model.result(user.feature);
        if let Some(error) = result.and_then(|r| r.error.clone())
            && built.contains(&user.feature)
            && !s.keep_failed_features
        {
            return Err(refused(format!("it does not build with these edges: {error}")));
        }
        out.warnings.extend(result.and_then(|r| r.warning.as_ref()).map(|w| format!("{}: {w}", user.name)));
        out.rebuilt.push(user);
    }
    trial.doc_mut().marker = s.doc.marker;
    s.doc = trial.doc;
    s.model.keep(Some(shared));
    s.refresh();
    s.model.keep(kept);
    out.failing = super::newly_failing_features(s, &worked);
    Ok(out)
}

impl LinkedEdges {
    /// Give fillet or chamfer `f` these edges and the link.
    fn put_on(self, f: &mut Feature) {
        let (FeatureKind::Fillet { edges, body, .. } | FeatureKind::Chamfer { edges, body, .. }) = &mut f.kind else { return };
        *edges = self.points.into_iter().map(solidcraft_doc::Position).collect();
        *body = Some(self.body.into());
        f.edge_names = self.names;
        f.edge_refs = self.refs;
        f.edge_selection = Some(self.selection);
    }
}

/// Make the edges of the features `ids` normal picks ([`unlinked`]).
pub(super) fn unlink(s: &mut Session, ids: &[u64]) {
    if ids.is_empty() {
        return;
    }
    s.flush_deferred_edits();
    let built = with_every_feature(s);
    for id in ids {
        let Some(f) = s.doc.feature(*id) else { continue };
        let f = unlinked(built.as_ref().unwrap_or(s), f);
        if let Some(slot) = s.doc_mut().feature_mut(*id) {
            *slot = f;
        }
    }
    s.refresh();
}

/// A copy of the session with the features past the history marker built; `None` when there is
/// no marker, so the session has them.
pub(super) fn with_every_feature(s: &Session) -> Option<Session> {
    s.doc.marker?;
    let mut all = s.scratch();
    all.doc_mut().marker = None;
    all.refresh();
    Some(all)
}

/// Feature `f` with its edges as normal picks. The body stays: an edge that is gone, which a
/// linked feature skips with a warning and one with picks fails on, is left out of the picks.
pub(super) fn unlinked(s: &Session, f: &Feature) -> Feature {
    let mut f = solidcraft_doc::edges_still_there(&s.doc, &s.model.state_before(f.id), f).unwrap_or_else(|| f.clone());
    f.edge_selection = None;
    f
}

/// `edges` of `timeline.edit`, which sets the stored fields, are points: the link is another
/// command's.
pub(super) fn refuse_link_in_edit(set: &Value, now: Option<&str>, cmd: &str) -> Result<()> {
    let by = "timeline.redefine with `edges`: {\"selection\": name}";
    if set.get("edges").and_then(selection_of).is_some() {
        return Err(bad(cmd, format!("an edit sets picked edges; {by} takes them from a named selection")));
    }
    match set.get("edge_selection") {
        Some(given) if !given.is_null() && *given != json!(now) => {
            Err(bad(cmd, format!("an edit only ends a link to a named selection (`edge_selection`: null); {by} makes one")))
        }
        _ => Ok(()),
    }
}
