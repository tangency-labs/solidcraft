//! The Surface Types view (`inspect.surface_types`, a toggle on the Inspect panel): the legend of the colours it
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
    FaceKind::ALL.iter().position(|k| *k == kind).and_then(|at| solidcraft_theme::kernel_kind(&t.kernel_kinds, at)).unwrap_or(t.body)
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

/// The legend: each kind of face the model has, in its colour, while the view is on.
pub(crate) fn legend(app: &SolveApp) -> Option<Details> {
    if !app.session.surface_types {
        return None;
    }
    let shown = shown_kinds(app);
    if shown.is_empty() {
        return None;
    }
    let t = Tokens::get();
    let key = FaceKind::ALL
        .iter()
        .filter(|kind| shown.contains(kind))
        .map(|kind| DetailKey {
            colour: kind_colour(&t, *kind),
            pattern: false,
            label: kind_label(*kind).to_owned(),
            value: String::new(),
            numeric: false,
            pattern_colour: None,
        })
        .collect();
    Some(Details { caption: Some(tr!("ui.surface_types").to_owned()), key, ..Default::default() })
}

thread_local! {
    /// The model the legend last read (held weakly: a closed design's is freed) and the kinds of
    /// face it has: read again only when the model changes, so a large model is not walked every
    /// frame.
    static SHOWN_KINDS: std::cell::RefCell<Option<(std::sync::Weak<solidcraft_engine::doc::ModelState>, Vec<FaceKind>)>> =
        const { std::cell::RefCell::new(None) };
}

/// The kinds of face the model's bodies have, in [`FaceKind::ALL`] order.
fn shown_kinds(app: &SolveApp) -> Vec<FaceKind> {
    let Ok(state) = app.session.world_state() else { return Vec::new() };
    SHOWN_KINDS.with_borrow_mut(|kept| {
        if let Some((model, kinds)) = kept.as_ref()
            && std::ptr::eq(model.as_ptr(), std::sync::Arc::as_ptr(&state))
        {
            return kinds.clone();
        }
        let mut found = std::collections::BTreeSet::new();
        for b in &state.bodies {
            found.extend(solidcraft_kernel::face_kinds(&b.body));
        }
        let kinds: Vec<FaceKind> = found.into_iter().collect();
        *kept = Some((std::sync::Arc::downgrade(&state), kinds.clone()));
        kinds
    })
}

/// What `inspect.face_kernel_info` says of face `face` of `body`, asked once per face and model:
/// kept in the window's memory until the pointer reaches another face or the model changes.
fn info(app: &mut SolveApp, ctx: &egui::Context, body: &str, face: usize) -> Option<Value> {
    use std::hash::{Hash as _, Hasher as _};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    body.hash(&mut h);
    face.hash(&mut h);
    app.session.uid.hash(&mut h);
    (std::sync::Arc::as_ptr(&app.session.doc) as usize).hash(&mut h);
    (std::sync::Arc::as_ptr(&app.session.model.state()) as usize).hash(&mut h);
    let key = h.finish();
    let id = egui::Id::unique("surface_types_face_info");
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
    if !app.session.surface_types {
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
        Some(detail) => tr!("ui.surface_types_kind_detail", kind = kind_label(kind), detail = detail).to_string(),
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
    // Counted from 1, as Select Other lists it; the command's `face` is the 0-based index (#34670).
    let face = v["face"].as_u64().and_then(|i| usize::try_from(i).ok()).map(solidcraft_engine::doc::face_numbers::number).unwrap_or(0);
    rows.push(tr!("ui.surface_types_face", index = &face.to_string(), body = body).to_string());
    if let Some(name) = v["name"].as_str() {
        rows.push(if v["exact"].as_bool() == Some(false) { tr!("ui.surface_types_name_guessed", name = name).to_string() } else { name.to_owned() });
    }
    if let Some(r) = v["cylinder"]["radius"].as_f64().or_else(|| v["sphere"]["radius"].as_f64()) {
        rows.push(tr!("ui.surface_types_radius", radius = &mm(r)).to_string());
    }
    if let Some(a) = v["cone"]["half_angle_deg"].as_f64() {
        rows.push(tr!("ui.surface_types_cone", angle = &format!("{}°", short(a))).to_string());
    }
    if let (Some(major), Some(minor)) = (v["torus"]["major"].as_f64(), v["torus"]["minor"].as_f64()) {
        rows.push(tr!("ui.surface_types_torus", major = &mm(major), minor = &mm(minor)).to_string());
    }
    if v["nurbs_form"].as_bool() == Some(true) {
        rows.push(tr!("ui.surface_types_nurbs_form").to_string());
    }
    if let Some(net) = v["net"].as_object() {
        let pair = |key: &str, i: usize| net.get(key).and_then(|a| a[i].as_u64()).unwrap_or(0).to_string();
        let (u, vv, pu, pv, ku, kv) =
            (pair("degree", 0), pair("degree", 1), pair("points", 0), pair("points", 1), pair("knots", 0), pair("knots", 1));
        rows.push(if net.get("rational").and_then(Value::as_bool) == Some(true) {
            tr!("ui.surface_types_rational_net", u = &u, v = &vv, pu = &pu, pv = &pv, ku = &ku, kv = &kv).to_string()
        } else {
            tr!("ui.surface_types_net", u = &u, v = &vv, pu = &pu, pv = &pv, ku = &ku, kv = &kv).to_string()
        });
    }
    match v["forward"].as_bool() {
        Some(true) => rows.push(tr!("ui.surface_types_forward").to_string()),
        Some(false) => rows.push(tr!("ui.surface_types_reversed").to_string()),
        None => {}
    }
    if v["loops"].as_u64().is_some_and(|l| l > 0) {
        rows.push(
            tr!("ui.surface_types_topology", loops = &n("loops"), edges = &n("edges"), seams = &n("seam_edges"), vertices = &n("vertices"))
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
        rows.push(tr!("ui.surface_types_edge_curves", curves = &curves.join(", ")).to_string());
    }
    if let Some(a) = v["area"].as_f64() {
        rows.push(tr!("ui.surface_types_area", area = &format!("{} mm²", short(a))).to_string());
    }
    if let Some(tol) = v["tolerance"].as_f64() {
        rows.push(
            tr!(
                "ui.surface_types_tolerance",
                tolerance = &format!("{} mm", solidcraft_engine::doc::display_units::power_of_ten(&format!("{tol:.1e}")))
            )
            .to_string(),
        );
    }
    if let Some(d) = v["domain"].as_array() {
        let at = |i: usize, j: usize| d.get(i).and_then(|r| r[j].as_f64()).map(short).unwrap_or_default();
        rows.push(tr!("ui.surface_types_domain", u0 = &at(0, 0), u1 = &at(0, 1), v0 = &at(1, 0), v1 = &at(1, 1)).to_string());
    }
    let time = |f: &Value| {
        let ms = f["ms"].as_f64().map_or_else(|| "?".to_owned(), |ms| format!("{} ms", short((ms * 10.0).round() / 10.0)));
        (format!("{} (F{})", f["name"].as_str().unwrap_or_default(), f["id"].as_u64().unwrap_or(0)), ms)
    };
    let mut timed = false;
    if v["made_by"].is_object() {
        let (feature, ms) = time(&v["made_by"]);
        rows.push(tr!("ui.surface_types_made_by", feature = &feature, time = &ms).to_string());
        timed = true;
    }
    if v["body_built_by"].is_object() {
        let (feature, ms) = time(&v["body_built_by"]);
        rows.push(tr!("ui.surface_types_built_by", feature = &feature, time = &ms).to_string());
        timed = true;
    }
    Lines { rows, note: timed.then(|| tr!("ui.surface_types_time_note").to_string()) }
}

#[cfg(test)]
#[path = "surface_types_view_tests.rs"]
mod tests;
