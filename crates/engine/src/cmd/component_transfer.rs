//! Atomic timeline ownership changes, preserving the selected world geometry.
use super::*;
use crate::cmd::measurements::{self, Stood};
use crate::schema::component::{BodyComponent, FromBodiesResult, MoveBodiesResult};
use solidcraft_doc::BodyName;
use std::collections::{BTreeMap, BTreeSet};

type UniqueFrames = BTreeMap<u64, Option<(Vec<u64>, Mat)>>;

fn unique_frames(s: &Session, cmd: &str) -> Result<UniqueFrames> {
    let doc = s.design_document();
    let mut children = BTreeMap::<u64, Vec<&Occurrence>>::new();
    for occurrence in &doc.occurrences {
        children.entry(occurrence.parent).or_default().push(occurrence);
    }
    let mut frames = BTreeMap::from([(0, Some((Vec::new(), solidcraft_doc::IDENTITY)))]);
    let mut stack = vec![(0, Vec::new(), solidcraft_doc::IDENTITY)];
    let mut work = 0usize;
    while let Some((component, path, matrix)) = stack.pop() {
        for occurrence in children.get(&component).into_iter().flatten() {
            work += 1;
            if path.len() >= 64 || work > 100_000 {
                return Err(bad(cmd, "transfer assembly exceeds 64 levels or 100000 placements"));
            }
            let mut child_path = path.clone();
            child_path.push(occurrence.id);
            let frame = solidcraft_doc::mat_mul(&matrix, &occurrence.transform);
            frames.entry(occurrence.component).and_modify(|entry| *entry = None).or_insert_with(|| Some((child_path.clone(), frame)));
            stack.push((occurrence.component, child_path, frame));
        }
    }
    Ok(frames)
}

/// A body to transfer: the name it was given by, its own name, and the placement it was named at
/// when it was named as a further placement of its component shows it (`Cube (Part:2)`).
struct Named {
    given: String,
    own: String,
    at: Option<Vec<u64>>,
}

fn body_names(s: &Session, p: &Value, cmd: &str, allow_boundary: bool) -> Result<Vec<Named>> {
    if p.get("bodies").and_then(Value::as_array).is_none_or(|names| names.iter().any(|name| !name.is_string())) {
        return Err(bad(cmd, "bodies must be an array of body names"));
    }
    let names = string_list(cmd, p, "bodies")?;
    if names.is_empty() || names.len() > 1000 || names.iter().collect::<BTreeSet<_>>().len() != names.len() {
        return Err(bad(cmd, "bodies must list 1..1000 distinct existing definition bodies"));
    }
    if s.doc.marker.is_some_and(|m| m < s.doc.features.len()) && !allow_boundary {
        return Err(bad(
            cmd,
            "finish timeline rollback before transferring bodies: move the timeline marker to the end first (timeline.roll_to_end)",
        ));
    }
    let state = s.model.state();
    // A body is named as its component's first placement shows it; one the browser lists under
    // another placement of its component (`Cube (Part:2)`) is that body, moved from where that
    // placement shows it (#34651), as `component.copy_bodies` takes it.
    let mut placed = None;
    let mut out: Vec<Named> = Vec::with_capacity(names.len());
    for name in names {
        let named = if state.body(&name).is_some() {
            Named { own: name.clone(), given: name, at: None }
        } else {
            let placed = placed.get_or_insert_with(|| s.doc.body_frames_with_source(&state));
            let (_, own, _, path, _) = placed.iter().find(|(shown, ..)| *shown == name).ok_or_else(|| bad(cmd, format!("no body `{name}`")))?;
            Named { own: own.clone(), given: name, at: Some(path.clone()) }
        };
        if let Some(twin) = out.iter().find(|other| other.own == named.own) {
            let (name, twin) = (named.given.as_str(), twin.given.as_str());
            return Err(bad(cmd, format!("`{twin}` and `{name}` are one body shown in two placements of its component: list it once")));
        }
        out.push(named);
    }
    Ok(out)
}

fn transfer(s: &mut Session, named: &Named, to: u64, frames: &UniqueFrames, measured: &[Option<Stood>], cmd: &str) -> Result<u64> {
    let name = named.own.as_str();
    let state = s.model.state();
    let body = state.body(name).ok_or_else(|| bad(cmd, "body is missing"))?;
    let (from, maker) = (s.doc.model_body_component(body), body.feature);
    let doc = s.design_document();
    let unique = |component| {
        frames.get(&component).and_then(Option::as_ref).ok_or_else(|| {
            bad(cmd, "body transfer requires one source and destination placement; shared instances cannot preserve a unique world pose")
        })
    };
    // A body named as a placement shows it moves from that placement; one of a component placed
    // more than once named by its own name goes by its first placement, where the name is its
    // own: it moves from there.
    let first = match &named.at {
        Some(path) => Some((doc.path_transform(from, path).ok_or_else(|| bad(cmd, format!("`{name}` is not on that placement")))?, path.clone())),
        None => frames
            .get(&from)
            .is_some_and(Option::is_none)
            .then(|| doc.first_path(from))
            .and_then(|path| Some((doc.path_transform(from, &path)?, path))),
    };
    let first = first.map(|(frame, path)| (path, frame));
    let source = match &first {
        Some(placed) => placed,
        None => unique(from)?,
    };
    let destination = unique(to)?;
    let old = doc.model_body_offset(body).map(|offset| solidcraft_doc::mat_mul(&source.1, offset)).unwrap_or(source.1);
    let inv = solidcraft_doc::mat_inverse(&destination.1).ok_or_else(|| bad(cmd, "destination frame is not invertible"))?;
    let transform = solidcraft_doc::mat_mul(&inv, &old);
    if !solidcraft_doc::valid_transfer_matrix(&transform) {
        return Err(bad(cmd, "body transfer exceeds supported rigid coordinate range"));
    }
    let inherited = (!s.doc.appearances.bodies.contains_key(name)).then(|| s.doc.appearances.components.get(&from).cloned()).flatten();
    let paths: BTreeSet<u64> = source.0.iter().chain(&destination.0).copied().collect();
    let uncaptured = s.uncaptured_moves();
    let captures: Vec<_> = paths.into_iter().filter_map(|id| uncaptured.get(&id).map(|transform| (id, *transform))).collect();
    drop(uncaptured);
    if captures.iter().any(|(_, transform)| !solidcraft_doc::valid_transfer_matrix(transform)) {
        return Err(bad(cmd, "pending transfer position is not a supported rigid transform"));
    }
    drop(doc);
    for (id, transform) in captures {
        if let Some(occurrence) = s.doc_mut().occurrences.iter_mut().find(|occurrence| occurrence.id == id) {
            let prev = occurrence.transform;
            occurrence.transform = transform;
            occurrence.adjust_base_for_direct_move(&prev, &transform);
        }
        s.clear_pending_move(id);
    }
    if let Some(look) = inherited {
        s.doc_mut().appearances.bodies.insert(name.to_string(), look);
    }
    let id = s.doc_mut().add_feature(FeatureKind::BodyTransfer { bodies: vec![BodyName::from(name)], from, to, transform }, None)?;
    if let Some(feature) = s.doc_mut().feature_mut(id) {
        feature.component = to;
    }
    // What was measured of the body where it leaves from is where it arrives. Another placement of
    // the component it leaves has the body no more.
    measurements::follow(s, measured, |item, was| {
        if was.body != name {
            return;
        }
        if was.path != source.0 {
            item.gone = true;
            return;
        }
        item.component = to;
        item.path = destination.0.clone();
    });
    // Its notes go with it, on the placement it is in now (#34414).
    s.doc_mut().move_note_links(name, maker, &destination.0);
    Ok(id)
}

/// Put the converted beads of the welds between the bodies just transferred in components too, so that they still move
/// with their parts.
fn beads_follow(scratch: &mut Session, features: &mut Vec<u64>, cmd: &str) -> Result<()> {
    if scratch.doc.weld_bodies.is_empty() {
        return Ok(());
    }
    scratch.refresh();
    let beads = crate::cmd::weld::bodies_to_follow(scratch)?;
    let frames = unique_frames(scratch, cmd)?;
    // (what is measured on a bead follows it too, as on any other body)
    let measured = measurements::standing(scratch);
    for (bead, component) in beads {
        let bead = Named { given: bead.clone(), own: bead, at: None };
        features.push(transfer(scratch, &bead, component, &frames, &measured, cmd)?);
    }
    Ok(())
}

fn finish(s: &mut Session, scratch: &mut Session, features: &[u64], cmd: &str) -> Result<()> {
    scratch.refresh();
    for id in features {
        if let Some(error) = scratch.model.result(*id).and_then(|result| result.error.as_ref()) {
            return Err(bad(cmd, error));
        }
    }
    s.accept_computed(std::mem::take(scratch))?;
    Ok(())
}

pub(super) fn from_bodies(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "component.from_bodies";
    let bodies = body_names(s, p, cmd, false)?;
    let mut scratch = s.scratch();
    let measured = measurements::standing(&scratch);
    let parent = s.active_component;
    let mut made = Vec::new();
    let mut targets = Vec::new();
    for named in &bodies {
        let component = scratch.doc_mut().add_component(Some(&named.own), parent)?;
        targets.push(component);
    }
    // Each body's history goes first: a body that can't take it along is transferred as without it.
    let mut notices = Vec::new();
    let mut histories = vec![Vec::new(); bodies.len()];
    if bool_(p, "history").unwrap_or(false) {
        let found = super::body_history::Histories::of(s);
        scratch.active_component = s.active_component;
        for ((named, component), history) in bodies.iter().zip(&targets).zip(&mut histories) {
            match found.move_along(&mut scratch, &named.own, *component, &mut notices) {
                Ok(moved) => *history = moved,
                Err(why) => notices.push(format!("{} moved without its history: {why}", named.own)),
            }
        }
        // The moves above are part of this command's one undo step.
        scratch.undo.clear();
    }
    let frames = unique_frames(&scratch, cmd)?;
    let mut features = Vec::new();
    for ((named, component), history) in bodies.into_iter().zip(targets).zip(histories) {
        let feature = if history.is_empty() { Some(transfer(&mut scratch, &named, component, &frames, &measured, cmd)?) } else { None };
        features.extend(feature);
        made.push(BodyComponent { component, body: named.own, feature, history });
    }
    beads_follow(&mut scratch, &mut features, cmd)?;
    finish(s, &mut scratch, &features, cmd)?;
    super::reply(FromBodiesResult { components: made, notices, param_warnings: Vec::new() })
}

/// A placement path parameter (`component_path`: the target's placement to place by,
/// `from_path`: the source's placement to move from).
fn path_param(p: &Value, key: &str, cmd: &str) -> Result<Option<Vec<u64>>> {
    let Some(value) = p.get(key) else { return Ok(None) };
    value
        .as_array()
        .filter(|a| a.len() <= 64)
        .and_then(|a| a.iter().map(Value::as_u64).collect::<Option<Vec<_>>>())
        .map(Some)
        .ok_or_else(|| bad(cmd, format!("`{key}` must list 0..64 occurrence ids")))
}

pub(super) fn move_bodies(s: &mut Session, p: &Value) -> Result<Value> {
    move_at_boundary(s, p, false)
}

/// A solid constructor can attach its result immediately after the new feature,
/// including inside the scratch timeline used by Edit Feature.
pub(super) fn move_result(s: &mut Session, p: &Value) -> Result<Value> {
    move_at_boundary(s, p, true)
}

fn move_at_boundary(s: &mut Session, p: &Value, allow_boundary: bool) -> Result<Value> {
    let cmd = "component.move_bodies";
    let to = super::component(s, p, "component", cmd)?;
    let mut bodies = body_names(s, p, cmd, allow_boundary)?;
    let mut scratch = s.scratch();
    let measured = measurements::standing(&scratch);
    let mut frames = unique_frames(&scratch, cmd)?;
    // The target is placed by `component_path`, else its only placement, else the active one: a
    // component placed more than once gets the bodies in every instance, placed by that one.
    let given = path_param(p, "component_path", cmd)?;
    if given.is_some() || frames.get(&to).is_some_and(Option::is_none) {
        let placed = super::placing::placement_of(&scratch, &scratch.design_document(), to, given.as_deref(), "component_path", cmd)?;
        frames.insert(to, Some(placed));
    }
    // The bodies move from the placement named (`from_path`: one of several where their component
    // is placed), as that placement shows them.
    if let Some(path) = path_param(p, "from_path", cmd)? {
        let placed = scratch.design_document();
        let component = path
            .last()
            .and_then(|id| placed.occurrences.iter().find(|o| o.id == *id))
            .map(|o| o.component)
            .ok_or_else(|| bad(cmd, "`from_path` is no placement"))?;
        let frame = placed.path_transform(component, &path).ok_or_else(|| bad(cmd, "`from_path` is no placement"))?;
        // The placement named wins over the one a body's name shows (`Cube (Part:2)`): every body
        // of that component moves from `from_path`, as one named by its own name does.
        for named in &mut bodies {
            let shown_in =
                named.at.as_ref().and_then(|at| at.last()).and_then(|id| placed.occurrences.iter().find(|o| o.id == *id)).map(|o| o.component);
            if shown_in == Some(component) {
                named.at = None;
            }
        }
        drop(placed);
        frames.insert(component, Some((path, frame)));
    }
    let mut features = Vec::new();
    for named in &bodies {
        features.push(transfer(&mut scratch, named, to, &frames, &measured, cmd)?);
    }
    if !allow_boundary {
        beads_follow(&mut scratch, &mut features, cmd)?;
    }
    finish(s, &mut scratch, &features, cmd)?;
    let bodies: Vec<String> = bodies.into_iter().map(|named| named.own).collect();
    super::reply(MoveBodiesResult { bodies, component: to, features, param_warnings: Vec::new() })
}

#[cfg(test)]
#[path = "component_transfer_tests.rs"]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests;
