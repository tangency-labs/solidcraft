//! T-spline Surface (#446): the form that makes one, a flat grid of control points on a plane. The
//! command (`surface.tspline`) checks the sizes; the form reads its fields and the picked plane,
//! which it needs before anything shows.
//! Editing one afterwards is `tspline_edit`.
use crate::{
    SolveApp,
    dialogs::{Kind, tool_body::ToolBody},
    selection::{PLANAR_FACES, PLANES, SelInput},
    tool_form::Field,
};
use serde_json::{Value, json};
use solidcraft_engine::doc::expr::Kind as ValueKind;

/// The degrees the form offers, in its order: (degree, message id of its name).
const DEGREES: [(usize, &str); 2] = [(3, "ui.tspline.degree_cubic"), (1, "ui.tspline.degree_linear")];

#[derive(Clone, Debug)]
pub struct Tspline {
    pub width: String,
    pub height: String,
    pub spans_x: String,
    pub spans_y: String,
    /// An index into `DEGREES`.
    pub degree: usize,
    pub centred: bool,
}

impl Default for Tspline {
    fn default() -> Self {
        Self { width: "100 mm".into(), height: "100 mm".into(), spans_x: "4".into(), spans_y: "4".into(), degree: 0, centred: true }
    }
}

pub fn start(_: &SolveApp, id: &str) -> Option<(Kind, Vec<SelInput>)> {
    (id == "surface.tspline").then(|| (Kind::Tspline(Tspline::default()), vec![SelInput::new("Plane", PLANES | PLANAR_FACES, false)]))
}

pub fn rows(app: &SolveApp, host: &mut impl ToolBody, k: &mut Tspline) -> bool {
    let doc = &app.session.doc;
    let eval = |text: &str| doc.eval(text.trim(), ValueKind::Unitless).ok();
    let mut enter = host.show([
        Field::positive("tspline_width", tr!(app, "ui.tspline.width"), &mut k.width, ""),
        Field::positive("tspline_height", tr!(app, "ui.tspline.height"), &mut k.height, ""),
    ]);
    enter |= host.show([Field::control(
        "tspline_spans_x",
        crate::tool_form::Control::Count { label: tr!(app, "ui.tspline.spans_x"), value: &mut k.spans_x, range: 1..=64, evaluate: &eval },
    )]);
    enter |= host.show([Field::control(
        "tspline_spans_y",
        crate::tool_form::Control::Count { label: tr!(app, "ui.tspline.spans_y"), value: &mut k.spans_y, range: 1..=64, evaluate: &eval },
    )]);
    let names: Vec<&str> = DEGREES.iter().map(|(_, id)| app.tr_by_id(id)).collect();
    enter |= host.show([
        Field::choice("tspline_degree", tr!(app, "ui.tspline.degree"), &mut k.degree, &names),
        Field::toggle("tspline_centred", tr!(app, "ui.tspline.centred"), &mut k.centred),
    ]);
    enter
}

/// A field's value in mm (or a plain number), as the document evaluates it.
fn value(app: &SolveApp, text: &str, kind: ValueKind, label: &str) -> Result<f64, String> {
    crate::length_input::eval(&app.session.doc, text, kind).map_err(|e| format!("{}: {e}", app.tr_by_id(label)))
}

/// A whole number of spans from 1 to 64.
fn spans(app: &SolveApp, text: &str, label: &str) -> Result<usize, String> {
    let n = value(app, text, ValueKind::Unitless, label)?.round();
    if (1.0..=64.0).contains(&n) { Ok(n as usize) } else { Err(format!("{}: {n}", app.tr_by_id(label))) }
}

pub fn commands(app: &SolveApp, k: &Tspline, inputs: &[SelInput]) -> Result<Vec<(String, Value)>, String> {
    let degree = DEGREES.get(k.degree).map_or(3, |d| d.0);
    let mut params = json!({
        "size": [value(app, &k.width, ValueKind::Length, "ui.tspline.width")?, value(app, &k.height, ValueKind::Length, "ui.tspline.height")?],
        "spans": [spans(app, &k.spans_x, "ui.tspline.spans_x")?, spans(app, &k.spans_y, "ui.tspline.spans_y")?],
        "degree": degree,
        "centred": k.centred,
    });
    // The picked plane or planar face: the grid has no place before it.
    let sel = inputs.first().and_then(|i| i.items.first()).ok_or_else(|| tr!(app, "ui.tspline.pick_plane").to_string())?;
    params["plane"] = crate::dialogs::plane_value(&app.session, Some(sel)).ok_or_else(|| tr!(app, "ui.tspline.pick_plane").to_string())?;
    Ok(vec![("surface.tspline".into(), params)])
}
