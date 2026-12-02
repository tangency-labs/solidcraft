//! Mounting plate form. Geometry and validation stay in `frame.plate`.

use serde_json::{Map, Value, json};
use solidcraft_engine::Sel;
use solidcraft_engine::doc::expr::Kind as ValueKind;
use solidcraft_engine::doc::frame::{PlateHoles, PlateShape};
use solidcraft_engine::doc::{FeatureKind, PlaneRef};
use solidcraft_engine::geom::prelude::*;

use crate::SolveApp;
use crate::dialogs::{Kind, shown_expr};
use crate::selection::{PLANAR_FACES, SelInput};
use crate::tool_form::{Field, render};

#[derive(Clone, Debug)]
pub struct Plate {
    pub shape: usize,
    pub width: String,
    pub height: String,
    pub diameter: String,
    pub thickness: String,
    pub offset: String,
    pub x_offset: String,
    pub y_offset: String,
    pub angle: String,
    pub pattern: usize,
    pub hole_diameter: String,
    pub pitch_x: String,
    pub pitch_y: String,
    pub pitch_diameter: String,
    pub count: String,
    pub pattern_angle: String,
}

impl Default for Plate {
    fn default() -> Self {
        Self {
            shape: 0,
            width: "100 mm".into(),
            height: "100 mm".into(),
            diameter: "100 mm".into(),
            thickness: "8 mm".into(),
            offset: "0 mm".into(),
            x_offset: "0 mm".into(),
            y_offset: "0 mm".into(),
            angle: "0 deg".into(),
            pattern: 0,
            hole_diameter: "10 mm".into(),
            pitch_x: "70 mm".into(),
            pitch_y: "70 mm".into(),
            pitch_diameter: "70 mm".into(),
            count: "4".into(),
            pattern_angle: "0 deg".into(),
        }
    }
}

/// A new Mounting Plate dialog for `frame.plate`, asking for one planar support face.
pub fn start(_app: &SolveApp, id: &str) -> Option<(Kind, Vec<SelInput>)> {
    (id == "frame.plate").then(|| (Kind::FramePlate(Plate::default()), vec![SelInput::new("Face", PLANAR_FACES, false)]))
}

/// The dialog's shape, size, placement and bolt pattern rows; true when Enter was pressed.
pub fn rows(app: &SolveApp, ui: &mut egui::Ui, p: &mut Plate) -> bool {
    let mut enter =
        render(ui, [Field::choice("plate_shape", tr!(app, "ui.plate_shape"), &mut p.shape, &[tr!(app, "ui.rectangle"), tr!(app, "ui.plate_round")])]);
    let mut fields = if p.shape == 0 {
        vec![
            Field::expr("plate_width", tr!(app, "ui.plate_width"), &mut p.width, ""),
            Field::expr("plate_height", tr!(app, "ui.plate_height"), &mut p.height, ""),
        ]
    } else {
        vec![Field::expr("diameter", tr!(app, "ui.diameter"), &mut p.diameter, "")]
    };
    let patterns = [tr!(app, "ui.plate_none"), tr!(app, "ui.plate_rect_pattern"), tr!(app, "ui.plate_circle_pattern")];
    fields.extend([
        Field::expr("thickness", tr!(app, "ui.thickness"), &mut p.thickness, ""),
        Field::expr("offset", tr!(app, "ui.offset"), &mut p.offset, ""),
        Field::expr("plate_x_offset", tr!(app, "ui.plate_x_offset"), &mut p.x_offset, ""),
        Field::expr("plate_y_offset", tr!(app, "ui.plate_y_offset"), &mut p.y_offset, ""),
        Field::expr("angle", tr!(app, "ui.angle"), &mut p.angle, ""),
        Field::choice("plate_holes", tr!(app, "ui.plate_holes"), &mut p.pattern, &patterns),
    ]);
    enter |= render(ui, fields);
    if p.pattern != 0 {
        let mut fields = vec![Field::expr("plate_hole_diameter", tr!(app, "ui.plate_hole_diameter"), &mut p.hole_diameter, "")];
        if p.pattern == 1 {
            fields.extend([
                Field::expr("plate_pitch_x", tr!(app, "ui.plate_pitch_x"), &mut p.pitch_x, ""),
                Field::expr("plate_pitch_y", tr!(app, "ui.plate_pitch_y"), &mut p.pitch_y, ""),
            ]);
            enter |= render(ui, fields);
        } else {
            fields.push(Field::expr("plate_bolt_circle", tr!(app, "ui.plate_bolt_circle"), &mut p.pitch_diameter, ""));
            enter |= render(ui, fields);
            let count = |text: &str| text.parse::<f64>().ok();
            enter |= render(
                ui,
                [Field::control(
                    "plate_count",
                    crate::tool_form::Control::Count { label: tr!(app, "ui.plate_count"), value: &mut p.count, range: 2..=128, evaluate: &count },
                )],
            );
            enter |= render(ui, [Field::expr("plate_pattern_angle", tr!(app, "ui.plate_pattern_angle"), &mut p.pattern_angle, "")]);
        }
    }
    enter
}

/// The `frame.plate` call the dialog's face and values make, or the message saying what is missing.
pub fn commands(app: &SolveApp, p: &Plate, inputs: &[SelInput], extra: &Map<String, Value>) -> Result<Vec<(String, Value)>, String> {
    let [Sel::Face { body, index, point }] = crate::selection::items(inputs, 0) else { return Err(tr!(app, "error.plate_support").into()) };
    let mut args = json!({"face":point,"body":body,"index":index,"thickness":p.thickness,"offset":p.offset,"x_offset":p.x_offset,"y_offset":p.y_offset,"angle":p.angle});
    match p.shape {
        0 => {
            args["width"] = json!(p.width);
            args["height"] = json!(p.height);
        }
        1 => {
            args["shape"] = json!("round");
            args["diameter"] = json!(p.diameter);
        }
        _ => return Err(tr!(app, "error.plate_shape").into()),
    }
    args["holes"] = match p.pattern {
        0 => json!({"pattern":"none"}),
        1 => json!({"pattern":"rectangle","diameter":p.hole_diameter,"pitch_x":p.pitch_x,"pitch_y":p.pitch_y}),
        2 => {
            json!({"pattern":"circle","diameter":p.hole_diameter,"pitch_diameter":p.pitch_diameter,"count":p.count.trim().parse::<u32>().map_err(|_| tr!(app, "error.plate_count"))?,"angle":p.pattern_angle})
        }
        _ => return Err(tr!(app, "error.plate_pattern").into()),
    };
    if let Value::Object(object) = &mut args {
        for (key, value) in extra {
            object.entry(key.clone()).or_insert_with(|| value.clone());
        }
    }
    Ok(vec![("frame.plate".into(), args)])
}

/// Edit Feature: a dialog holding a saved plate's face and values.
pub fn for_feature(
    app: &SolveApp,
    kind: &FeatureKind,
    component: u64,
    frame: &solidcraft_engine::doc::Mat,
) -> Option<(Kind, Vec<SelInput>, Map<String, Value>)> {
    let FeatureKind::FramePlate { plane, shape, holes, thickness, offset, x_offset, y_offset, angle, .. } = kind else { return None };
    let (_, mut inputs) = start(app, "frame.plate")?;
    let mut p = Plate::default();
    let length = |e: &solidcraft_engine::doc::Expr| shown_expr(e, ValueKind::Length);
    match shape {
        PlateShape::Rectangle { width, height } => {
            p.width = length(width);
            p.height = length(height);
        }
        PlateShape::Round { diameter } => {
            p.shape = 1;
            p.diameter = length(diameter);
        }
    }
    p.thickness = length(thickness);
    p.offset = length(offset);
    p.x_offset = length(x_offset);
    p.y_offset = length(y_offset);
    p.angle = shown_expr(angle, ValueKind::Angle);
    match holes {
        PlateHoles::None => {}
        PlateHoles::Rectangle { diameter, pitch_x, pitch_y } => {
            p.pattern = 1;
            p.hole_diameter = length(diameter);
            p.pitch_x = length(pitch_x);
            p.pitch_y = length(pitch_y);
        }
        PlateHoles::Circle { diameter, pitch_diameter, count, angle } => {
            p.pattern = 2;
            p.hole_diameter = length(diameter);
            p.pitch_diameter = length(pitch_diameter);
            p.count = count.to_string();
            p.pattern_angle = shown_expr(angle, ValueKind::Angle);
        }
    }
    // The point picked on the face (on material, not in a hollow member's bore), moved onto the
    // face's exact plane as it is now: it stays on the face when an edit moves the face along
    // its normal. (The anchor plane's origin is the foot of the plane from the origin, which can
    // lie off the face.)
    if let PlaneRef::Face { at, .. } = plane
        && let Some(anchor) = solidcraft_engine::doc::face_anchor::plane_face_anchor(plane)
    {
        let state = app.session.model.state();
        if let Some(body) = state.body(&anchor.target.body)
            && let Ok(current) = app.session.doc.resolve_face_anchor(anchor, component, &state)
            && let Some(index) = app.session.doc.configuration_face_indices(body, &anchor.target).ok().and_then(|is| is.first().copied())
            && let Some(input) = inputs.first_mut()
        {
            let n = current.normal();
            let on_face = *at - n * (*at - current.origin).dot(n);
            let name = app.session.doc.world_body_name(&state, &body.name, anchor.component, &anchor.path);
            input.items = vec![Sel::Face { body: name, index, point: solidcraft_engine::doc::apply_point(frame, on_face) }];
        }
    }
    Some((Kind::FramePlate(p), inputs, Map::new()))
}
