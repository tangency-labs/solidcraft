//! A size arrow pulled on a field that names a parameter (#41260). The pull changes the
//! parameter, not the field: the field shows `wall = 3 mm` while the window is open, and OK sets
//! `wall` to 3 mm and gives the feature `wall`, in one step for Undo. A parameter that is itself
//! only the name of another one passes the pull on to that one. A formula has no arrow, in the
//! field or in the parameter: a pull would replace it.
//!
//! A definition typed in the field (`wall = 3 mm`, #4071) names a new parameter and stays one: a
//! pull changes its value.

use serde_json::{Value, json};
use solidcraft_engine::Sel;
use solidcraft_engine::doc::expr::{self, Kind as ValueKind};
use solidcraft_engine::doc::{Document, ModelState, naming};

use crate::dialogs::{Dialog, Kind};

/// Where the dialog keeps the parameter an arrow was pulled on: the field's own text and the
/// parameter the pull changes.
pub(crate) const PULLED: &str = "pulled_parameter";

/// Whether an arrow may be pulled on a field that holds `text`: a number, the name of a parameter
/// that is one, or a definition of one.
pub(crate) fn may_pull(doc: &Document, text: &str) -> bool {
    is_number(doc, text) || parameter(doc, text).is_some()
}

/// Whether `text` is a plain number, on its own or as the value of a definition.
fn is_number(doc: &Document, text: &str) -> bool {
    let value = expr::definition(text).map_or(text, |(_, value)| value);
    expr::is_literal(value) && crate::length_input::eval(doc, value, ValueKind::Length).is_ok()
}

/// The parameter a pull on the field `text` changes: the one it names, or the one that one names.
fn parameter(doc: &Document, text: &str) -> Option<String> {
    let known = doc.all_param_exprs();
    let mut name = bare_name(text)?;
    // No more steps than there are parameters: two that name each other have no value.
    for _ in 0..known.len() {
        let (_, value, kind) = known.iter().find(|(known, ..)| *known == name)?;
        if *kind != ValueKind::Length || doc.is_driven_param(&name) {
            return None;
        }
        if expr::is_literal(value) {
            return Some(name);
        }
        name = bare_name(value)?;
    }
    None
}

/// The parameter `text` is the name of, and nothing else.
fn bare_name(text: &str) -> Option<String> {
    let text = text.trim();
    let text = text.strip_prefix('=').unwrap_or(text).trim();
    let text = text.strip_prefix('#').unwrap_or(text);
    match expr::references(text).as_slice() {
        [name] if name == text => Some(name.clone()),
        _ => None,
    }
}

/// The size that can drive a parameter. Extrude's main field is its axial distance.
/// Thin hides the offset. Keep its text accessible for cleanup after Apply.
fn size_text(d: &mut Dialog) -> Option<&mut String> {
    if !matches!(d.kind, Kind::Extrude { .. }) {
        return d.primary().map(|(_, _, text)| text);
    }
    match &mut d.kind {
        Kind::Extrude { profile_offset, .. } => Some(profile_offset),
        _ => None,
    }
}

/// An arrow has just written a number over the dialog's size, which was `before`: put it
/// where it belongs when `before` names a parameter.
pub(crate) fn pulled(doc: &Document, d: &mut Dialog, before: &str) {
    if matches!(d.kind, Kind::Extrude { thin: true, .. }) {
        return;
    }
    let defined = expr::definition(before).map(|(name, _)| name.to_string());
    let named = if defined.is_none() { parameter(doc, before) } else { None };
    let Some(name) = defined.or_else(|| named.clone()) else { return };
    let Some(text) = size_text(d) else { return };
    if text == before || expr::definition(text).is_some() {
        return;
    }
    *text = format!("{name} = {text}");
    if named.is_some() {
        d.extra.insert(PULLED.into(), json!({"field": before.trim(), "parameter": name}));
    }
}

/// The field's own text, the parameter pulled and its new value, while the field still says so:
/// anything else typed over it is the feature's own value again.
fn pull_of(d: &mut Dialog) -> Option<(String, String, String)> {
    let pulled = d.extra.get(PULLED)?;
    let word = |key: &str| pulled.get(key).and_then(Value::as_str).map(str::to_owned);
    let (field, parameter) = (word("field")?, word("parameter")?);
    let text = size_text(d)?;
    let (name, value) = expr::definition(text)?;
    (name == parameter).then(|| (field, parameter, value.to_string()))
}

/// Give the field its own text back, once OK has set the parameter: the next window of the tool,
/// and this one after Apply, start from the name.
pub(crate) fn settle(d: &mut Dialog) {
    let pull = pull_of(d);
    d.extra.remove(PULLED);
    if let (Some((field, ..)), Some(text)) = (pull, size_text(d)) {
        *text = field;
    }
}

/// A hidden profile offset can still contain the temporary definition from a pull.
/// Restore the name on Apply, but never send the change to the model for Thin.
fn active(d: &Dialog) -> bool {
    d.extra.contains_key(PULLED) && !matches!(d.kind, Kind::Extrude { thin: true, .. })
}

/// Whether OK changes a parameter besides the feature.
pub(crate) fn changes(d: &Dialog) -> bool {
    active(d) && pull_of(&mut d.clone()).is_some()
}

/// The dialog as it makes its feature, and the command that sets the parameter pulled, which runs
/// first. `None` when none was.
pub(crate) fn split(doc: &Document, d: &Dialog) -> Option<(Dialog, (String, Value))> {
    if !active(d) {
        return None;
    }
    let mut own = d.clone();
    let (_, name, value) = pull_of(&mut own)?;
    settle(&mut own);
    let value = crate::length_input::expression(doc, &value, ValueKind::Length);
    Some((own, ("parameters.change".into(), json!({"name": name, "expression": value}))))
}

/// The dialog's `commands`, to run after the parameter has changed: they give the picked faces by
/// name. The parameter can also size the part under them, which moves a face away from the point it
/// was picked at. A face whose name does not lead back to it alone keeps its point.
pub(crate) fn follow_faces(st: &ModelState, d: &Dialog, commands: &mut [(String, Value)]) {
    let picks = d.inputs.first().map(|input| input.items.as_slice()).unwrap_or_default();
    let named: Vec<Option<String>> = picks.iter().filter(|pick| matches!(pick, Sel::Face { .. })).map(|pick| name_of(st, pick)).collect();
    for (command, params) in commands {
        let params = if command == "timeline.redefine" { params.get_mut("params") } else { Some(params) };
        let Some(params) = params.and_then(Value::as_object_mut) else { continue };
        if let Some(faces) = params.get_mut("faces").and_then(Value::as_array_mut)
            && faces.len() == named.len()
        {
            for (face, name) in faces.iter_mut().zip(&named) {
                if let Some(name) = name {
                    *face = json!(name);
                }
            }
        }
        if let (Some(face), [Some(name)]) = (params.get_mut("face"), named.as_slice()) {
            *face = json!(name);
        }
    }
}

/// The name of a picked face, when it finds that face and no other.
fn name_of(st: &ModelState, pick: &Sel) -> Option<String> {
    let Sel::Face { body, index, .. } = pick else { return None };
    let name = naming::face_names(st.body(body)?).get(*index).filter(|name| !name.is_empty())?.clone();
    let found = naming::locate_one(st, Some(body), &name).ok()?;
    (found.face == *index).then_some(name)
}
