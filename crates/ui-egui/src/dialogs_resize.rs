//! Resize's form: one face, the size to set when the face has more than one, and its new value.
//! The sizes and their values come from `solidcraft_engine::resize_sizes`; OK runs `solid.resize`.
use crate::dialogs::tool_body::ToolBody;
use crate::{
    SolveApp,
    dialogs::{Kind, shown_expr},
    selection::{FACES, SelInput},
    tool_form::Field,
};
use serde_json::{Map, Value, json};
use solidcraft_engine::{Sel, doc::expr::Kind as ValueKind};

#[derive(Clone, Debug, Default)]
pub struct Resize {
    /// The face the sizes were read from: its body and index.
    pub face: Option<(String, usize)>,
    /// The sizes the face has, each a `what` of `solid.resize` and its expression then.
    pub sizes: Vec<(String, String)>,
    /// The size to set: an index into `sizes`.
    pub what: usize,
    /// The value typed.
    pub value: String,
}

/// Start Resize with one face to pick.
pub fn start(_: &SolveApp, id: &str) -> Option<(Kind, Vec<SelInput>)> {
    (id == "solid.resize").then(|| (Kind::Resize(Resize::default()), vec![SelInput::new("Face", FACES, false)]))
}

/// The label of a size: the words the fillet, chamfer, hole and pattern windows use.
fn label(what: &str) -> &'static str {
    match what {
        "radius" => "ui.radius",
        "distance" => "ui.distance",
        "diameter" => "ui.diameter",
        "count2" => "ui.quantity_2",
        _ => "ui.quantity",
    }
}

/// A size's expression as the form shows it: a length with its unit, a count as it is.
fn shown(what: &str, e: &str) -> String {
    if what.starts_with("count") { e.to_string() } else { shown_expr(e, ValueKind::Length) }
}

/// Read the picked face's sizes when the pick changes, then draw the size choice (for a face
/// with several) and the value. Reports Enter from the value.
pub fn rows(app: &SolveApp, host: &mut impl ToolBody, r: &mut Resize, inputs: &[SelInput]) -> bool {
    let picked = match crate::selection::items(inputs, 0) {
        [Sel::Face { body, index, point }] => Some((body.clone(), *index, *point)),
        _ => None,
    };
    let key = picked.as_ref().map(|(body, index, _)| (body.clone(), *index));
    if key != r.face {
        r.face = key;
        r.what = 0;
        r.sizes = picked.map(|(body, _, point)| solidcraft_engine::resize_sizes(&app.session, point, Some(&body))).unwrap_or_default();
        r.value = r.sizes.first().map(|(what, e)| shown(what, e)).unwrap_or_default();
    }
    if r.face.is_some() && r.sizes.is_empty() {
        host.show([Field::hint("resize_no_size", tr!(app, "ui.resize_no_size"))]);
    }
    if r.sizes.is_empty() {
        return false;
    }
    if r.sizes.len() > 1 {
        let options: Vec<&str> = r.sizes.iter().map(|(what, _)| solidcraft_ui_text::tr_by_id(label(what))).collect();
        let before = r.what;
        host.show([Field::choice("resize_what", tr!(app, "ui.resize_size"), &mut r.what, &options)]);
        if r.what != before
            && let Some((what, e)) = r.sizes.get(r.what)
        {
            r.value = shown(what, e);
        }
    }
    let Some((what, _)) = r.sizes.get(r.what) else { return false };
    let row = Field::expr("resize_value", solidcraft_ui_text::tr_by_id(label(what)), &mut r.value, "");
    host.show([row])
}

/// The picked face and the typed value, through the same command as scripts.
pub fn commands(app: &SolveApp, r: &Resize, inputs: &[SelInput], extra: &Map<String, Value>) -> Result<Vec<(String, Value)>, String> {
    let [Sel::Face { body, point, .. }] = crate::selection::items(inputs, 0) else { return Err(tr!(app, "ui.resize_no_size").into()) };
    let Some((what, _)) = r.sizes.get(r.what) else { return Err(tr!(app, "ui.resize_no_size").into()) };
    let mut args = json!({"face": [point.x, point.y, point.z], "body": body, "what": what, "value": r.value});
    if let Value::Object(args) = &mut args {
        for (k, v) in extra {
            args.entry(k.clone()).or_insert_with(|| v.clone());
        }
    }
    Ok(vec![("solid.resize".into(), args)])
}
