//! Offset Axis and Axis at Angle: the lengths and angles that place an axis from another one, as
//! their window and the boxes beside their handles (`canvas_axis`) show them.

use super::{Dialog, Kind, ValueKind};
use crate::tool_form::Field;
use solidcraft_engine::Sel;
use solidcraft_engine::doc::construct::AxisDef;

/// One value of the window: the parameter it fills, how it is read, and its text.
#[derive(Clone, Debug, PartialEq)]
pub struct AxisValue {
    pub key: &'static str,
    pub kind: ValueKind,
    pub text: String,
}

/// The values `command` opens with, the main one first; none for the methods made of picks.
pub(super) fn start(command: &str) -> Vec<AxisValue> {
    let value = |key, kind, text: &str| AxisValue { key, kind, text: text.into() };
    match command {
        "construct.axis.offset" => vec![value("across", ValueKind::Length, "10 mm"), value("out", ValueKind::Length, "0 mm")],
        "construct.axis.at_angle" => {
            vec![value("angle", ValueKind::Angle, "45 deg"), value("turn", ValueKind::Angle, "0 deg"), value("distance", ValueKind::Length, "0 mm")]
        }
        _ => Vec::new(),
    }
}

impl AxisValue {
    /// The value's label. Offset Axis from an origin axis (`letter`) moves it along the two other
    /// axes, so its distances are named after them, in the order X, Y, Z, X.
    pub(crate) fn label_from(&self, letter: Option<char>) -> &'static str {
        match (self.key, letter) {
            ("across", Some('X')) | ("out", Some('Z')) => "Y Distance",
            ("across", Some('Y')) | ("out", Some('X')) => "Z Distance",
            ("across", Some('Z')) | ("out", Some('Y')) => "X Distance",
            ("across", _) => "ui.axis_distance_in_plane",
            ("out", _) => "ui.axis_distance_from_plane",
            ("angle", _) => "Angle",
            ("turn", _) => "ui.axis_turn",
            _ => "Distance",
        }
    }
}

/// The letter of the origin axis the window measures from, while no plane is picked: the
/// origin's, or a component's own.
pub(crate) fn origin_letter(d: &Dialog) -> Option<char> {
    let Kind::Construct { command: "construct.axis.offset" | "construct.axis.at_angle", .. } = &d.kind else { return None };
    if d.inputs.get(1).is_none_or(|plane| !plane.items.is_empty()) || d.extra.contains_key("plane") {
        return None;
    }
    let Sel::Axis { name, feature: None } = d.inputs.first()?.items.first()? else { return None };
    let letter = name.rsplit('/').next()?;
    let mut letters = letter.chars();
    letters.next().filter(|c| matches!(c, 'X' | 'Y' | 'Z') && letters.next().is_none())
}

/// Whether the window places an axis by values measured from another one.
pub(crate) fn measures(kind: &Kind) -> bool {
    matches!(kind, Kind::Construct { values, .. } if !values.is_empty())
}

/// Whether the window's input `index` may stay empty: the plane (an origin axis, a sketch line
/// and an edge of a flat face have one) and the point a distance starts from. Where there is no
/// plane to take, the command's error asks for one.
pub(super) fn input_is_optional(d: &Dialog, index: usize) -> bool {
    index > 0 && measures(&d.kind)
}

/// The window's fields.
pub(super) fn fields(values: &mut [AxisValue], letter: Option<char>) -> Vec<Field<'_>> {
    values.iter_mut().map(|v| Field::expr(v.key, v.label_from(letter), &mut v.text, "")).collect()
}

/// The values as the command's parameters. One left empty is left out: the command takes it as
/// nothing, or says it needs it.
pub(super) fn params(values: &[AxisValue], p: &mut serde_json::Map<String, serde_json::Value>) {
    for v in values.iter().filter(|v| !v.text.trim().is_empty()) {
        p.insert(v.key.into(), v.text.as_str().into());
    }
}

/// Fill the window with the values of the axis `def` it edits.
pub(super) fn refill(d: &mut Dialog, def: &AxisDef) {
    let Kind::Construct { values, .. } = &mut d.kind else { return };
    for v in values {
        let saved = match (def, v.key) {
            (AxisDef::Offset { across, .. }, "across") => across,
            (AxisDef::Offset { out, .. }, "out") => out,
            (AxisDef::AtAngle { angle, .. }, "angle") => angle,
            (AxisDef::AtAngle { turn, .. }, "turn") => turn,
            (AxisDef::AtAngle { distance, .. }, "distance") => distance,
            _ => continue,
        };
        v.text = saved.to_string();
    }
}
