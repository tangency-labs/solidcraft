//! Read the shared document appearance chain and replace exact saved overrides.

use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet};

use serde_json::{Value, json};
use solidcraft_doc::appearance::{AppearanceScope, AppearanceTarget, Look};

use crate::params::bad;
use crate::schema::appearance::{AppearanceChainResult, AppearanceReplaceResult, ChainStep, LookReply};
use crate::{Result, Session};

const MAX_TARGETS: usize = 10_000;

fn name<'a>(cmd: &str, value: &'a Value) -> Result<&'a str> {
    value.as_str().filter(|s| !s.is_empty() && s.len() <= 4096).ok_or_else(|| bad(cmd, "target name must have 1..4096 bytes"))
}

fn component(s: &Session, cmd: &str, value: &Value) -> Result<u64> {
    let key = match value {
        Value::String(_) => name(cmd, value)?.to_string(),
        Value::Number(_) => value.as_u64().ok_or_else(|| bad(cmd, "component must be a name or unsigned id"))?.to_string(),
        _ => return Err(bad(cmd, "component must be a name or unsigned id")),
    };
    // A placement's name (`K:2`) means its component, as appearance.assign takes it (#9740).
    s.component_or_placement(&key).map_err(|error| bad(cmd, error.to_string()))?.ok_or_else(|| bad(cmd, "unknown or root component"))
}

/// A face of `body`: its zero-based `model.faces` index, or the name listed there (#22984).
pub(super) fn face_index(s: &Session, cmd: &str, body: &str, face: &Value) -> Result<usize> {
    if face.is_string() {
        crate::cmd::face_ref_form(face).map_err(|why| bad(cmd, why))?;
        let name = face.as_str().unwrap_or_default();
        return solidcraft_doc::naming::locate_one(&s.model.state(), Some(body), name).map(|hit| hit.face).map_err(|why| bad(cmd, why));
    }
    face.as_u64().and_then(|f| usize::try_from(f).ok()).ok_or_else(|| bad(cmd, "face must be a zero-based unsigned index or a face name"))
}

pub(super) fn chain(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "appearance.chain";
    let target = p.get("target").and_then(Value::as_object).ok_or_else(|| bad(cmd, "give one target object"))?;
    // A placed copy's name (`KB (K:2)`) means the body it shows, as appearance.assign takes it
    // (#9740); a name that is neither is left for the chain to refuse.
    let body = target.get("body").map(|b| name(cmd, b).map(|n| s.own_body_name(n).unwrap_or_else(|| n.to_string()))).transpose()?;
    let target = match (body.as_deref(), target.get("face"), target.get("component")) {
        (Some(body), None, None) if target.len() == 1 => AppearanceTarget::Body(body),
        (Some(body), Some(face), None) if target.len() == 2 => AppearanceTarget::Face { body, face: face_index(s, cmd, body, face)? },
        (None, None, Some(id)) if target.len() == 1 => AppearanceTarget::Component(component(s, cmd, id)?),
        _ => return Err(bad(cmd, "target must be {body}, {body, face}, or {component}")),
    };
    let chain = s.doc.appearance_chain(&s.model.state(), target).map_err(|e| bad(cmd, e.to_string()))?;
    let reply = AppearanceChainResult {
        steps: chain.steps().into_iter().map(|(step, look)| ChainStep { step: step.to_string(), look: look.map(LookReply::from) }).collect(),
        active: chain.active().map(str::to_string),
        param_warnings: Vec::new(),
    };
    serde_json::to_value(reply).map_err(|e| bad(cmd, e.to_string()))
}

/// A saved in-design look's label is inert; a string explicitly selects a library
/// recipe. Reuse assignment's optical parsing rather than a second preset resolver.
fn look(cmd: &str, value: &Value) -> Result<Look> {
    let params = match value {
        Value::String(_) => Cow::Owned(json!({"appearance":name(cmd, value)?})),
        Value::Object(_) => Cow::Borrowed(value),
        _ => return Err(bad(cmd, "from and to must be library names or look objects")),
    };
    if let Some(opacity) = params.get("opacity")
        && opacity.as_f64().filter(|o| o.is_finite() && (0.0..=1.0).contains(o)).is_none()
    {
        return Err(bad(cmd, "opacity must be a finite number in 0..1"));
    }
    if let Some(appearance) = params.get("appearance") {
        name(cmd, appearance)?;
    }
    super::appearance_look(cmd, &params)?.ok_or_else(|| bad(cmd, "from and to require a look; use appearance.assign to clear"))
}

fn scope(s: &Session, cmd: &str, value: &Value) -> Result<AppearanceScope> {
    let object = value
        .as_object()
        .filter(|o| !o.is_empty() && o.keys().all(|k| matches!(k.as_str(), "bodies" | "components" | "features")))
        .ok_or_else(|| bad(cmd, "scope must contain bodies, components and/or features lists"))?;
    let list =
        |key: &str| -> Result<&Vec<Value>> { object.get(key).and_then(Value::as_array).ok_or_else(|| bad(cmd, "scope targets must be lists")) };
    let mut count = 0usize;
    for key in object.keys() {
        count = count.saturating_add(list(key)?.len());
        if count > MAX_TARGETS {
            return Err(bad(cmd, "scope has more than 10000 targets"));
        }
    }
    let mut scope = AppearanceScope::default();
    if object.contains_key("bodies") {
        let state = s.model.state();
        let bodies: BTreeSet<_> = state.bodies.iter().map(|b| b.name.as_str()).collect();
        // A placed copy's name means the body it shows (#9740). Built once, and only when a
        // name is not the model's own.
        let mut placed: Option<BTreeMap<String, String>> = None;
        for body in list("bodies")? {
            let body = name(cmd, body)?;
            let own = if bodies.contains(body) {
                body.to_string()
            } else {
                let placed = placed.get_or_insert_with(|| s.body_frames().iter().map(|(world, own, _)| (world.clone(), own.clone())).collect());
                placed.get(body).cloned().ok_or_else(|| bad(cmd, "unknown body in scope"))?
            };
            scope.bodies.insert(own);
        }
    }
    if object.contains_key("components") {
        // Build indexes once: 10000 repeated component targets must not scan a
        // 10000-component design once per target.
        let ids: BTreeSet<_> = s.doc.components.iter().map(|c| c.id).collect();
        let mut names = BTreeMap::new();
        for component in &s.doc.components {
            names.entry(component.name.as_str()).and_modify(|id| *id = None).or_insert(Some(component.id));
        }
        // A placement's name (`K:2`) means its component (#9740).
        let placements: BTreeMap<_, _> = s.doc.occurrences.iter().rev().map(|o| (o.name.as_str(), o.component)).collect();
        for target in list("components")? {
            let id = match target {
                Value::String(_) => {
                    let key = name(cmd, target)?;
                    if let Some(id) = key.parse::<u64>().ok().filter(|id| id.to_string() == key && ids.contains(id)) {
                        Some(id)
                    } else {
                        match names.get(key) {
                            Some(Some(id)) => Some(*id),
                            // Only an ambiguous name needs the full resolver's diagnostic. The
                            // usual bulk path remains indexed, rather than rescanning per target.
                            Some(None) => s.doc.resolve_component(key).map_err(|error| bad(cmd, error.to_string()))?,
                            None => placements.get(key).copied(),
                        }
                    }
                }
                Value::Number(_) => target.as_u64().filter(|id| ids.contains(id)),
                _ => None,
            }
            .filter(|id| *id != 0)
            .ok_or_else(|| bad(cmd, "unknown component in scope"))?;
            scope.components.insert(id);
        }
    }
    if object.contains_key("features") {
        // One index for all of them, as for the components.
        let ids: BTreeSet<_> = s.doc.features.iter().map(|f| f.id).collect();
        let mut names = BTreeMap::new();
        for feature in &s.doc.features {
            names.entry(feature.name.as_str()).and_modify(|id| *id = None).or_insert(Some(feature.id));
        }
        for target in list("features")? {
            let id = match target {
                Value::String(_) => match names.get(name(cmd, target)?) {
                    Some(Some(id)) => *id,
                    _ => crate::cmd::edit::feature_id(s, Some(target), cmd)?,
                },
                Value::Number(_) => target.as_u64().filter(|id| ids.contains(id)).ok_or_else(|| bad(cmd, "unknown feature in scope"))?,
                _ => return Err(bad(cmd, "unknown feature in scope")),
            };
            scope.features.insert(id);
        }
    }
    Ok(scope)
}

pub(super) fn replace(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "appearance.replace";
    s.doc.appearances.check_budget().map_err(|e| bad(cmd, e.to_string()))?;
    let from = look(cmd, p.get("from").ok_or_else(|| bad(cmd, "from is required"))?)?;
    let to = look(cmd, p.get("to").ok_or_else(|| bad(cmd, "to is required"))?)?;
    let scope = p.get("scope").map(|v| scope(s, cmd, v)).transpose()?;
    // Every validation and allocation completes before obtaining a mutable document.
    let replacement = s.doc.appearances.replacing(&from, &to, scope.as_ref()).map_err(|e| bad(cmd, e.to_string()))?;
    let count = if let Some((appearances, count)) = replacement {
        s.doc_mut().appearances = appearances;
        count
    } else {
        0
    };
    serde_json::to_value(AppearanceReplaceResult { count, param_warnings: Vec::new() }).map_err(|e| bad(cmd, e.to_string()))
}
