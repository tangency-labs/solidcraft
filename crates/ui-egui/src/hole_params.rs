//! A pull in the open Hole window, or in that of a plastic feature (#41267), of a size that is a
//! parameter's name changes the parameter (#41261). The field then holds both, `bore = 10 mm`, as a value typed into any field defines a
//! parameter: Esc, Undo and Cancel leave the design alone, and what is typed over it is the
//! feature's own number again. OK and the preview change the parameter first and then make the feature
//! with its name, as one step of Undo. The parameter can size the part as well: the feature's picks
//! then go by the names of what they lie on. A formula is never replaced: it has no handle.

use std::collections::BTreeSet;

use serde_json::{Value, json};
use solidcraft_engine::doc::Document;
use solidcraft_engine::doc::expr::{Kind as ValueKind, definition, is_literal};
use solidcraft_engine::doc::naming;
use solidcraft_engine::{Sel, Session, Snapshot, StepId};

use crate::dialogs::{Dialog, HoleOpts, Kind};
use crate::place_gizmo::hole::sizes::{self as hole, CS_ANGLE, KEYS};

/// What pulls in a hole's or a plastic feature's window have changed.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ParamPulls {
    /// The parameters whose value a pull has changed.
    names: BTreeSet<String>,
    /// The commands made from the window run after those parameters have changed: its picks go by
    /// name, as the parameters can move what they lie on.
    pub(crate) picks_by_name: bool,
}

/// The sizes of the window that are pulled in the model, by their keys.
fn keys(k: &Kind) -> &'static [&'static str] {
    if let Kind::Plastic(pl) = k { pl.sizes() } else { &KEYS }
}

/// The text of the size `key` of the open window.
pub(crate) fn text<'a>(k: &'a Kind, key: &str) -> Option<&'a str> {
    if let Kind::Plastic(pl) = k { pl.size(key) } else { hole::text(k, key) }
}

/// [`text`], for a pull or a value box to write.
pub(crate) fn text_mut<'a>(k: &'a mut Kind, key: &str) -> Option<&'a mut String> {
    if let Kind::Plastic(pl) = k { pl.size_mut(key) } else { hole::text_mut(k, key) }
}

/// The name of the size `key`, as the window has it.
pub(crate) fn label(k: &Kind, key: &str) -> &'static str {
    if let Kind::Plastic(_) = k { crate::dialogs_plastic::Pl::size_label(key) } else { hole::label(k, key) }
}

/// The names of the parameters pulls have changed in the window.
fn pulled(k: &Kind) -> Option<&BTreeSet<String>> {
    match k {
        Kind::Hole { opts, .. } => Some(&opts.pulls.names),
        Kind::Plastic(pl) => pl.pulls().map(|pulls| &pulls.names),
        _ => None,
    }
}

fn pulled_mut(k: &mut Kind) -> Option<&mut BTreeSet<String>> {
    match k {
        Kind::Hole { opts, .. } => Some(&mut opts.pulls.names),
        Kind::Plastic(pl) => pl.pulls_mut().map(|pulls| &mut pulls.names),
        _ => None,
    }
}

/// The parameter a pull has given a value in the field `text`: its name and the value.
fn changed<'a>(k: &Kind, text: &'a str) -> Option<(&'a str, &'a str)> {
    definition(text).filter(|(name, _)| pulled(k).is_some_and(|names| names.contains(*name)))
}

/// The parameter a pull of the field `text`, a value of the kind `kind`, changes: the one it
/// names, or the one an earlier pull did. None for a number or a formula, and for a parameter
/// that is a formula itself or whose value the design works out.
pub(crate) fn parameter<'a>(doc: &Document, k: &Kind, text: &'a str, kind: ValueKind) -> Option<&'a str> {
    if let Some((name, value)) = changed(k, text) {
        return is_literal(value).then_some(name);
    }
    let name = text.trim();
    let name = name.strip_prefix('#').unwrap_or(name);
    let own = doc.param(name).is_some_and(|p| !p.model && p.kind() == kind && is_literal(&p.expr));
    (own && !doc.is_driven_param(name)).then_some(name)
}

/// Whether a pull may replace the field `text`: a number, or a parameter it changes.
pub(crate) fn plain(doc: &Document, k: &Kind, text: &str, kind: ValueKind) -> bool {
    is_literal(text) || parameter(doc, k, text, kind).is_some()
}

/// The pull has written a number over the parameter `name` in the field `key`: every field of the
/// window that is the parameter gets it as the parameter's new value.
pub(crate) fn write(k: &mut Kind, key: &str, name: &str) {
    let Some(value) = text(k, key).map(str::to_owned) else { return };
    let now = format!("{name} = {value}");
    let same = |text: &str| definition(text).map_or_else(|| text.trim(), |(name, _)| name).trim_start_matches('#') == name;
    let fields: Vec<&str> = keys(k).iter().copied().filter(|other| *other == key || text(k, other).is_some_and(same)).collect();
    for field in fields {
        if let Some(text) = text_mut(k, field) {
            text.clone_from(&now);
        }
    }
    if let Some(pulled) = pulled_mut(k) {
        pulled.insert(name.to_owned());
    }
}

/// The new values of the parameters the window's fields change, by name, each with its unit.
fn changes(doc: &Document, k: &Kind) -> Vec<(String, String)> {
    let mut found: Vec<(String, String)> = Vec::new();
    for &key in keys(k) {
        let kind = if key == CS_ANGLE { ValueKind::Angle } else { ValueKind::Length };
        if let Some((name, value)) = text(k, key).and_then(|text| changed(k, text))
            && !found.iter().any(|(n, _)| n == name)
        {
            found.push((name.to_owned(), crate::length_input::expression(doc, value, kind)));
        }
    }
    found
}

/// The design's parameters as the window's fields change them, to read the other fields by. None
/// when they change none.
pub(crate) fn values(doc: &Document, k: &Kind) -> Option<Document> {
    let changes = changes(doc, k);
    if changes.is_empty() {
        return None;
    }
    let mut now = Document::new("");
    now.units.clone_from(&doc.units);
    now.params.clone_from(&doc.params);
    now.text_params.clone_from(&doc.text_params);
    for (name, value) in changes {
        if let Some(p) = now.params.iter_mut().find(|p| p.name == name) {
            p.expr = value;
        }
    }
    Some(now)
}

/// The field `text`, a value of the kind `kind`, with the parameters as `changed` ([`values`]) has
/// them; one that reads what only the design itself knows is as it is there.
pub(crate) fn read(doc: &Document, changed: Option<&Document>, text: &str, kind: ValueKind) -> Option<f64> {
    let eval = |doc: &Document| crate::length_input::eval(doc, text, kind).ok().filter(|v| v.is_finite());
    changed.and_then(eval).or_else(|| eval(doc))
}

/// How deep the window's Depth arrow stands (mm): at the face for a hole through all.
pub(crate) fn depth(doc: &Document, k: &Kind) -> Option<f64> {
    let Kind::Hole { depth, opts, .. } = k else { return None };
    if opts.all { Some(0.0) } else { read(doc, values(doc, k).as_ref(), depth, ValueKind::Length) }
}

/// The length of a plastic feature's Height or Length arrow (mm), with the parameters as the pulls
/// leave them. None for any other window.
pub(crate) fn plastic_height(doc: &Document, k: &Kind) -> Option<f64> {
    let Kind::Plastic(pl) = k else { return None };
    read(doc, values(doc, k).as_ref(), pl.height()?, ValueKind::Length)
}

/// The commands that change the parameters, and the window as it is once they have: its fields
/// name them again. None when no parameter is changed.
pub(crate) fn split(doc: &Document, d: &Dialog) -> Option<(Vec<(String, Value)>, Dialog)> {
    let changes = changes(doc, &d.kind);
    if changes.is_empty() {
        return None;
    }
    let commands = changes.into_iter().map(|(name, value)| ("parameters.change".to_owned(), json!({"name": name, "expression": value}))).collect();
    let mut then = d.clone();
    settle(&mut then.kind);
    match &mut then.kind {
        Kind::Hole { opts, .. } => opts.pulls.picks_by_name = true,
        Kind::Plastic(pl) => {
            if let Some(pulls) = pl.pulls_mut() {
                pulls.picks_by_name = true;
            }
        }
        _ => {}
    }
    Some((commands, then))
}

/// The place `at` of the window's `pick` for the hole's command: with the name of the face, edge
/// or vertex it lies on when the command runs after a parameter has changed, which can move it. A
/// pick whose name does not lead back to it stays the place alone.
pub(crate) fn picked(s: &Session, opts: &HoleOpts, pick: &Sel, at: Value) -> Value {
    if opts.pulls.picks_by_name { by_name(s, pick, at) } else { at }
}

/// The place `at` of `pick` with the name of what it lies on, or alone, as [`picked`] says.
pub(crate) fn by_name(s: &Session, pick: &Sel, at: Value) -> Value {
    match name_of(s, pick) {
        Some((on, name, body)) => json!({"point": at, on: name, "body": body}),
        None => at,
    }
}

/// The hole's reference edges `given`, each as [`picked`].
pub(crate) fn references(s: &Session, opts: &HoleOpts, d: &Dialog, mut given: Vec<Value>) -> Vec<Value> {
    if !opts.pulls.picks_by_name {
        return given;
    }
    let picks = crate::hole_refs::REFERENCES.iter().filter_map(|label| d.inputs.iter().find(|i| i.label == *label)?.items.first());
    let picks: Vec<(&Sel, Value)> =
        picks.filter_map(|pick| if let Sel::Edge { point, .. } = pick { Some((pick, json!([point.x, point.y, point.z]))) } else { None }).collect();
    for at in given.iter_mut().filter_map(Value::as_object_mut).flat_map(|r| r.iter_mut()).map(|(_, at)| at) {
        if let Some((pick, _)) = picks.iter().find(|(_, point)| point == at) {
            *at = picked(s, opts, pick, at.take());
        }
    }
    given
}

/// What `pick` lies on, as the command calls it, its name and its body's, when the name finds it
/// again.
fn name_of(s: &Session, pick: &Sel) -> Option<(&'static str, String, String)> {
    let st = crate::open_meshing::session_world(s);
    let (on, name, body) = match pick {
        Sel::Face { body, index, point } => {
            let name = naming::face_names(st.body(body)?).get(*index)?.clone();
            let found = naming::locate_level_face_on_body(&st, Some(body), &name, *point)?;
            ("face", (found.face == *index).then_some(name)?, body)
        }
        Sel::Edge { body, index, point } => {
            let b = st.body(body)?;
            let name = naming::edge_names(b).into_iter().nth(*index)?;
            let found = naming::locate_edge(b, &name, *point).ok()?;
            ("edge", (found.edge == *index).then_some(name)?, body)
        }
        Sel::Vertex { body, point } => {
            let b = st.body(body)?;
            let index = naming::vertex_index_at(b, *point)?;
            let name = naming::vertex_names(b).into_iter().nth(index)?;
            let found = naming::locate_vertex(b, &name, *point).ok()?;
            ("vertex", (found.vertex == index).then_some(name)?, body)
        }
        _ => return None,
    };
    Some((on, name, body.clone())).filter(|(_, name, _)| !name.is_empty())
}

/// The parameters are changed: the fields name them again.
pub(crate) fn settle(k: &mut Kind) {
    for &key in keys(k) {
        let name = text(k, key).and_then(|text| changed(k, text)).map(|(name, _)| name.to_owned());
        if let (Some(name), Some(text)) = (name, text_mut(k, key)) {
            *text = name;
        }
    }
    if let Some(pulled) = pulled_mut(k) {
        pulled.clear();
    }
}

/// Whether the window's fields change a parameter.
pub(crate) fn any(k: &Kind) -> bool {
    keys(k).iter().any(|key| text(k, key).and_then(|text| changed(k, text)).is_some())
}

/// Makes the steps of `undo` after the step `last` one step that takes back all of them: the
/// parameters' and the holes'. It is named after the last of them.
pub(crate) fn one_step(undo: &mut Vec<Snapshot>, last: Option<StepId>) {
    let kept = match last {
        Some(last) => undo.iter().position(|step| step.id == last).map(|i| i + 1),
        None => Some(0),
    };
    let Some(kept) = kept.filter(|kept| undo.len() > kept + 1) else { return };
    let label = undo.last().map(|step| step.label.clone());
    let steps = undo.iter().skip(kept).map(|step| step.steps).sum();
    undo.truncate(kept + 1);
    if let (Some(first), Some(label)) = (undo.last_mut(), label) {
        (first.label, first.steps) = (label, steps);
    }
}
