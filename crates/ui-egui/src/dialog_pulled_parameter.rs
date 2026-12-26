//! A size arrow pulled on a field that names a parameter (#41260). The pull changes the
//! parameter, not the field: the field shows `wall = 3 mm` while the window is open, and OK sets
//! `wall` to 3 mm and gives the feature `wall`, in one step for Undo. A parameter that is itself
//! only the name of another one passes the pull on to that one. A formula has no arrow, in the
//! field or in the parameter: a pull would replace it.
//!
//! A definition typed in the field (`wall = 3 mm`, #4071) names a new parameter and stays one: a
//! pull changes its value.

use serde_json::{Value, json};
use solidcraft_engine::doc::Document;
use solidcraft_engine::doc::expr::{self, Kind as ValueKind};

use crate::dialogs::Dialog;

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

/// An arrow has just written a number over the dialog's main value, which was `before`: put it
/// where it belongs when `before` names a parameter.
pub(crate) fn pulled(doc: &Document, d: &mut Dialog, before: &str) {
    let defined = expr::definition(before).map(|(name, _)| name.to_string());
    let named = if defined.is_none() { parameter(doc, before) } else { None };
    let Some(name) = defined.or_else(|| named.clone()) else { return };
    let Some((_, _, text)) = d.primary() else { return };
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
    let (_, _, text) = d.primary()?;
    let (name, value) = expr::definition(text)?;
    (name == parameter).then(|| (field, parameter, value.to_string()))
}

/// Give the field its own text back, once OK has set the parameter: the next window of the tool,
/// and this one after Apply, start from the name.
pub(crate) fn settle(d: &mut Dialog) {
    let pull = pull_of(d);
    d.extra.remove(PULLED);
    if let (Some((field, ..)), Some((_, _, text))) = (pull, d.primary()) {
        *text = field;
    }
}

/// Whether OK changes a parameter besides the feature.
pub(crate) fn changes(d: &Dialog) -> bool {
    d.extra.contains_key(PULLED) && pull_of(&mut d.clone()).is_some()
}

/// The dialog as it makes its feature, and the command that sets the parameter pulled, which runs
/// first. `None` when none was.
pub(crate) fn split(doc: &Document, d: &Dialog) -> Option<(Dialog, (String, Value))> {
    if !d.extra.contains_key(PULLED) {
        return None;
    }
    let mut own = d.clone();
    let (_, name, value) = pull_of(&mut own)?;
    settle(&mut own);
    let value = crate::length_input::expression(doc, &value, ValueKind::Length);
    Some((own, ("parameters.change".into(), json!({"name": name, "expression": value}))))
}
