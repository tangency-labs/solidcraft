//! Edges of a body as pieces of a guide rail or of a centerline (#15267): each picked edge is
//! included in a 3D sketch, linked, so the rail follows the edge through rebuilds and a design
//! saves the rail as curves of a sketch, as it does any other.

use std::borrow::Cow;

use cad_values::Vec3;
use serde_json::{Value, json};

use crate::params::{bad, str_, vec3};
use crate::{EngineError, Result, Session};

/// An edge given as a piece of a rail: a point on it, and the body it is on when named.
#[derive(Clone, PartialEq)]
struct EdgePick {
    at: Vec3,
    body: Option<String>,
}

/// The edge `piece` of a rail names (`{edge: [x, y, z], body?}`); `None` for a sketch curve.
fn edge_pick(piece: &Value) -> std::result::Result<Option<EdgePick>, String> {
    let Some(o) = piece.as_object().filter(|o| o.contains_key("edge")) else { return Ok(None) };
    if let Some(key) = o.keys().find(|k| !matches!(k.as_str(), "edge" | "body")) {
        let key: String = key.chars().take(64).collect();
        return Err(format!("a rail's edge takes `edge` and `body`, not `{key}`"));
    }
    let at = o.get("edge").and_then(vec3).filter(|q| q.is_finite()).ok_or("a rail's `edge` must be a point [x, y, z] on the edge")?;
    match o.get("body") {
        None | Some(Value::Null) => Ok(Some(EdgePick { at, body: None })),
        Some(Value::String(body)) => Ok(Some(EdgePick { at, body: Some(body.clone()) })),
        Some(_) => Err("a rail edge's `body` must be the name of a body".into()),
    }
}

/// `rail` as the checks of a rail's sketch curves read it: each edge piece stands as a curve of a
/// sketch, which it becomes. The error is the message.
pub(crate) fn edges_as_curves(rail: &Value) -> std::result::Result<Cow<'_, Value>, String> {
    let Some(pieces) = rail.get("curves").and_then(Value::as_array) else { return Ok(Cow::Borrowed(rail)) };
    let mut put = Vec::with_capacity(pieces.len().min(1001));
    let mut any = false;
    // One more than a rail takes: the check counts them.
    for piece in pieces.iter().take(1001) {
        if edge_pick(piece)?.is_some() {
            any = true;
            put.push(json!({"sketch": "edges", "curve": "edge"}));
        } else {
            put.push(piece.clone());
        }
    }
    if !any {
        return Ok(Cow::Borrowed(rail));
    }
    let own = pieces.iter().any(Value::is_string);
    let mut out = rail.clone();
    if let Some(o) = out.as_object_mut() {
        if !own && o.get("sketch").is_none_or(Value::is_null) {
            o.insert("sketch".into(), json!("edges"));
        }
        o.insert("curves".into(), Value::Array(put));
    }
    Ok(Cow::Owned(out))
}

/// Whether every piece of a centerline is an edge, which needs no `sketch`; an error (the message)
/// when only some are, since a centerline has one sketch.
pub(crate) fn centerline_of_edges(line: &Value) -> std::result::Result<bool, String> {
    let pieces = line.get("curves").and_then(Value::as_array).map(Vec::as_slice).unwrap_or_default();
    let mut edges = 0;
    for piece in pieces {
        edges += usize::from(edge_pick(piece)?.is_some());
    }
    match edges {
        0 => Ok(false),
        n if n > 1000 => Err("the centerline's `curves` must list 1…1000 curves in order".into()),
        n if n == pieces.len() => Ok(true),
        _ => Err("a centerline is either the curves of one sketch or a body's edges, not both".into()),
    }
}

/// `p` with the edges among the pieces of its `rails` and its `centerline` replaced by the linked
/// curves of one new 3D sketch that includes them. `p` itself when no edge is given.
pub(super) fn included<'a>(s: &mut Session, p: &'a Value, cmd: &str) -> Result<Cow<'a, Value>> {
    let lines = || p.get("rails").and_then(Value::as_array).into_iter().flatten().chain(p.get("centerline"));
    let mut edges: Vec<EdgePick> = Vec::new();
    for piece in lines().filter_map(|line| line.get("curves")?.as_array()).flatten() {
        if let Some(edge) = edge_pick(piece).map_err(|e| bad(cmd, e))?
            && !edges.contains(&edge)
        {
            edges.push(edge);
        }
    }
    if edges.is_empty() {
        return Ok(Cow::Borrowed(p));
    }
    if edges.len() > 1000 {
        return Err(bad(cmd, "the rails take at most 1000 edges"));
    }
    // What is wrong with a line's sketch curves is said before a sketch is made for its edges.
    for rail in p.get("rails").and_then(Value::as_array).into_iter().flatten() {
        super::features::rail_curves_form(cmd, &*edges_as_curves(rail).map_err(|e| bad(cmd, e))?)?;
    }
    if let Some(line) = p.get("centerline") {
        centerline_of_edges(line).map_err(|e| bad(cmd, e))?;
    }
    // A sweep that names no profile takes the sketch it would take without the edges, not theirs.
    // One with a body's edges as its profile makes its own sketch (`edge_profile`).
    let unnamed = matches!(cmd, "solid.sweep" | "surface.sweep")
        && p.get("sketch").is_none()
        && ["face", "profile_edges"].iter().all(|k| p.get(*k).is_none_or(Value::is_null));
    let profile = if unnamed { Some(super::features::feature_sketch(s, p, cmd)?) } else { None };
    let (sketch, curves) = sketch_of_edges(s, &edges, cmd)?;
    let curves_of = |piece: &Value| -> Option<&Vec<String>> {
        let edge = edge_pick(piece).ok()??;
        curves.get(edges.iter().position(|e| *e == edge)?)
    };
    let mut out = p.clone();
    if let Some((profile, given)) = profile.zip(out.as_object_mut()) {
        given.insert("sketch".into(), json!(profile));
    }
    if let Some(rails) = out.get_mut("rails").and_then(Value::as_array_mut) {
        for rail in rails.iter_mut().filter_map(Value::as_object_mut) {
            let Some(pieces) = rail.get("curves").and_then(Value::as_array).cloned() else { continue };
            if !pieces.iter().any(|piece| curves_of(piece).is_some()) {
                continue;
            }
            let mut put = Vec::with_capacity(pieces.len());
            for piece in &pieces {
                match curves_of(piece) {
                    Some(ids) => put.extend(ids.iter().map(|id| json!({"sketch": sketch, "curve": id}))),
                    None => put.push(piece.clone()),
                }
            }
            // A rail with no curve of its own sketch needs none named: it is the edges'.
            if rail.get("sketch").is_none_or(Value::is_null) && !pieces.iter().any(Value::is_string) {
                rail.insert("sketch".into(), json!(sketch));
            }
            rail.insert("curves".into(), Value::Array(put));
        }
    }
    if let Some(line) = out.get_mut("centerline").and_then(Value::as_object_mut)
        && let Some(pieces) = line.get("curves").and_then(Value::as_array)
    {
        let ids: Vec<&String> = pieces.iter().filter_map(curves_of).flatten().collect();
        if !ids.is_empty() {
            let ids = json!(ids);
            line.insert("sketch".into(), json!(sketch));
            line.insert("curves".into(), ids);
        }
    }
    Ok(Cow::Owned(out))
}

/// A 3D sketch that includes the picked `edges` as linked curves: its id and the ids of each
/// edge's curves.
fn sketch_of_edges(s: &mut Session, edges: &[EdgePick], cmd: &str) -> Result<(u64, Vec<Vec<String>>)> {
    let shown = s.world_state()?;
    let mut bodies = Vec::with_capacity(edges.len());
    for edge in edges {
        let at = edge.at;
        let body = match &edge.body {
            Some(name) => name.clone(),
            None => super::sketch_project::edge_owner(&shown, at)
                .map_err(|_| bad(cmd, "a rail's edge lies on edges of more than one body: name the one with its `body`"))?,
        };
        let Some(on) = shown.body(&body) else {
            let what = if body.is_empty() { format!("no body has an edge at [{}, {}, {}]", at.x, at.y, at.z) } else { format!("no body `{body}`") };
            return Err(bad(cmd, what));
        };
        if on.body.is_mesh() {
            return Err(bad(cmd, format!("`{body}` is a mesh, which has no edges to follow: convert it to a solid first")));
        }
        bodies.push(body);
    }
    drop(shown);
    let run = |s: &mut Session, id: &str, p: &Value| -> Result<Value> { (crate::find_command(id).ok_or_else(|| bad(cmd, id))?.run)(s, p) };
    let made = run(s, "sketch.create3d", &json!({}))?;
    let sketch = made.get("sketch").and_then(Value::as_u64).ok_or_else(|| bad(cmd, "could not start a 3D sketch for the rail's edges"))?;
    s.refresh();
    let mut curves = Vec::with_capacity(edges.len());
    for (edge, body) in edges.iter().zip(&bodies) {
        let picked = json!({"refs": [{"edge": [edge.at.x, edge.at.y, edge.at.z], "body": body}], "construction": false});
        // The point is where the edge is shown; the sketch reads it in its own component.
        let picked = crate::frames::to_local(s, "sketch.include_3d", &picked)?.unwrap_or(picked);
        let linked = run(s, "sketch.include_3d", &picked).map_err(|e| match e {
            EngineError::BadParams { msg, .. } => bad(cmd, msg),
            e => e,
        })?;
        let link = linked.pointer("/links/0").ok_or_else(|| bad(cmd, "a rail's edge could not be included"))?;
        let sk = super::sketch_store::read(&s.doc, sketch)?;
        let flat = link.get("curves").and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_str).map(str::to_string);
        let wires = str_(link, "link").map(|l| sk.link_wires(l)).unwrap_or_default();
        let mut ids: Vec<String> = flat.collect();
        for wire in wires.iter().filter_map(|w| sk.wires.get(*w)) {
            if !ids.contains(&wire.id) {
                ids.push(wire.id.clone());
            }
        }
        if ids.is_empty() {
            return Err(bad(cmd, "a rail's edge could not be included"));
        }
        curves.push(ids);
    }
    s.active_sketch = None;
    s.sketching_view = None;
    s.refresh();
    Ok((sketch, curves))
}
