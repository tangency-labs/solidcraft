//! Extrude's New Component operation: a New Body extrude that belongs to a new component under
//! the active one, and the changes between New Component and the other operations when the
//! feature is edited.
//!
//! The component is the feature's owner rather than a later move of its bodies, so the bodies
//! follow the feature when parameters change how many there are or the feature is suppressed.

use serde_json::{Value, json};
use solidcraft_doc::{Document, FeatureKind, Operation};

use crate::params::{bad, bool_, str_};
use crate::{EngineError, Result, Session};

/// What a call asks about the component: `Some(true)` for New Component (`operation:
/// new_component`, or `new_component: true`), `Some(false)` for `new_component: false`, which
/// takes an edited feature out of the component it started, and `None` when it says nothing.
fn request(p: &Value, cmd: &str) -> Result<Option<bool>> {
    let operation = str_(p, "operation");
    let named = operation.is_some_and(Operation::names_new_component);
    let flag = bool_(p, "new_component");
    if named && flag == Some(false) {
        return Err(bad(cmd, "operation new_component and new_component: false contradict each other"));
    }
    if flag == Some(true) && !named && operation.is_some_and(|o| Operation::parse(o) != Some(Operation::NewBody)) {
        return Err(bad(cmd, "new_component: true makes new bodies: leave `operation` out, or give new_component"));
    }
    let wanted = if named { Some(true) } else { flag };
    if wanted != Some(true) && component_name(p).is_some() {
        return Err(bad(cmd, "`component_name` names the component of operation new_component"));
    }
    Ok(wanted)
}

fn component_name(p: &Value) -> Option<&str> {
    str_(p, "component_name").map(str::trim).filter(|name| !name.is_empty())
}

/// Makes a component under the active one and returns its id. The active component stays.
fn create(s: &mut Session, name: Option<&str>) -> Result<u64> {
    // Activated for the constructor that follows; the caller puts the active component back.
    let mut params = json!({"activate": true});
    if let (Some(name), Some(map)) = (name, params.as_object_mut()) {
        map.insert("name".into(), json!(name));
    }
    let reply = super::component::new_component(s, &params)?;
    reply.get("component").and_then(Value::as_u64).ok_or_else(|| EngineError::Other("the new component has no id".into()))
}

/// Runs the constructor `build` of the command `cmd` (`solid.extrude` or `solid.revolve`), in a
/// new component when `p` asks for one.
pub(super) fn construct(s: &mut Session, p: &Value, cmd: &str, build: fn(&mut Session, &Value) -> Result<Value>) -> Result<Value> {
    if request(p, cmd)? != Some(true) {
        return build(s, p);
    }
    let active = s.active_component;
    let path = s.active_occurrence_path.clone();
    let made = create(s, component_name(p)).and_then(|component| {
        let mut reply = build(s, p)?;
        // The component is new, so only the feature just made belongs to it, wherever the history marker put it.
        for feature in s.doc_mut().features.iter_mut().filter(|f| f.component == component) {
            feature.started_component = component;
        }
        if let Some(map) = reply.as_object_mut() {
            map.insert("component".into(), json!(component));
        }
        Ok(reply)
    });
    s.active_component = active;
    s.active_occurrence_path = path;
    made
}

/// What an edit of an extrude does to the component it belongs to.
pub(super) enum Change {
    /// Stays where it is. `Some`: the component it started takes this name.
    Stay(Option<(u64, String)>),
    /// Moves into a new component under its own.
    Start(Option<String>),
    /// Leaves the component it started, for that component's parent.
    Leave { from: u64, to: u64 },
}

/// Reads what the edit `params` of the extrude `id` ask about its component, and takes those
/// keys out of them: the constructor that rebuilds the feature never makes a component itself.
pub(super) fn plan(doc: &Document, id: u64, params: &mut Value, cmd: &str) -> Result<Change> {
    let wanted = request(params, cmd)?;
    let name = component_name(params).map(str::to_owned);
    if let Some(map) = params.as_object_mut() {
        map.remove("new_component");
        map.remove("component_name");
        if map.get("operation").and_then(Value::as_str).is_some_and(Operation::names_new_component) {
            map.insert("operation".into(), json!("new"));
        }
    }
    let started = doc.component_started_by(id);
    Ok(match (wanted, started) {
        (Some(true), Some(component)) => {
            let named = doc.components.iter().find(|c| c.id == component).map(|c| c.name.as_str());
            Change::Stay(name.filter(|name| named != Some(name.as_str())).map(|name| (component, name)))
        }
        (Some(true), None) => Change::Start(name),
        (Some(false), Some(from)) => {
            let to = doc.components.iter().find(|c| c.id == from).map_or(0, |c| c.parent);
            Change::Leave { from, to }
        }
        _ => Change::Stay(None),
    })
}

/// Applies `change` to the edited feature `id` in the trial `trial`, whose definition has
/// already been replaced. `left_frame` is the profile frame the constructor gave the rebuilt
/// feature, which a feature leaving its component takes.
///
/// A change that keeps New Body (New Component to or from New Body) only moves ownership, so it
/// is refused when it would give any body another shape or place, or break a later feature.
pub(super) fn apply(trial: &mut Session, id: u64, change: &Change, left_frame: Option<solidcraft_doc::Mat>, cmd: &str) -> Result<()> {
    let new_body = trial.doc.feature(id).is_some_and(|f| f.kind.can_start_component());
    match change {
        Change::Stay(None) => Ok(()),
        Change::Stay(Some((component, name))) => {
            trial.execute("component.rename", &json!({"component": component, "name": name}))?;
            Ok(())
        }
        Change::Start(name) => {
            if !new_body {
                return Err(bad(cmd, "New Component makes new bodies: it can't join, cut or intersect"));
            }
            let before = trial.doc.clone();
            let active = trial.active_component;
            let path = trial.active_occurrence_path.clone();
            let component = create(trial, name.as_deref());
            trial.active_component = active;
            trial.active_occurrence_path = path;
            let component = component?;
            let frame = {
                let kind = &trial.doc.feature(id).ok_or_else(|| bad(cmd, "feature"))?.kind;
                super::features::cross_component_profile_frame_for(trial, component, kind, &trial.model.state_before(id))
            };
            let from = trial.doc.feature(id).map_or(active, |f| f.component);
            carry_axis_path(trial, id, from, component);
            if let Some(feature) = trial.doc_mut().feature_mut(id) {
                feature.component = component;
                feature.started_component = component;
                feature.profile_frame = frame;
            }
            same_model(trial, before, id, cmd, "into a new component")
        }
        Change::Leave { from, to } => {
            // Its bodies are rebuilt in the parent's axes, so the component must still sit on
            // them: a turned shape can have the same volume, area, centre and box.
            if new_body && displaced(trial, *from) {
                return Err(bad(
                    cmd,
                    "can't move the feature out of its component: the component has been moved or turned (now or by a step in the history), or has a joint. To keep the feature in its component, choose New Component as the Operation. To take it out, move the component back, delete those steps and remove the joint first",
                ));
            }
            // An edited feature is made in the parent already.
            carry_axis_path(trial, id, *to, *from);
            let before = trial.doc.clone();
            carry_axis_path(trial, id, *from, *to);
            if let Some(feature) = trial.doc_mut().feature_mut(id) {
                feature.component = *to;
                feature.started_component = 0;
                feature.profile_frame = left_frame;
            }
            remove_if_unused(trial, *from)?;
            // Join, Cut and Intersect change the model on purpose; New Body must not.
            if new_body { same_model(trial, before, id, cmd, "out of its component") } else { Ok(()) }
        }
    }
}

/// Leads the path the feature `id` keeps with its axis to `to` instead of `from`, in the same
/// placement of the component that holds both.
fn carry_axis_path(trial: &mut Session, id: u64, from: u64, to: u64) {
    let doc = trial.doc.clone();
    let Some(feature) = trial.doc_mut().feature_mut(id) else { return };
    if let Some((_, path)) = feature.kind.placed_axis_mut().filter(|(_, path)| !path.is_empty())
        && let Some(carried) = super::component::move_features::carried_path(&doc, path, from, to)
    {
        *path = carried;
    }
}

/// Whether a placement of `component` is, or can be, anywhere but on its parent's axes: moved or
/// turned, with a move not captured yet, moved by a captured position step (which can turn it and
/// turn it back), or on a joint.
fn displaced(trial: &Session, component: u64) -> bool {
    let doc = &trial.doc;
    doc.occurrences.iter().filter(|o| o.component == component).any(|o| {
        let moved = o.transform.iter().flatten().zip(solidcraft_doc::IDENTITY.iter().flatten()).any(|(x, y)| (x - y).abs() > 1e-9);
        let jointed = doc.assembly.joints.iter().any(|j| [&j.a, &j.b].iter().any(|end| end.occurrence == o.id || end.inside.contains(&o.id)));
        let captured = doc.features.iter().any(|f| match &f.kind {
            FeatureKind::CapturePosition { moves, .. } => moves.iter().any(|m| m.occurrence == o.id),
            _ => false,
        });
        moved || jointed || captured || trial.pending_moves.contains_key(&o.id)
    })
}

/// Removes `component` when nothing is left that refers to it: no feature or sketch, no
/// component inside it, one placement, and no joint, joint origin, contact set or exploded move
/// on that placement. Otherwise it stays.
fn remove_if_unused(trial: &mut Session, component: u64) -> Result<()> {
    let doc = &trial.doc;
    let placements: Vec<u64> = doc.occurrences.iter().filter(|o| o.component == component).map(|o| o.id).collect();
    let jointed = doc
        .assembly
        .joints
        .iter()
        .any(|j| [&j.a, &j.b].iter().any(|end| placements.contains(&end.occurrence) || end.inside.iter().any(|o| placements.contains(o))));
    let placed = |o: u64| placements.contains(&o);
    let referred = doc.assembly.origins.iter().any(|o| o.origin.occurrences().any(placed))
        || doc.assembly.contact_sets.iter().any(|set| set.occurrences.iter().any(|o| placed(*o)))
        || doc.assembly.exploded.iter().any(|view| view.moves.iter().any(|(o, _)| placed(*o)));
    let used = placements.len() > 1
        || jointed
        || referred
        || doc.features.iter().any(|f| f.component == component)
        || doc.components.iter().any(|c| c.parent == component)
        || doc.occurrences.iter().any(|o| o.parent == component);
    if !used {
        trial.doc_mut().remove_component_tree(component)?;
        if trial.active_component == component {
            trial.active_component = 0;
            trial.active_occurrence_path = None;
        }
    }
    Ok(())
}

/// The whole timeline of `doc`, evaluated, whatever the history marker.
fn built(trial: &Session, doc: std::sync::Arc<Document>, marker: Option<usize>) -> Session {
    let mut session = trial.scratch();
    session.doc = doc;
    session.doc_mut().marker = marker;
    session.refresh();
    session
}

/// Whether the two sessions show the same bodies in the same places.
fn same_bodies(a: &Session, b: &Session) -> Result<bool> {
    let (a, b) = (a.world_state()?, b.world_state()?);
    if a.bodies.len() != b.bodies.len() {
        return Ok(false);
    }
    let close = |x: f64, y: f64| (x - y).abs() <= 1e-6 * x.abs().max(y.abs()).max(1.0);
    for body in &a.bodies {
        let Some(other) = b.body(&body.name) else { return Ok(false) };
        match (solidcraft_kernel::measure(&body.body), solidcraft_kernel::measure(&other.body)) {
            (Ok(x), Ok(y)) => {
                let corners =
                    |m: &solidcraft_kernel::BodyMeasure| [m.bbox.min.x, m.bbox.min.y, m.bbox.min.z, m.bbox.max.x, m.bbox.max.y, m.bbox.max.z];
                let centre = |m: &solidcraft_kernel::BodyMeasure| [m.centroid.x, m.centroid.y, m.centroid.z];
                if !close(x.volume, y.volume)
                    || !close(x.area, y.area)
                    || !corners(&x).iter().zip(corners(&y)).all(|(x, y)| close(*x, y))
                    || !centre(&x).iter().zip(centre(&y)).all(|(x, y)| close(*x, y))
                {
                    return Ok(false);
                }
            }
            // A body that can't be measured can't be shown to be unchanged.
            _ if body.body.same_shape(&other.body) => {}
            _ => return Ok(false),
        }
    }
    Ok(true)
}

/// Refuses the ownership change from `before` to `trial` when the model differs after any step
/// from the edited feature on: a feature that now fails, or a body with another shape or place,
/// even one a later step removes. The refusal names the first step that differs.
fn same_model(trial: &mut Session, before: std::sync::Arc<Document>, id: u64, cmd: &str, moving: &str) -> Result<()> {
    trial.refresh();
    let after = trial.doc.clone();
    let start = after.feature_index(id).unwrap_or(0);
    // The history marker at each step from the edited one, then the whole timeline.
    let markers = (start..after.features.len()).map(|index| Some(index + 1)).chain([None]);
    let mut old = built(trial, before.clone(), Some(start + 1));
    let mut new = built(trial, after.clone(), Some(start + 1));
    for marker in markers {
        for (session, doc) in [(&mut old, &before), (&mut new, &after)] {
            if session.doc.marker != marker {
                session.doc = doc.clone();
                session.doc_mut().marker = marker;
                session.refresh();
            }
        }
        let broken = new
            .doc
            .features
            .iter()
            .find(|f| new.model.result(f.id).is_some_and(|r| r.error.is_some()) && old.model.result(f.id).is_none_or(|r| r.error.is_none()))
            .map(|f| f.id);
        if broken.is_none() && same_bodies(&old, &new)? {
            continue;
        }
        let name = |feature: u64| after.feature(feature).map(|f| f.name.clone()).unwrap_or_default();
        let culprit = broken.or_else(|| marker.and_then(|m| after.features.get(m.saturating_sub(1))).map(|f| f.id));
        let edited = name(id);
        return Err(bad(
            cmd,
            match culprit {
                Some(culprit) if culprit != id => format!(
                    "can't move `{edited}` {moving}: `{}` would then give another result. Change or remove `{}` first, or keep the operation",
                    name(culprit),
                    name(culprit)
                ),
                _ => {
                    format!("can't move `{edited}` {moving}: its bodies would change shape or place. If the component was moved, move it back first")
                }
            },
        ));
    }
    Ok(())
}
