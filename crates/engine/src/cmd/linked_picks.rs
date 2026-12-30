//! Features that take their edges or faces from a named selection (#40203): the parameter is
//! `{"selection": name}` instead of a list. The feature keeps the picks as it keeps those made one
//! by one, and the selection's name beside them (`Feature::pick_selection`); a change of the
//! selection gives every feature that uses it its picks anew, in the same undo step.
//!
//! A fillet and a chamfer read the selection themselves ([`of_command`]). Any other command of
//! [`takes`] is given the selection's picks in the world, as if picked there ([`given`]), and its
//! feature the link once it is made ([`Given::link`]).

use std::collections::BTreeSet;
use std::sync::Arc;

use cad_values::Vec3;
use serde_json::{Value, json};
use solidcraft_doc::{EdgeRef, Feature, FeatureKind, LinkablePicks, Mat, ModelState, NamedSelection};

use crate::params::{bad, str_, vec3};
use crate::schema::edit::FailingFeature;
use crate::schema::named_selection::SelectionUser;
use crate::{Result, Session};

/// What command `cmd` takes from a named selection, and the parameter it takes it in. A fillet and
/// a chamfer are not here: see [`of_command`].
fn takes(cmd: &str) -> Option<(LinkablePicks, &'static str)> {
    match cmd {
        "solid.dogbone" | "surface.extend" | "surface.patch" => Some((LinkablePicks::Edges, "edges")),
        "solid.shell" | "solid.draft" | "solid.offset_face" | "face.delete" | "solid.replace_face" | "solid.split_face" | "surface.offset" => {
            Some((LinkablePicks::Faces, "faces"))
        }
        _ => None,
    }
}

/// One of the edges or faces, and several.
fn words(what: LinkablePicks) -> [&'static str; 2] {
    match what {
        LinkablePicks::Edges => ["edge", "edges"],
        LinkablePicks::Faces => ["face", "faces"],
    }
}

/// The edges or faces of a named selection on the model before the feature that takes them.
#[derive(Clone)]
pub(super) struct LinkedPicks {
    pub selection: String,
    pub body: String,
    /// The body as the world shows it, and where it is shown.
    shown: String,
    frame: Option<Mat>,
    /// A point on each, in the body's own frame; of one that is gone, where it was picked.
    pub points: Vec<Vec3>,
    pub names: Vec<String>,
    /// One an edge, or none.
    pub refs: Vec<EdgeRef>,
    /// Which of them are gone.
    lost: BTreeSet<usize>,
}

/// The selection `edges` or `faces` names, when it is `{"selection": name}` rather than a list of picks.
pub(crate) fn selection_of(picks: &Value) -> Option<&Value> {
    picks.as_object().and_then(|o| o.get("selection"))
}

/// The edges a fillet or chamfer command takes from a named selection; `None` when its `edges`
/// are picks. A feature edited with the selection it has keeps its edges: every change of the
/// selection has given it new ones already.
pub(super) fn of_command(s: &Session, p: &Value, cmd: &str) -> Result<Option<LinkedPicks>> {
    let Some(name) = p.get("edges").and_then(selection_of) else { return Ok(None) };
    let name = name.as_str().ok_or_else(|| bad(cmd, "`edges.selection` must be the name of a named selection"))?;
    let held = selection(s, name).ok_or_else(|| bad(cmd, format!("no named selection `{name}`")))?;
    if p.get("edge_radii").is_some_and(|v| !v.is_null()) {
        return Err(bad(cmd, "`edge_radii` gives each picked edge its own radius: pick the edges, not a named selection"));
    }
    let edited = s.redefining.and_then(|id| s.doc.feature(id));
    let kept = edited.filter(|f| f.pick_selection.as_deref() == Some(name)).and_then(of_feature);
    let linked = match kept {
        Some(kept) => kept,
        None => {
            let place = edited.and_then(|f| s.doc.feature_index(f.id)).unwrap_or_else(|| end(s));
            some_found(resolve(s, held, LinkablePicks::Edges, &s.model.state(), place), LinkablePicks::Edges, cmd)?
        }
    };
    on_body(&linked, str_(p, "body"), cmd)?;
    Ok(Some(linked))
}

/// Where a new feature goes in the timeline.
fn end(s: &Session) -> usize {
    s.doc.marker.unwrap_or(s.doc.features.len())
}

/// The picks resolved, refused when all of them are gone.
fn some_found(linked: std::result::Result<LinkedPicks, String>, what: LinkablePicks, cmd: &str) -> Result<LinkedPicks> {
    let linked = linked.map_err(|why| bad(cmd, why))?;
    let count = linked.points.len();
    if linked.lost.len() == count {
        let [one, many] = words(what);
        let words = if count == 1 { one } else { many };
        return Err(bad(cmd, format!("none of the {count} {words} in named selection `{}` is in the model here", linked.selection)));
    }
    Ok(linked)
}

/// Why the feature a window makes, or edits (`edited`), can't take its edges or faces (`what`) from
/// named selection `name`; `None` when they are only gone.
pub(super) fn refusal(s: &Session, name: &str, what: LinkablePicks, edited: Option<u64>) -> Option<String> {
    let place = edited.and_then(|id| s.doc.feature_index(id)).unwrap_or_else(|| end(s));
    resolve(s, selection(s, name)?, what, &s.model.state(), place).err()
}

/// `body`, when the command names one, must be the selection's.
fn on_body(linked: &LinkedPicks, body: Option<&str>, cmd: &str) -> Result<()> {
    match body {
        Some(body) if body != linked.body && body != linked.shown => {
            Err(bad(cmd, format!("named selection `{}` is on `{}`, but `body` is `{body}`: give one", linked.selection, linked.shown)))
        }
        _ => Ok(()),
    }
}

/// A named selection given to a command in place of its edges or faces, which the feature it makes
/// or edits follows from then on.
pub(crate) struct Given {
    picks: LinkedPicks,
    /// The features there were before a new one; the feature edited.
    made: std::result::Result<u64, BTreeSet<u64>>,
    /// The model before the feature.
    before: Arc<ModelState>,
}

/// `params` of command `id` (or of the command `timeline.redefine` runs) with the picks of the
/// named selection they give in place of edges or faces; `None` when they give none.
pub(crate) fn given(s: &mut Session, id: &str, params: &Value) -> Result<Option<(Value, Given)>> {
    let redefines = id == "timeline.redefine";
    let (cmd, inner) =
        if redefines { (str_(params, "command").unwrap_or_default(), params.get("params").unwrap_or(&Value::Null)) } else { (id, params) };
    let Some((what, field)) = takes(cmd) else { return Ok(None) };
    let Some(name) = inner.get(field).and_then(selection_of) else { return Ok(None) };
    let name = name.as_str().ok_or_else(|| bad(cmd, format!("`{field}.selection` must be the name of a named selection")))?;
    let edited = if redefines {
        // The feature the command edits. One that names none is the command's to refuse.
        let Ok(edited) = super::edit::feature_id(s, params.get("feature"), id) else { return Ok(None) };
        s.flush_deferred_edits();
        Some(edited)
    } else {
        None
    };
    let all = if edited.is_some() { with_every_feature(s) } else { None };
    let on = all.as_ref().unwrap_or(s);
    let before = edited.map_or_else(|| on.model.state(), |id| on.model.state_before(id));
    let place = edited.and_then(|id| s.doc.feature_index(id)).unwrap_or_else(|| end(s));
    let held = selection(s, name).ok_or_else(|| bad(cmd, format!("no named selection `{name}`")))?;
    let picks = some_found(resolve(s, held, what, &before, place), what, cmd)?;
    on_body(&picks, str_(inner, "body"), cmd)?;
    let points: Vec<Value> = picks
        .points
        .iter()
        .enumerate()
        .filter(|(i, _)| !picks.lost.contains(i))
        .map(|(_, at)| picks.frame.as_ref().map_or(*at, |m| solidcraft_doc::apply_point(m, *at)))
        .map(|at| json!([at.x, at.y, at.z]))
        .collect();
    // These two look their body up by its own name (they are in no row of `frames`).
    let body = Value::from(if matches!(cmd, "surface.patch" | "surface.offset") { picks.body.as_str() } else { picks.shown.as_str() });
    let mut out = params.clone();
    let slot = if redefines { out.get_mut("params") } else { Some(&mut out) };
    if let Some(slot) = slot.and_then(Value::as_object_mut) {
        slot.insert(field.into(), Value::Array(points));
        slot.insert("body".into(), body);
    }
    let made = edited.ok_or_else(|| s.doc.features.iter().map(|f| f.id).collect());
    Ok(Some((out, Given { picks, made, before })))
}

/// `params` of command `cmd` with a pick in place of the named selection they give, to check the
/// rest of them against the command's contract before it runs; `None` when they give none.
pub(crate) fn as_if_picked(cmd: &str, params: &Value) -> Option<Value> {
    let (_, field) = takes(cmd)?;
    params.get(field).and_then(selection_of).filter(|name| name.is_string())?;
    let mut out = params.clone();
    let o = out.as_object_mut()?;
    o.insert(field.into(), json!([[0, 0, 0]]));
    o.entry("body").or_insert_with(|| "".into());
    Some(out)
}

impl Given {
    /// Make the feature the command made or edited follow the selection, those of its picks that
    /// are gone included: it finds them again if they come back.
    pub(crate) fn link(self, s: &mut Session, mut reply: Value) -> Result<Value> {
        let takes = |f: &&Feature| f.kind.linkable_picks().is_some();
        let feature = match &self.made {
            Ok(id) => s.doc.feature(*id).filter(takes),
            Err(old) => s.doc.features.iter().filter(|f| !old.contains(&f.id)).find(takes),
        };
        let Some(id) = feature.map(|f| f.id) else { return Ok(reply) };
        if self.picks.lost.is_empty() {
            if let Some(f) = s.doc_mut().feature_mut(id) {
                f.pick_selection = Some(self.picks.selection);
            }
            return Ok(reply);
        }
        let (doc, lacks_rim_anchors) = (s.doc.clone(), s.model.lacks_rim_anchors());
        if let Some(f) = s.doc_mut().feature_mut(id) {
            self.picks.put_on(&doc, &self.before, lacks_rim_anchors, f)?;
        }
        s.refresh();
        let result = s.model.result(id);
        if let Some(error) = result.and_then(|r| r.error.clone())
            && !s.keep_failed_features
        {
            return Err(crate::EngineError::Other(error));
        }
        if let (Some(reply), Some(warning)) = (reply.as_object_mut(), result.and_then(|r| r.warning.clone())) {
            reply.insert("warning".into(), warning.into());
        }
        Ok(reply)
    }
}

fn selection<'a>(s: &'a Session, name: &str) -> Option<&'a NamedSelection> {
    s.doc.named_selections.iter().find(|x| x.name == name)
}

/// The edges a fillet or chamfer with a link has.
fn of_feature(f: &Feature) -> Option<LinkedPicks> {
    let (_, points, body) = f.kind.linkable_picks()?;
    let body = body?.to_string();
    Some(LinkedPicks {
        selection: f.pick_selection.clone()?,
        shown: body.clone(),
        body,
        frame: None,
        points,
        names: f.edge_names.clone(),
        refs: f.edge_refs.clone(),
        lost: BTreeSet::new(),
    })
}

/// The edges or faces (`what`) of `held` in `state`, the model before the feature at `place` in the
/// timeline. Those that are gone there are kept as they were picked, so they are found again when
/// they come back. An item is refused with why when it is of another kind, when a feature at
/// `place` or after it makes it or its body, and when the items lie on several bodies.
fn resolve(s: &Session, held: &NamedSelection, what: LinkablePicks, state: &ModelState, place: usize) -> std::result::Result<LinkedPicks, String> {
    struct Item {
        body: String,
        shown: String,
        at: Vec3,
        name: String,
        found: Option<Vec3>,
    }
    let [one, many] = words(what);
    let text = |item: &Value, key: &str| item.get(key).and_then(Value::as_str).unwrap_or_default().to_string();
    let which = |k: usize| format!("item {} of named selection `{}`", k + 1, held.name);
    let later = |k: usize, maker: &Feature| {
        format!("{} is made by `{}`, which is not before this feature in the timeline: leave it out, or move the feature", which(k), maker.name)
    };
    if held.items.is_empty() || held.items.len() > crate::schema::MAX_EDGE_PICKS.min(crate::schema::MAX_FACE_PICKS) {
        return Err(match what {
            LinkablePicks::Edges => crate::schema::edge_count_message(held.items.len()),
            LinkablePicks::Faces => crate::schema::face_count_message(held.items.len()),
        });
    }
    // Items hold world points and the names the world shows; a feature works in its body's frame.
    let frames = s.placed_document().body_frames_with_source(state);
    let mut items: Vec<Item> = Vec::new();
    for (k, item) in held.items.iter().enumerate() {
        let kind = text(item, "type");
        if kind != one {
            let a = |word: &str| format!("{} {word}", if word.starts_with(['a', 'e', 'i', 'o']) { "an" } else { "a" });
            return Err(format!("{} is {}, not {}: this feature takes a selection of {many} only", which(k), a(&kind), a(one)));
        }
        let (shown, name) = (text(item, "body"), text(item, "name"));
        let at = item.get("point").and_then(vec3).ok_or_else(|| format!("{} has no point", which(k)))?;
        let gone = item.get("gone").and_then(Value::as_bool) == Some(true) || name.is_empty();
        if let Some(maker) = solidcraft_doc::later_maker(&s.doc, place, &name) {
            return Err(later(k, maker));
        }
        let frame = frames.iter().find(|(world, ..)| *world == shown);
        let body = frame.map_or_else(|| shown.clone(), |(_, own, ..)| own.clone());
        let at = frame.and_then(|(.., m)| solidcraft_doc::mat_inverse(m)).map_or(at, |inverse| solidcraft_doc::apply_point(&inverse, at));
        let Some(b) = state.body(&body) else {
            let maker = item.get("made_by").and_then(Value::as_u64);
            if let Some(maker) = maker.and_then(|id| s.doc.features.iter().skip(place).find(|f| f.id == id)) {
                return Err(later(k, maker));
            }
            items.push(Item { body, shown, at, name, found: None });
            continue;
        };
        if b.body.is_mesh() {
            return Err(format!("{} is on mesh body `{body}`: use {many} of solids and surfaces", which(k)));
        }
        let found = match what {
            _ if gone => None,
            LinkablePicks::Edges => solidcraft_doc::naming::find_edge(b, &name, at).ok(),
            LinkablePicks::Faces => solidcraft_doc::naming::face_pick_on_body(state, &body, &name, at).map(|(_, at)| at),
        };
        items.push(Item { body, shown, at, name, found });
    }
    let bodies: BTreeSet<&str> = items.iter().filter(|i| i.found.is_some()).map(|i| i.body.as_str()).collect();
    if bodies.len() > 1 {
        let named = bodies.iter().map(|b| format!("`{b}`")).collect::<Vec<_>>().join(", ");
        return Err(format!("the {many} of named selection `{}` are on {} bodies, {named}: use one selection a body", held.name, bodies.len()));
    }
    let owner = items.iter().find(|i| i.found.is_some()).or(items.first());
    let (shown, body) = owner.map(|i| (i.shown.clone(), i.body.clone())).unwrap_or_default();
    let frame = frames.iter().find(|(world, ..)| *world == shown).map(|(.., m)| *m);
    let found: Vec<Vec3> = items.iter().filter_map(|i| i.found).collect();
    // A feature on faces names them itself, with its other face points ([`LinkedPicks::put_on`]).
    let on = (what == LinkablePicks::Edges).then(|| solidcraft_doc::BodyName::from(body.clone()));
    let mut names = on.as_ref().map(|_| solidcraft_doc::edge_names_for(state, &on, &found)).unwrap_or_default().into_iter();
    let refs = on.as_ref().map(|_| solidcraft_doc::edge_refs(state, &on, &found)).unwrap_or_default();
    let bounds = refs.first().map(|r| (r.min, r.max));
    let measured = refs.len() == found.len();
    let mut refs = refs.into_iter();
    let mut out = LinkedPicks {
        selection: held.name.clone(),
        body,
        shown,
        frame,
        points: Vec::new(),
        names: Vec::new(),
        refs: Vec::new(),
        lost: BTreeSet::new(),
    };
    for item in &items {
        let (name, kept) = if item.found.is_some() {
            (names.next().filter(|n| !n.is_empty()).unwrap_or_else(|| item.name.clone()), refs.next())
        } else {
            // A reference's box holds its pick, or its name is not trusted.
            let (min, max) = bounds.unwrap_or((item.at, item.at));
            let around: solidcraft_geom::Aabb3 = [min, max, item.at].into_iter().collect();
            (item.name.clone(), Some(EdgeRef { dir: Vec3::ZERO, min: around.min, max: around.max }))
        };
        // Two items can be pieces of one edge or face that a later feature splits.
        if item.found.is_some() && out.names.contains(&name) {
            continue;
        }
        if item.found.is_none() {
            out.lost.insert(out.points.len());
        }
        out.points.push(item.found.unwrap_or(item.at));
        out.names.push(name);
        out.refs.extend(kept.filter(|_| measured));
    }
    Ok(out)
}

/// The features that take their edges or faces from the named selection `name`, in timeline order.
pub(super) fn users(s: &Session, name: &str) -> Vec<SelectionUser> {
    let uses = |f: &&Feature| f.pick_selection.as_deref() == Some(name);
    s.doc.features.iter().filter(uses).map(|f| SelectionUser { feature: f.id, name: f.name.clone() }).collect()
}

/// What a changed selection did to the features that use it.
#[derive(Default)]
pub(super) struct Followed {
    pub rebuilt: Vec<SelectionUser>,
    pub warnings: Vec<String>,
    pub failing: Vec<FailingFeature>,
}

/// Give every feature that uses the named selection `name` the picks the selection has now, in
/// timeline order, each on the model before it with the ones before already changed. Refused,
/// naming the feature, where one can't take them: one made by a later feature, or a feature
/// that builds now and would not with these picks (unless the session keeps failed features).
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
        let Some(mut f) = trial.doc.feature(user.feature).cloned() else { continue };
        let Some((what, _, _)) = f.kind.linkable_picks() else { continue };
        let was = (what, f.edge_names.clone(), f.face_names.clone(), f.kind.linkable_picks().and_then(|(.., body)| body.map(str::to_string)));
        let picks = resolve(&trial, held, what, &state, place).map_err(refused)?;
        picks.put_on(&trial.doc, &state, trial.model.lacks_rim_anchors(), &mut f)?;
        if was == (what, f.edge_names.clone(), f.face_names.clone(), f.kind.linkable_picks().and_then(|(.., body)| body.map(str::to_string))) {
            continue;
        }
        if let Some(slot) = trial.doc_mut().feature_mut(user.feature) {
            *slot = f;
        }
        trial.refresh();
        let result = trial.model.result(user.feature);
        if let Some(error) = result.and_then(|r| r.error.clone())
            && built.contains(&user.feature)
            && !s.keep_failed_features
        {
            return Err(refused(format!("it does not build with these {}: {error}", words(what)[1])));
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

impl LinkedPicks {
    /// Give `f`, a feature of `doc` that builds on the model `state`, these picks and the link. For
    /// `lacks_rim_anchors` see [`Feature::settle_extension_names`].
    fn put_on(self, doc: &solidcraft_doc::Document, state: &ModelState, lacks_rim_anchors: bool, f: &mut Feature) -> Result<()> {
        let old = f.clone();
        let Some((what, was, _)) = old.kind.linkable_picks() else { return Ok(()) };
        let points = self.points_for(doc, f);
        f.kind.set_linkable_picks(&self.body, &points);
        f.pick_selection = Some(self.selection);
        match (what, &f.kind) {
            (LinkablePicks::Edges, FeatureKind::Patch { .. } | FeatureKind::SurfaceExtend { .. }) => {
                let (mut refs, mut names) = solidcraft_doc::surface_edge_picks(doc, state, f.component, &f.kind, false, Some(&old));
                names.resize(names.len().max(points.len()), String::new());
                for i in &self.lost {
                    if let (Some(slot), Some(name)) = (names.get_mut(*i), self.names.get(*i)) {
                        slot.clone_from(name);
                    }
                    if let Some(place) = refs.get_mut(*i) {
                        *place = EdgeRef::NONE;
                    }
                }
                (f.edge_refs, f.edge_names) = (refs, names);
                f.settle_extension_names(Some(&old), lacks_rim_anchors);
            }
            (LinkablePicks::Edges, _) => (f.edge_refs, f.edge_names) = (self.refs, self.names),
            (LinkablePicks::Faces, _) => {
                // The feature's other face points (a splitting face) follow its list and keep their names.
                let others = old.face_names.get(was.len()..).unwrap_or_default();
                let mut names = solidcraft_doc::face_point_names(doc, state, &f.kind, f.component)?;
                names.resize(points.len(), String::new());
                for (i, name) in names.iter_mut().enumerate().filter(|(i, name)| name.is_empty() || self.lost.contains(i)) {
                    *name = self.names.get(i).cloned().unwrap_or_default();
                }
                names.extend(others.iter().cloned());
                f.sheet_walls = solidcraft_doc::sheet_walls(doc, state, &f.kind, &names, f.component);
                f.plain_face_names = false;
                f.piece_face_names = solidcraft_doc::offset_face_names_one_piece(state, &f.kind, &names);
                f.face_names = names;
            }
        }
        Ok(())
    }

    /// The points in the frame `f` keeps its picks in: its body's own, but a patch keeps them where
    /// the body is shown from the patch's component. A sheet placed apart from the feature is read
    /// where it is shown from now on, as one picked there is.
    fn points_for(&self, doc: &solidcraft_doc::Document, f: &mut Feature) -> Vec<Vec3> {
        let apart = solidcraft_doc::mat_inverse(&doc.component_transform(f.component))
            .zip(self.frame.as_ref())
            .map(|(inverse, m)| solidcraft_doc::mat_mul(&inverse, m))
            .filter(|m| !solidcraft_doc::is_identity(m));
        match &mut f.kind {
            FeatureKind::Patch { shown_pick, .. } => {
                *shown_pick |= apart.is_some();
                match apart {
                    Some(m) => self.points.iter().map(|at| solidcraft_doc::apply_point(&m, *at)).collect(),
                    None => self.points.clone(),
                }
            }
            FeatureKind::SurfaceOffset { shown_pick, picks_on_bodies, .. } => {
                if apart.is_some() {
                    (*shown_pick, *picks_on_bodies) = (true, true);
                }
                self.points.clone()
            }
            _ => self.points.clone(),
        }
    }
}

/// Make the edges or faces of the features `ids` normal picks ([`unlinked`]).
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

/// Feature `f` with its edges or faces as normal picks, and the same result: one that is gone,
/// which a linked feature skips with a warning and one with picks fails on, is left out.
pub(super) fn unlinked(s: &Session, f: &Feature) -> Feature {
    solidcraft_doc::without_link(&s.doc, &s.model.state_before(f.id), f)
}

/// The design with every link ended, for a script that rebuilds it: a step makes no named selection.
pub(super) fn without_links(s: &Session) -> std::borrow::Cow<'_, solidcraft_doc::Document> {
    use std::borrow::Cow;
    if s.doc.features.iter().all(|f| f.pick_selection.is_none()) {
        return Cow::Borrowed(&s.doc);
    }
    let all = with_every_feature(s);
    let on = all.as_ref().unwrap_or(s);
    let mut doc = s.doc.as_ref().clone();
    for f in doc.features.iter_mut().filter(|f| f.pick_selection.is_some()) {
        *f = unlinked(on, f);
    }
    Cow::Owned(doc)
}

/// Whether an edit that sets the fields of `set` gives feature `f`, which follows a named
/// selection, edges or faces in place of the selection's. Its other picks (the faces a fillet
/// has beside its edges) are its own.
pub(super) fn repicks(f: &Feature, given: impl Fn(&str) -> bool) -> bool {
    let own = match f.kind.linkable_picks() {
        Some((LinkablePicks::Edges, ..)) => "edges",
        Some((LinkablePicks::Faces, ..)) => "faces",
        None => return true,
    };
    given(own) || given("body")
}

/// `edges` and `faces` of `timeline.edit`, which sets the stored fields, are points: the link is
/// another command's.
pub(super) fn refuse_link_in_edit(set: &Value, now: Option<&str>, cmd: &str) -> Result<()> {
    let by = |field: &str| format!("timeline.redefine with `{field}`: {{\"selection\": name}}");
    if let Some(field) = ["edges", "faces"].into_iter().find(|field| set.get(field).and_then(selection_of).is_some()) {
        return Err(bad(cmd, format!("an edit sets picked {field}; {} takes them from a named selection", by(field))));
    }
    match set.get("pick_selection") {
        Some(given) if !given.is_null() && *given != json!(now) => {
            Err(bad(cmd, format!("an edit only ends a link to a named selection (`pick_selection`: null); {} makes one", by("edges"))))
        }
        _ => Ok(()),
    }
}
