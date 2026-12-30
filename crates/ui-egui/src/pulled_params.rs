//! A pull in the model of a surface tool's value that is a parameter's name changes the parameter
//! (#41263). The field then holds both, `reach = 15 mm`, as a value typed into any field defines a
//! parameter: Esc, Undo and Cancel leave the design alone, and what is typed over it is the
//! feature's own value again. OK and the preview change the parameter and make the feature with its
//! name, as one step of Undo. A formula is never replaced: it has no handle.

use serde_json::{Value, json};
use solidcraft_engine::doc::Document;
use solidcraft_engine::doc::ParamUser;
use solidcraft_engine::doc::expr::{Kind as ValueKind, definition, is_literal};

use crate::dialogs::{Dialog, Kind};
use crate::dialogs_surface::Surf;

/// A value of a surface tool that a handle in the model sets.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Field {
    Distance,
    /// The angle a strip leaves its edge at, a surface revolve's, or an extrude's taper.
    Angle,
    /// A surface revolve's angle to its other side.
    Angle2,
}

const FIELDS: [Field; 3] = [Field::Distance, Field::Angle, Field::Angle2];

impl Field {
    fn kind(self) -> ValueKind {
        if self == Field::Distance { ValueKind::Length } else { ValueKind::Angle }
    }
}

/// The window's text for `field`; `None` where the tool has no such handle.
pub(crate) fn text(d: &Dialog, field: Field) -> Option<&str> {
    let Kind::Surface(k) = &d.kind else { return None };
    match (field, k) {
        (Field::Distance, Surf::Extend { distance, .. } | Surf::Ruled { distance, .. }) => Some(distance),
        (Field::Distance, Surf::OffsetCurve(o)) => Some(&o.distance),
        (Field::Angle, Surf::Extend { angle, .. } | Surf::Ruled { angle, .. } | Surf::Revolve { angle, .. }) => Some(angle),
        (Field::Angle, Surf::Extrude { taper, .. }) => Some(taper),
        (Field::Angle2, Surf::Revolve { .. }) => d.extra.get("angle2").and_then(Value::as_str),
        _ => None,
    }
}

/// Puts `now` in the window's `field`.
pub(crate) fn set(d: &mut Dialog, field: Field, now: String) {
    if field == Field::Angle2 {
        d.extra.insert("angle2".into(), Value::String(now));
        return;
    }
    let Kind::Surface(k) = &mut d.kind else { return };
    match (field, k) {
        (Field::Distance, Surf::Extend { distance, .. } | Surf::Ruled { distance, .. }) => *distance = now,
        (Field::Distance, Surf::OffsetCurve(o)) => o.distance = now,
        (Field::Angle, Surf::Extend { angle, .. } | Surf::Ruled { angle, .. } | Surf::Revolve { angle, .. }) => *angle = now,
        (Field::Angle, Surf::Extrude { taper, taper_present, .. }) => {
            *taper = now;
            *taper_present = true;
        }
        _ => {}
    }
}

/// The parameter a pull has given a value in the field `text`: its name and the value.
fn changed<'a>(d: &Dialog, text: &'a str) -> Option<(&'a str, &'a str)> {
    definition(text).filter(|(name, _)| d.pulled.contains(*name))
}

/// The parameter a pull of `field` changes: the one the field names, or the one an earlier pull
/// did. None for a number or a formula, and for a parameter that is a formula itself or whose value
/// the design works out.
pub(crate) fn parameter<'a>(doc: &Document, d: &'a Dialog, field: Field) -> Option<&'a str> {
    let text = text(d, field)?;
    if let Some((name, value)) = changed(d, text) {
        return is_literal(value).then_some(name);
    }
    let name = text.trim();
    let name = name.strip_prefix('#').unwrap_or(name);
    let own = doc.param(name).is_some_and(|p| !p.model && p.kind() == field.kind() && is_literal(&p.expr));
    (own && !doc.is_driven_param(name)).then_some(name)
}

/// Whether a handle may set `field`: it holds a number, or a parameter a pull changes.
pub(crate) fn free(doc: &Document, d: &Dialog, field: Field) -> bool {
    text(d, field).is_some_and(is_literal) || parameter(doc, d, field).is_some()
}

/// What `field` comes to, in mm or radians.
pub(crate) fn value(doc: &Document, d: &Dialog, field: Field) -> Option<f64> {
    crate::length_input::eval(doc, text(d, field)?, field.kind()).ok().filter(|v| v.is_finite())
}

/// The number a pull gave `field`. Over the parameter `name`, every field of the window that is the
/// parameter gets the number as the parameter's new value.
pub(crate) fn pull(d: &mut Dialog, field: Field, name: Option<&str>, number: &str) {
    let Some(name) = name else { return set(d, field, number.to_owned()) };
    let same = |text: &str| definition(text).map_or_else(|| text.trim(), |(name, _)| name).trim_start_matches('#') == name;
    for other in FIELDS {
        if other == field || text(d, other).is_some_and(same) {
            set(d, other, format!("{name} = {number}"));
        }
    }
    d.pulled.insert(name.to_owned());
}

/// The new values of the parameters the window's fields change, by name, each with its unit.
fn changes(doc: &Document, d: &Dialog) -> Vec<(String, String)> {
    let mut found: Vec<(String, String)> = Vec::new();
    for field in FIELDS {
        if let Some((name, value)) = text(d, field).and_then(|text| changed(d, text))
            && !found.iter().any(|(n, _)| n == name)
        {
            found.push((name.to_owned(), crate::length_input::expression(doc, value, field.kind())));
        }
    }
    found
}

/// Whether the window's fields change a parameter.
pub(crate) fn any(d: &Dialog) -> bool {
    FIELDS.into_iter().any(|field| text(d, field).and_then(|text| changed(d, text)).is_some())
}

/// The commands that change the parameters, the window as it is without them, and whether they run
/// first. None when no parameter is changed.
///
/// A parameter nothing else uses is changed first, so the feature is made with its new value alone.
/// One that shapes the rest of the design as well could move what is picked: the feature is then
/// made where its picks are, and follows them by their names when the parameter changes after it.
pub(crate) fn split(doc: &Document, d: &Dialog) -> Option<(Vec<(String, Value)>, Dialog, bool)> {
    let changes = changes(doc, d);
    if changes.is_empty() {
        return None;
    }
    let first = !changes.iter().any(|(name, _)| used_elsewhere(doc, name, d.editing.map(|(id, _)| id)));
    let commands = changes.into_iter().map(|(name, value)| ("parameters.change".to_owned(), json!({"name": name, "expression": value}))).collect();
    let mut window = d.clone();
    settle(&mut window);
    Some((commands, window, first))
}

/// Whether anything but the feature `edited` reads the parameter `name`.
fn used_elsewhere(doc: &Document, name: &str, edited: Option<u64>) -> bool {
    let own = |input: &str| edited.and_then(|id| doc.feature(id)).is_some_and(|f| f.param_names.iter().any(|n| n == input));
    doc.param_readers(name).iter().any(|user| match user {
        ParamUser::Parameter { name } => !own(name),
        ParamUser::Feature { feature, .. } => Some(*feature) != edited,
        _ => true,
    })
}

/// The window's fields without the parameters' new values: each names its parameter again. An offset
/// curve's distance is a number in its sketch, so it is the new value.
pub(crate) fn settle(d: &mut Dialog) {
    let by_value = matches!(d.kind, Kind::Surface(Surf::OffsetCurve(_)));
    for field in FIELDS {
        let now = text(d, field).and_then(|text| changed(d, text)).map(|(name, value)| if by_value { value } else { name }.to_owned());
        if let Some(now) = now {
            set(d, field, now);
        }
    }
    d.pulled.clear();
}

/// The name of the one step of Undo that takes back the parameters and the feature.
pub(crate) fn step_label(d: &Dialog) -> &'static str {
    match &d.kind {
        _ if d.editing.is_some() => "Edit Feature",
        Kind::Surface(Surf::Extend { .. }) => "Extend",
        Kind::Surface(Surf::Ruled { .. }) => "Ruled Surface",
        Kind::Surface(Surf::Revolve { .. }) => "Surface Revolve",
        Kind::Surface(Surf::Extrude { .. }) => "Surface Extrude",
        _ => "Offset Curve",
    }
}
