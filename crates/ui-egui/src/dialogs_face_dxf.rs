//! Export Face as DXF: the drawing of one flat face as it will be written, and how it is written.
//! The unit, the zero point and the layers are remembered. The angle and Mirror are not, so the
//! next part never comes out mirrored unnoticed.
use crate::SolveApp;
use crate::dialogs::tool_body::ToolBody;
use crate::dialogs::{Dialog, Kind};
use crate::tool_form::Field;
use serde_json::{Value, json};
use solidcraft_engine::Session;
use solidcraft_engine::cmd::{FaceDrawing, face_drawing};
use solidcraft_engine::doc::expr;
use solidcraft_ui_intent::form::{Control, Quantity};

pub(crate) const COMMAND: &str = "file.export_face_dxf";

#[derive(Clone, Debug)]
pub struct FaceDxf {
    body: String,
    point: Value,
    inches: bool,
    /// 0,0 at the drawing's lower-left corner, not at the model origin.
    corner: bool,
    /// The outline and the openings on layers of their own.
    layers: bool,
    angle: String,
    mirror: bool,
    /// The drawing for a revision of the design and the command's parameters.
    drawing: Option<(u64, Value, Result<FaceDrawing, String>)>,
}

/// Open the window for the flat face at `point` of `body`.
pub(crate) fn open(app: &mut SolveApp, body: &str, point: &Value) {
    if app.dialog.is_some() {
        crate::dialogs::cancel(app);
    }
    app.view_windows.start_tool_panel(app.docs.current_tab());
    let form = FaceDxf {
        body: body.into(),
        point: point.clone(),
        inches: app.preferences.face_dxf_inches,
        corner: app.preferences.face_dxf_corner,
        layers: app.preferences.face_dxf_layers,
        angle: "0".into(),
        mirror: false,
        drawing: None,
    };
    app.dialog = Some(Dialog::new(Kind::FaceDxf(form), Vec::new()));
}

impl FaceDxf {
    /// The command's parameters, or what is wrong with the angle. An empty angle is none.
    fn params(&self, session: &Session) -> Result<Value, String> {
        let angle = match self.angle.trim() {
            "" => 0.0,
            text => crate::length_input::eval(&session.doc, text, expr::Kind::Angle).map_err(|e| e.to_string())?.to_degrees(),
        };
        // Degrees through radians and back: 90 is 90 again, not its neighbour.
        let angle = (angle * 1e9).round() / 1e9;
        if !(-360.0..=360.0).contains(&angle) {
            return Err(tr!("face_dxf.angle_range").into());
        }
        Ok(json!({
            "body": self.body,
            "point": self.point,
            "units": if self.inches { "inches" } else { "mm" },
            "angle": angle,
            "mirror": self.mirror,
            "origin": if self.corner { "corner" } else { "model" },
            "layers": if self.layers { "roles" } else { "single" },
        }))
    }

    /// The rows as they stand, so a refused Export gives way once one of them changes.
    pub(crate) fn rows_now(&self) -> Value {
        json!([self.inches, self.corner, self.layers, self.angle, self.mirror])
    }

    /// The drawing as the design and the rows stand.
    fn drawn(&mut self, session: &Session) -> Result<&FaceDrawing, String> {
        let params = self.params(session)?;
        if !self.drawing.as_ref().is_some_and(|(revision, p, _)| *revision == session.revision && *p == params) {
            let drawing = face_drawing(session, &params).map_err(|e| e.to_string());
            self.drawing = Some((session.revision, params, drawing));
        }
        match &self.drawing {
            Some((_, _, Ok(drawing))) => Ok(drawing),
            Some((_, _, Err(e))) => Err(crate::i18n::tr_engine_error(e).to_string()),
            None => Err(String::new()),
        }
    }
}

pub(crate) fn rows(app: &SolveApp, host: &mut impl ToolBody, f: &mut FaceDxf) -> bool {
    let layers = f.layers;
    let drawn = f.drawn(&app.session).cloned();
    host.face_figure("dialog:face_dxf:drawing", drawn.as_ref().ok(), layers);
    let size = match &drawn {
        Ok(d) => {
            let (per_mm, unit) = if f.inches { (1.0 / 25.4, "in") } else { (1.0, "mm") };
            let name = if f.inches { tr!("unit.inch.short") } else { tr!("unit.mm.short") };
            let size = d.bounds.size();
            let [x, y] = [size.x, size.y].map(|v| {
                let v = v * per_mm;
                format!("{v:.*}", crate::prefs::length_precision(v, unit, app.preferences.length_decimals))
            });
            format!("{x} × {y} {name}")
        }
        Err(_) => "\u{2013}".into(),
    };
    let units = [tr!("unit.mm.short"), tr!("unit.inch.short")];
    let zeros = [tr!("dxf.zero_origin"), tr!("face_dxf.zero_corner")];
    let layouts = [tr!("face_dxf.layers_single"), tr!("face_dxf.layers_roles")];
    let (mut unit, mut zero, mut layout) = (usize::from(f.inches), usize::from(f.corner), usize::from(f.layers));
    let mut turns = [false; 4];
    let [none, quarter, half, three] = &mut turns;
    let enter = host.show([
        Field::value("size", tr!("Size"), &size).target("dialog:face_dxf:size"),
        Field::choice("units", tr!("ui.units"), &mut unit, &units).target("dialog:face_dxf:units"),
        Field::choice("zero", tr!("dxf.zero"), &mut zero, &zeros).target("dialog:face_dxf:zero"),
        Field::choice("layers", tr!("face_dxf.layers"), &mut layout, &layouts)
            .with_help(tr!("face_dxf.layers_help"))
            .target("dialog:face_dxf:layers"),
        Field::expr("face_dxf_angle", tr!("ui.angle"), &mut f.angle, "").with_quantity(Quantity::Angle).target("dialog:face_dxf:angle"),
        Field::control(
            "turns",
            Control::Actions {
                buttons: vec![
                    ("dialog:face_dxf:0", "0°", true, none),
                    ("dialog:face_dxf:90", "90°", true, quarter),
                    ("dialog:face_dxf:180", "180°", true, half),
                    ("dialog:face_dxf:270", "270°", true, three),
                ],
            },
        ),
        Field::toggle("mirror", tr!("ui.mirror"), &mut f.mirror).target("dialog:face_dxf:mirror"),
    ]);
    (f.inches, f.corner, f.layers) = (unit == 1, zero == 1, layout == 1);
    if let Some((_, degrees)) = turns.iter().zip(["0", "90", "180", "270"]).find(|(clicked, _)| **clicked) {
        f.angle = degrees.into();
        host.request_repaint();
    } else if f.angle.trim().is_empty() && !host.editing_value("face_dxf_angle") {
        f.angle = "0".into();
    }
    if let Err(e) = &drawn {
        host.show([Field::error_status("problem", e).target("dialog:face_dxf:problem")]);
    }
    enter
}

/// Ask for the file and write it, the rows' choices kept for the next face.
pub(crate) fn run(app: &mut SolveApp, f: &FaceDxf) -> Result<(), String> {
    let mut f = f.clone();
    // A face that is gone, or an angle that is none, is said here, not after a file was picked.
    f.drawn(&app.session)?;
    let params = f.params(&app.session)?;
    app.preferences.face_dxf_inches = f.inches;
    app.preferences.face_dxf_corner = f.corner;
    app.preferences.face_dxf_layers = f.layers;
    app.pick_save_command(&format!("{}.dxf", f.body), &["dxf"], COMMAND, params);
    Ok(())
}

#[cfg(test)]
#[path = "dialogs_face_dxf_tests.rs"]
mod tests;
