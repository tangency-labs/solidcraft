//! Create Point and Create Axes in the Properties window (#36623): construction geometry at the
//! centre of mass and along the principal axes the window shows. Each is a step of the timeline
//! that weighs the bodies again on every rebuild (`construct.point.mass_center`,
//! `construct.axis.principal`), not a copy of the figures.

use serde_json::{Value, json};
use std::collections::HashMap;

use crate::SolveApp;
use crate::ui_kit::{self, BackingTooltipExt as _};

/// What a button makes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Datum {
    Point,
    /// The three principal axes, in one undo step.
    Axes,
}

/// Whether a body of `reply` counts towards the mass it shows.
fn weighs(body: &Value) -> bool {
    body["closed"] == true && body["mass_g"].as_f64().is_some_and(|mass| mass > 0.0)
}

/// The two buttons, while something the window shows has a mass; the one clicked.
pub(crate) fn buttons(ui: &mut egui::Ui, reply: &Value) -> Option<Datum> {
    if !reply["bodies"].as_array().is_some_and(|bodies| bodies.iter().any(weighs)) {
        return None;
    }
    let mut clicked = None;
    ui_kit::row(ui, "", |ui| {
        for (datum, handle, label, tip) in [
            (Datum::Point, "properties:create_point", tr!("ui.properties.create_point"), tr!("ui.properties.create_point_tip")),
            (Datum::Axes, "properties:create_axes", tr!("ui.properties.create_axes"), tr!("ui.properties.create_axes_tip")),
        ] {
            let button = ui_kit::button(ui, label, ui_kit::Button::Small).backing_on_hover_text(tip);
            crate::scenario::publish_handle(handle, button.rect.center());
            if button.clicked() {
                clicked = Some(datum);
            }
        }
    });
    clicked
}

/// The bodies of `reply` that have a mass, by the names a construction step finds them by. A
/// component's or placement's properties name each body as its component does, with the placement
/// it was measured at: that placement's own name (`Block (Part:2)`) is looked up.
fn bodies(app: &SolveApp, reply: &Value) -> Vec<String> {
    let rows: Vec<&Value> = reply["bodies"].as_array().into_iter().flatten().filter(|body| weighs(body)).collect();
    let mut placed: Option<HashMap<(String, Vec<u64>), String>> = None;
    rows.into_iter()
        .filter_map(|body| {
            let name = body["name"].as_str()?;
            let Some(path) = body["path"].as_array() else { return Some(name.to_string()) };
            let path: Vec<u64> = path.iter().filter_map(Value::as_u64).collect();
            let placed = placed.get_or_insert_with(|| {
                let frames = app.session.doc.body_frames_with_source(&app.session.model.state());
                frames.into_iter().map(|(world, own, _, path, _)| ((own, path), world)).collect()
            });
            Some(placed.get(&(name.to_string(), path)).cloned().unwrap_or_else(|| name.to_string()))
        })
        .collect()
}

/// Make `datum` from the bodies the window shows. A refusal goes to the status line.
pub(crate) fn create(app: &mut SolveApp, reply: &Value, datum: Datum) {
    let bodies = bodies(app, reply);
    let (command, params) = match datum {
        Datum::Point => ("construct.point.mass_center", json!({ "bodies": bodies })),
        Datum::Axes => ("construct.axis.principal", json!({ "bodies": bodies, "which": "all" })),
    };
    if let Err(e) = app.run(command, params) {
        app.set_status(e, true);
    }
}
