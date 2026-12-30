//! Size arrows pulled on fields that name a parameter (#41195). The pull changes the parameter,
//! not the field: the field keeps the name, the window holds the parameter's new value, and the
//! preview, the arrows and the marker read it. OK sets the parameter and makes the shape in one
//! step for Undo; Cancel drops the value. Every field with the same name follows, and so does a
//! formula with it.
//!
//! What a pull may change is the rule Shell, Dome and Bounding Solid have too: a parameter that
//! holds a plain number, also through another one that is only its name. One that holds a formula
//! is left alone, as a formula in the field is. A parameter keeps its unit: 2 in pulled to 76.2 mm
//! is 3 in.

use std::cell::RefCell;
use std::sync::{Arc, Weak};

use serde_json::{Map, Value, json};
use solidcraft_engine::doc::Document;
use solidcraft_engine::doc::expr::{self, Kind as ValueKind};

use super::sizes;
use crate::SolveApp;
use crate::dialogs::Dialog;

/// Where the dialog keeps the values the arrows gave its parameters: name to value. Not a
/// parameter of the shape: OK sends them as their own command ([`split`]).
pub(crate) const PULLED: &str = "size_parameters";

/// The parameter a pull on the field `text` changes: the one it names, or the one that one names.
/// None for a number, a formula, or a name whose value is not a plain number.
pub(crate) fn target(doc: &Document, d: &Dialog, text: &str) -> Option<String> {
    let mut name = bare_name(text)?;
    let known = doc.all_param_exprs();
    let edited = d.editing.and_then(|(id, _)| doc.feature(id));
    // No more steps than there are parameters: two that name each other have no value.
    for _ in 0..known.len() {
        let (_, value, kind) = known.iter().find(|(known, ..)| *known == name)?;
        // The edited shape's own inputs are the window's fields, which OK writes.
        let own = edited.is_some_and(|f| f.param_names.contains(&name));
        if own || !matches!(kind, ValueKind::Length | ValueKind::Unitless) || doc.is_driven_param(&name) {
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

/// Whether the value of `text` changes with the parameter `name`, by itself or through others.
pub(super) fn uses(doc: &Document, text: &str, name: &str) -> bool {
    let known = doc.all_param_exprs();
    let mut open = expr::references(text);
    let mut seen = std::collections::BTreeSet::new();
    while let Some(next) = open.pop() {
        if next == name {
            return true;
        }
        if let Some((_, value, _)) = known.iter().find(|(known, ..)| *known == next)
            && seen.insert(next)
        {
            open.extend(expr::references(value));
        }
    }
    false
}

/// The values the window holds for the parameters its fields still name. One whose field was typed
/// over is the shape's own size again.
fn changes(doc: &Document, d: &Dialog) -> Vec<(String, String)> {
    let Some(held) = d.extra.get(PULLED).and_then(Value::as_object) else { return Vec::new() };
    let named: Vec<String> = sizes::texts(d).into_iter().filter_map(|text| target(doc, d, text)).collect();
    let kept = held.iter().filter(|(name, _)| named.contains(name));
    kept.filter_map(|(name, value)| Some((name.clone(), value_of(doc, name, value.as_str()?)))).collect()
}

/// `text` as the value of the parameter `name`, which may be another feature's named input: a bare number typed for a length is in the
/// design's unit.
fn value_of(doc: &Document, name: &str, text: &str) -> String {
    match doc.all_param_exprs().into_iter().find(|(known, ..)| known == name).map(|(.., kind)| kind) {
        Some(ValueKind::Unitless) => text.trim().to_string(),
        _ => crate::length_input::expression(doc, text, ValueKind::Length),
    }
}

/// A design with other values for some parameters, kept while neither changes: it is read for every
/// size on every frame.
struct Kept {
    from: Weak<Document>,
    changes: Vec<(String, String)>,
    made: Option<Arc<Document>>,
}

/// How many are kept: the window's, and two for each parameter that moves more than its own wall
/// (a wedge has seven).
const KEPT: usize = 16;

thread_local! {
    static DOCUMENTS: RefCell<Vec<Kept>> = const { RefCell::new(Vec::new()) };
}

/// `doc` with `changes` to its parameters; none while one of them has no value.
fn changed(doc: &Arc<Document>, changes: Vec<(String, String)>) -> Option<Arc<Document>> {
    if changes.is_empty() {
        return Some(doc.clone());
    }
    let from = Arc::downgrade(doc);
    let known = DOCUMENTS.with(|kept| {
        let kept = kept.borrow();
        kept.iter().find(|k| Weak::ptr_eq(&k.from, &from) && k.changes == changes).map(|k| k.made.clone())
    });
    if let Some(made) = known {
        return made;
    }
    let mut next = (**doc).clone();
    let made = next.change_params_atomic(&changes).is_ok().then(|| Arc::new(next));
    DOCUMENTS.with(|kept| {
        let mut kept = kept.borrow_mut();
        kept.retain(|k| Weak::ptr_eq(&k.from, &from));
        if kept.len() >= KEPT {
            kept.remove(0);
        }
        kept.push(Kept { from, changes, made: made.clone() });
    });
    made
}

/// The design as the window shows it: with the values its arrows gave the parameters. None while
/// one typed beside its arrow has no value yet.
pub(super) fn shown_document(app: &SolveApp, d: &Dialog) -> Option<Arc<Document>> {
    let doc = &app.session.doc;
    changed(doc, changes(doc, d))
}

/// [`shown_document`], or the design as it is.
pub(super) fn document(app: &SolveApp, d: &Dialog) -> Arc<Document> {
    shown_document(app, d).unwrap_or_else(|| app.session.doc.clone())
}

/// [`shown_document`] with the parameter `name` at `mm`.
pub(super) fn document_at(app: &SolveApp, d: &Dialog, name: &str, mm: f64) -> Option<Arc<Document>> {
    let doc = &app.session.doc;
    let mut changes = changes(doc, d);
    changes.retain(|(known, _)| known != name);
    changes.push((name.to_string(), written(doc, name, mm)));
    changed(doc, changes)
}

/// The length `mm` as the parameter `name` holds it: in its own unit, or as a plain number, which
/// is read in the design's unit, where it has none.
fn written(doc: &Document, name: &str, mm: f64) -> String {
    let design = crate::length_input::unit(doc);
    let known = doc.all_param_exprs().into_iter().find(|(known, ..)| known == name);
    if let Some((.., ValueKind::Unitless)) = known {
        let text = crate::length_input::in_unit(design, mm);
        return text.split_once(' ').map_or(text.clone(), |(number, _)| number.to_string());
    }
    let is_length = |unit: &&str| matches!(expr::unit_info(unit), Some((ValueKind::Length, _)));
    let value = known.map(|(_, value, _)| value).unwrap_or_default();
    let typed = value.trim().rsplit(|c: char| !c.is_alphabetic()).next().filter(is_length);
    let unit = typed.or_else(|| doc.param(name).map(|p| p.unit.trim()).filter(is_length)).unwrap_or(design);
    crate::length_input::in_unit(unit, mm)
}

/// An arrow gave the parameter `name` the length `text`, written in the design's unit.
pub(crate) fn pulled(doc: &Document, d: &mut Dialog, name: &str, text: &str) {
    let Ok(mm) = crate::length_input::eval(doc, text, ValueKind::Length) else { return };
    hold(d, name, written(doc, name, mm));
}

fn hold(d: &mut Dialog, name: &str, value: String) {
    let held = d.extra.entry(PULLED).or_insert_with(|| json!({}));
    if let Some(held) = held.as_object_mut() {
        held.insert(name.to_string(), json!(value));
    }
}

/// What the box beside the arrow shows for the parameter `name` once it was pulled: `h = 30 mm`.
pub(crate) fn shown(d: &Dialog, name: &str) -> Option<String> {
    let value = d.extra.get(PULLED)?.get(name)?.as_str()?;
    Some(format!("{name} = {value}"))
}

/// `text` was typed over what [`shown`] gave for the parameter of the field `key`: another value
/// for the parameter while it still says `h = `, else the field's own.
pub(crate) fn typed(d: &mut Dialog, key: &str, name: &str, text: String) {
    // Not trimmed: a space is typed before what follows it.
    let value = text.trim_start().strip_prefix(name).and_then(|rest| rest.trim_start().strip_prefix('='));
    if let Some(value) = value {
        hold(d, name, value.strip_prefix(' ').unwrap_or(value).to_string());
    } else if let Some(field) = sizes::text_mut(d, key) {
        *field = text;
    }
}

/// Whether OK changes a parameter besides the shape.
pub(crate) fn any(doc: &Document, d: &Dialog) -> bool {
    d.extra.contains_key(PULLED) && !changes(doc, d).is_empty()
}

/// The values are in the design: the next shape of a window that stays open starts from there.
pub(crate) fn settle(d: &mut Dialog) {
    d.extra.remove(PULLED);
}

/// The dialog as it makes its shape, and the command that sets the parameters pulled. None when
/// none was.
pub(crate) fn split(doc: &Document, d: &Dialog) -> Option<(Dialog, Option<(String, Value)>)> {
    if !d.extra.contains_key(PULLED) {
        return None;
    }
    let changes: Map<String, Value> = changes(doc, d).into_iter().map(|(name, value)| (name, json!(value))).collect();
    let mut own = d.clone();
    settle(&mut own);
    Some((own, (!changes.is_empty()).then(|| ("parameters.change".into(), json!({"changes": changes})))))
}

/// `commands` with the one that sets the parameters: first, so the shape is only ever made with
/// the sizes the window shows. A shape that is placed from edges of the model finds them where
/// they were picked, before the parameter can move them, and follows them from there. An axis typed
/// as `{origin, dir}` or `{x, y, z}` finds nothing in the model.
pub(crate) fn with_parameters(mut commands: Vec<(String, Value)>, parameters: (String, Value)) -> Vec<(String, Value)> {
    let picks_edges = commands.first().is_some_and(|(command, params)| {
        let params = if command == "timeline.redefine" { params.get("params").unwrap_or(params) } else { params };
        let has = |axis: &Value, keys: &[&str]| keys.iter().any(|key| axis.get(*key).is_some());
        let typed = |axis: &Value| has(axis, &["dir", "x", "y", "z"]) && !has(axis, &["type", "edge", "face"]);
        params.get("references").is_some() || params.get("axis").is_some_and(|axis| axis.is_object() && !typed(axis))
    });
    let at = if picks_edges { commands.len() } else { 0 };
    commands.insert(at, parameters);
    commands
}
