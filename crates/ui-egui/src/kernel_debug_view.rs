//! The Kernel Debug view (`--kernel-debug`, `inspect.kernel_debug`): the legend of the colours it
//! gives each kind of face, and the tooltip that says what the kernel holds for the face under the
//! pointer (`inspect.face_kernel_info`).

use egui::Color32;
use serde_json::{Value, json};
use solidcraft_kernel::FaceKind;
use solidcraft_theme::Tokens;

use crate::SolveApp;
use crate::ui_kit::{DetailKey, Details};
use crate::viewport::Hit;

/// The colour the view draws a face of `kind` in: its kind's, else the theme's body grey.
pub(crate) fn kind_colour(t: &Tokens, kind: FaceKind) -> Color32 {
    FaceKind::ALL.iter().position(|k| *k == kind).and_then(|at| t.kernel_kinds.of(at)).map_or(t.body, |[r, g, b]| Color32::from_rgb(r, g, b))
}

/// The name of a kind of face, as the legend and the tooltip say it.
pub(crate) fn kind_label(kind: FaceKind) -> &'static str {
    match kind {
        FaceKind::Plane => tr!("ui.kernel_kind_plane"),
        FaceKind::PlaneThrough => tr!("ui.kernel_kind_plane_through"),
        FaceKind::Cylinder => tr!("ui.kernel_kind_cylinder"),
        FaceKind::Cone => tr!("ui.kernel_kind_cone"),
        FaceKind::Sphere => tr!("ui.kernel_kind_sphere"),
        FaceKind::BallPatch => tr!("ui.kernel_kind_ball_patch"),
        FaceKind::Torus => tr!("ui.kernel_kind_torus"),
        FaceKind::Spline => tr!("ui.kernel_kind_spline"),
        FaceKind::Nurbs => tr!("ui.kernel_kind_nurbs"),
        FaceKind::Revolution => tr!("ui.kernel_kind_revolution"),
        FaceKind::Blend => tr!("ui.kernel_kind_blend"),
        FaceKind::Sweep => tr!("ui.kernel_kind_sweep"),
        FaceKind::Mesh => tr!("ui.kernel_kind_mesh"),
        FaceKind::Other => tr!("ui.kernel_kind_other"),
    }
}

/// The name of a blend definition or a curve, by the id `inspect.face_kernel_info` gives it.
fn detail_label(id: &str) -> Option<&'static str> {
    Some(match id {
        "procedural" => tr!("ui.kernel_blend_procedural"),
        "exact_round" => tr!("ui.kernel_blend_exact_round"),
        "offset" => tr!("ui.kernel_blend_offset"),
        "blend_offset" => tr!("ui.kernel_blend_blend_offset"),
        "line" => tr!("ui.kernel_curve_line"),
        "circle" => tr!("ui.kernel_curve_circle"),
        "ellipse" => tr!("ui.kernel_curve_ellipse"),
        "polyline" => tr!("ui.kernel_curve_polyline"),
        "spline" => tr!("ui.kernel_curve_spline"),
        "nurbs" => tr!("ui.kernel_curve_nurbs"),
        "intersection" => tr!("ui.kernel_curve_intersection"),
        _ => return None,
    })
}

/// The legend: every kind of face and its colour, while the view is on.
pub(crate) fn legend(app: &SolveApp) -> Option<Details> {
    if !app.session.kernel_debug {
        return None;
    }
    let t = Tokens::get();
    let key = FaceKind::ALL
        .iter()
        .map(|kind| DetailKey {
            colour: kind_colour(&t, *kind),
            pattern: false,
            label: kind_label(*kind).to_owned(),
            value: String::new(),
            numeric: false,
            pattern_colour: None,
        })
        .collect();
    Some(Details { caption: Some(tr!("ui.kernel_debug").to_owned()), key, ..Default::default() })
}

/// What `inspect.face_kernel_info` says of face `face` of `body`, asked once per face and model:
/// kept in the window's memory until the pointer reaches another face or the model changes.
fn info(app: &mut SolveApp, ctx: &egui::Context, body: &str, face: usize) -> Option<Value> {
    use std::hash::{Hash as _, Hasher as _};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    body.hash(&mut h);
    face.hash(&mut h);
    (std::sync::Arc::as_ptr(&app.session.doc) as usize).hash(&mut h);
    (std::sync::Arc::as_ptr(&app.session.model.state()) as usize).hash(&mut h);
    let key = h.finish();
    let id = egui::Id::unique("kernel_debug_face_info");
    if let Some((kept, value)) = ctx.data(|d| d.get_temp::<(u64, std::sync::Arc<Value>)>(id))
        && kept == key
    {
        return Some((*value).clone());
    }
    let value = app.session.execute("inspect.face_kernel_info", &json!({"body": body, "face": face})).ok()?;
    ctx.data_mut(|d| d.insert_temp(id, (key, std::sync::Arc::new(value.clone()))));
    Some(value)
}

/// While the view is on and the pointer rests on a face, the tooltip of what the kernel holds
/// for it: a swatch of its colour, its kind, and the kernel's data.
pub(crate) fn face_tooltip(app: &mut SolveApp, response: &egui::Response) {
    if !app.session.kernel_debug {
        return;
    }
    let Some(Hit::Face { body, index, .. }) = app.viewport.hover.clone() else { return };
    let Some(v) = info(app, &response.ctx, &body, index) else { return };
    let lines = describe(&v);
    let Some(kind) = v["kind"].as_str().and_then(|id| FaceKind::ALL.iter().copied().find(|k| k.id() == id)) else { return };
    let t = Tokens::get();
    let colour = kind_colour(&t, kind);
    crate::ui_kit::Container::pointer_tooltip_ui(response, |ui| {
        ui.horizontal(|ui| {
            let side = t.space_16;
            let (rect, _) = ui.allocate_exact_size(egui::vec2(side, side), egui::Sense::hover());
            ui.painter().rect_filled(rect, t.space_4 * 0.5, colour);
            ui.painter().rect_stroke(rect, t.space_4 * 0.5, egui::Stroke::new(1.0, t.text), egui::StrokeKind::Inside);
            ui.strong(heading(kind, &v));
        });
        for line in &lines.rows {
            ui.label(line);
        }
        if let Some(note) = &lines.note {
            ui.weak(note);
        }
    });
}

/// The tooltip's heading: the kind, and the blend definition or revolved curve it names.
fn heading(kind: FaceKind, v: &Value) -> String {
    let detail = v["blend"].as_str().or_else(|| v["profile"].as_str()).and_then(detail_label);
    match detail {
        Some(detail) => tr!("ui.kernel_debug_kind_detail", kind = kind_label(kind), detail = detail).to_string(),
        None => kind_label(kind).to_owned(),
    }
}

/// The tooltip's rows under its heading, and the note on what its times are.
#[derive(Debug, Default, PartialEq)]
pub(crate) struct Lines {
    pub rows: Vec<String>,
    pub note: Option<String>,
}

/// A length in millimetres, as the kernel holds it.
fn mm(v: f64) -> String {
    format!("{} mm", short(v))
}

/// `v` to four decimals, without trailing zeros.
fn short(v: f64) -> String {
    let s = format!("{v:.4}");
    let s = if s.contains('.') { s.trim_end_matches('0').trim_end_matches('.') } else { &s };
    if s == "-0" { "0".to_owned() } else { s.to_owned() }
}

/// The rows `inspect.face_kernel_info`'s reply `v` gives the tooltip.
pub(crate) fn describe(v: &Value) -> Lines {
    let mut rows = Vec::new();
    let n = |key: &str| v[key].as_u64().unwrap_or(0).to_string();
    let body = v["body"].as_str().unwrap_or_default();
    rows.push(tr!("ui.kernel_debug_face", index = &n("face"), body = body).to_string());
    if let Some(name) = v["name"].as_str() {
        rows.push(if v["exact"].as_bool() == Some(false) { tr!("ui.kernel_debug_name_guessed", name = name).to_string() } else { name.to_owned() });
    }
    if let Some(r) = v["cylinder"]["radius"].as_f64().or_else(|| v["sphere"]["radius"].as_f64()) {
        rows.push(tr!("ui.kernel_debug_radius", radius = &mm(r)).to_string());
    }
    if let Some(a) = v["cone"]["half_angle_deg"].as_f64() {
        rows.push(tr!("ui.kernel_debug_cone", angle = &format!("{}°", short(a))).to_string());
    }
    if let (Some(major), Some(minor)) = (v["torus"]["major"].as_f64(), v["torus"]["minor"].as_f64()) {
        rows.push(tr!("ui.kernel_debug_torus", major = &mm(major), minor = &mm(minor)).to_string());
    }
    if v["nurbs_form"].as_bool() == Some(true) {
        rows.push(tr!("ui.kernel_debug_nurbs_form").to_string());
    }
    if let Some(net) = v["net"].as_object() {
        let pair = |key: &str, i: usize| net.get(key).and_then(|a| a[i].as_u64()).unwrap_or(0).to_string();
        let (u, vv, pu, pv, ku, kv) =
            (pair("degree", 0), pair("degree", 1), pair("points", 0), pair("points", 1), pair("knots", 0), pair("knots", 1));
        rows.push(if net.get("rational").and_then(Value::as_bool) == Some(true) {
            tr!("ui.kernel_debug_rational_net", u = &u, v = &vv, pu = &pu, pv = &pv, ku = &ku, kv = &kv).to_string()
        } else {
            tr!("ui.kernel_debug_net", u = &u, v = &vv, pu = &pu, pv = &pv, ku = &ku, kv = &kv).to_string()
        });
    }
    match v["forward"].as_bool() {
        Some(true) => rows.push(tr!("ui.kernel_debug_forward").to_string()),
        Some(false) => rows.push(tr!("ui.kernel_debug_reversed").to_string()),
        None => {}
    }
    if v["loops"].as_u64().is_some_and(|l| l > 0) {
        rows.push(
            tr!("ui.kernel_debug_topology", loops = &n("loops"), edges = &n("edges"), seams = &n("seam_edges"), vertices = &n("vertices"))
                .to_string(),
        );
    }
    let curves: Vec<String> = v["edge_curves"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|c| Some(format!("{} {}", detail_label(c["curve"].as_str()?)?, c["count"].as_u64()?)))
        .collect();
    if !curves.is_empty() {
        rows.push(tr!("ui.kernel_debug_edge_curves", curves = &curves.join(", ")).to_string());
    }
    if let Some(a) = v["area"].as_f64() {
        rows.push(tr!("ui.kernel_debug_area", area = &format!("{} mm²", short(a))).to_string());
    }
    if let Some(tol) = v["tolerance"].as_f64() {
        rows.push(tr!("ui.kernel_debug_tolerance", tolerance = &format!("{tol:.1e} mm")).to_string());
    }
    if let Some(d) = v["domain"].as_array() {
        let at = |i: usize, j: usize| d.get(i).and_then(|r| r[j].as_f64()).map(short).unwrap_or_default();
        rows.push(tr!("ui.kernel_debug_domain", u0 = &at(0, 0), u1 = &at(0, 1), v0 = &at(1, 0), v1 = &at(1, 1)).to_string());
    }
    let time = |f: &Value| {
        let ms = f["ms"].as_f64().map_or_else(|| "?".to_owned(), |ms| format!("{} ms", short((ms * 10.0).round() / 10.0)));
        (format!("{} (F{})", f["name"].as_str().unwrap_or_default(), f["id"].as_u64().unwrap_or(0)), ms)
    };
    let mut timed = false;
    if v["made_by"].is_object() {
        let (feature, ms) = time(&v["made_by"]);
        rows.push(tr!("ui.kernel_debug_made_by", feature = &feature, time = &ms).to_string());
        timed = true;
    }
    if v["body_built_by"].is_object() {
        let (feature, ms) = time(&v["body_built_by"]);
        rows.push(tr!("ui.kernel_debug_built_by", feature = &feature, time = &ms).to_string());
        timed = true;
    }
    Lines { rows, note: timed.then(|| tr!("ui.kernel_debug_time_note").to_string()) }
}

#[cfg(test)]
#[path = "kernel_debug_view_tests.rs"]
mod tests;
