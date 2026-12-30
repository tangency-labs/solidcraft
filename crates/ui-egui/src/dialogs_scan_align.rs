//! Live-preview 3-2-1 scan datum alignment dialog (`scan.align`, #14353).
//!
//! Lets the user select a point cloud or mesh occurrence(s), pick a primary plane (3+ measured
//! points or an existing plane/planar face), a secondary direction (2 points or an axis/edge),
//! and an explicit origin (projected onto the primary plane), then preview the rigid (`det = +1`)
//! alignment with 3D source/target axis triads and RMS/max absolute fit residuals before applying
//! in one undo step. Or it aligns by pairs of matching points ([`crate::dialogs_scan_pairs`]), or
//! by the closest fit to a scan nearby ([`crate::dialogs_scan_fit`]).

use crate::dialogs::tool_body::ToolBody;
use crate::tool_form::Field;
use std::collections::BTreeMap;
use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};

use cad_values::Vec3;
use egui::Stroke;
use serde_json::{Value, json};
use solidcraft_engine::doc::Mat;
use solidcraft_engine::doc::construct::ConstructGeom;
use solidcraft_engine::doc::ids::ObjectId;
use solidcraft_engine::geom::prelude::*;
use solidcraft_engine::schema::scan_align::ScanAlignResult;
use solidcraft_engine::{Sel, Session};
use solidcraft_theme::Tokens;
use solidcraft_ui_kit as ui_kit;

use crate::SolveApp;
use crate::dialogs::{Dialog, Kind};
use crate::selection::{
    AXES, BODIES, CLOUD_POINTS, CONSTRUCTION_POINTS, EDGES, ORIGIN, PLANAR_FACES, PLANES, POINTS, SNAP_POINTS, SelInput, VERTICES,
};
use crate::viewport::Proj;

const PLANE_PICKS: crate::selection::Accept = CLOUD_POINTS | VERTICES | PLANES | PLANAR_FACES | CONSTRUCTION_POINTS | POINTS | SNAP_POINTS;
const DIR_PICKS: crate::selection::Accept = CLOUD_POINTS | VERTICES | AXES | EDGES | CONSTRUCTION_POINTS | POINTS | SNAP_POINTS;
const ORIGIN_PICKS: crate::selection::Accept = CLOUD_POINTS | VERTICES | ORIGIN | CONSTRUCTION_POINTS | POINTS | SNAP_POINTS;

/// How the window aligns, in the order it offers them.
#[derive(Clone, Copy, Debug, Default, Hash, PartialEq, Eq, PartialOrd, Ord)]
pub enum Method {
    /// By a plane, a direction and an origin.
    #[default]
    Datums,
    /// By pairs of matching points (#14354).
    Pairs,
    /// By the closest fit to a mesh or cloud nearby (#14355).
    Fit,
}

impl Method {
    const ALL: [Method; 3] = [Method::Datums, Method::Pairs, Method::Fit];
}

/// Dialog state for `scan.align`.
#[derive(Clone, Debug)]
pub struct ScanAlignForm {
    /// Selected point cloud id, or `None` when aligning mesh occurrences from `inputs[0]`.
    pub target_cloud: Option<ObjectId>,
    /// Target frame: `"world"`, `"XZ"`, `"YZ"`, or a construction plane name.
    pub target_frame: String,
    /// Reverse the primary plane normal (`Z`) while keeping a right-handed frame (`det = +1`).
    pub flip_normal: bool,
    /// Reverse the projected in-plane direction (`X`) while keeping a right-handed frame.
    pub flip_direction: bool,
    /// Occurrences selected in mesh mode, retained when a point cloud is active.
    mesh_draft: Option<SelInput>,
    /// How to align.
    pub method: Method,
    /// The pairs picked so far.
    pub(crate) pairs: crate::dialogs_scan_pairs::PairDraft,
    /// What is typed for the closest fit.
    pub(crate) fit: crate::dialogs_scan_fit::FitDraft,
    /// The pick boxes of the ways to align that are not chosen, with their picks.
    pub(crate) stowed: BTreeMap<Method, Vec<SelInput>>,
    /// Cached non-mutating preview result keyed by `(doc_revision, input_hash)`.
    pub cached: Option<(u64, Result<ScanAlignResult, String>)>,
}

fn plane_idx(form: &ScanAlignForm) -> usize {
    usize::from(form.target_cloud.is_none())
}

/// Whether the boxes begin with the mesh parts to move.
fn has_mesh_input(d: &Dialog) -> bool {
    d.inputs.first().is_some_and(|i| i.label == MESH_OCCURRENCES)
}

fn sync_inputs(d: &mut Dialog, has_cloud: bool) {
    let has_mesh = has_mesh_input(d);
    let Kind::ScanAlign(form) = &mut d.kind else { return };
    if has_cloud && has_mesh {
        form.mesh_draft = Some(d.inputs.remove(0));
        d.active = d.active.saturating_sub(1);
    } else if !has_cloud && !has_mesh {
        d.inputs.insert(
            0,
            form.mesh_draft
                .take()
                .unwrap_or_else(|| SelInput::new(MESH_OCCURRENCES, BODIES, true).tip("scan_align.mesh_occurrences_tip").follows_control()),
        );
        d.active = 0;
    }
}

/// Align another way, with the picks made for it before.
fn switch_method(d: &mut Dialog, method: Method) {
    let first = usize::from(has_mesh_input(d));
    let Kind::ScanAlign(form) = &mut d.kind else { return };
    let shown = d.inputs.split_off(first.min(d.inputs.len()));
    d.inputs.extend(form.stowed.remove(&method).unwrap_or_default());
    form.stowed.insert(form.method, shown);
    form.method = method;
    d.active = d.inputs.iter().position(|i| i.items.is_empty()).unwrap_or(d.inputs.len().saturating_sub(1));
    d.error = None;
    d.pick_refused = None;
}

/// Start a new `scan.align` dialog targeting an explicitly clicked point cloud (e.g. from the
/// Point Cloud Browser context menu), falling back to [`start`] if that cloud no longer exists.
pub(crate) fn start_for_cloud(s: &Session, cloud_id: ObjectId) -> Dialog {
    if !s.doc.point_clouds.iter().any(|c| c.id == cloud_id) {
        return start(s);
    }
    build_dialog(Some(cloud_id))
}

/// Start a new `scan.align` dialog, pre-selecting a cloud if one is active/only cloud and no
/// occurrence is preselected.
pub(crate) fn start(s: &Session) -> Dialog {
    let pre_occ = s.selection.iter().any(|x| matches!(x, Sel::Occurrence { .. }));
    let pre_cloud = s.selection.iter().find_map(|x| match x {
        Sel::PointCloudPoint { cloud, .. } => Some(*cloud),
        _ => None,
    });
    let target_cloud = if pre_occ {
        None
    } else if let Some(cid) = pre_cloud {
        Some(cid)
    } else if s.doc.point_clouds.len() == 1 {
        s.doc.point_clouds.first().map(|c| c.id)
    } else {
        None
    };
    build_dialog(target_cloud)
}

fn build_dialog(target_cloud: Option<ObjectId>) -> Dialog {
    let form = ScanAlignForm {
        target_cloud,
        target_frame: "world".into(),
        flip_normal: false,
        flip_direction: false,
        mesh_draft: None,
        method: Method::Datums,
        pairs: Default::default(),
        fit: Default::default(),
        stowed: BTreeMap::from([(Method::Pairs, crate::dialogs_scan_pairs::inputs()), (Method::Fit, crate::dialogs_scan_fit::inputs())]),
        cached: None,
    };
    let mut inputs = Vec::with_capacity(4);
    if target_cloud.is_none() {
        inputs.push(SelInput::new(MESH_OCCURRENCES, BODIES, true).tip("scan_align.mesh_occurrences_tip").follows_control());
    }
    inputs.push(SelInput::new("Primary plane", PLANE_PICKS, true).tip("scan_align.primary_plane_tip"));
    inputs.push(SelInput::new("Direction", DIR_PICKS, true).tip("scan_align.direction_tip"));
    inputs.push(SelInput::new("Origin", ORIGIN_PICKS, true).tip("scan_align.origin_tip"));
    Dialog::new(Kind::ScanAlign(Box::new(form)), inputs)
}

/// Extract a 3D world point from any point-like selection item.
pub(crate) fn sel_point(app: &SolveApp, sel: &Sel) -> Option<[f64; 3]> {
    match sel {
        Sel::PointCloudPoint { point, .. } | Sel::Vertex { point, .. } | Sel::Face { point, .. } | Sel::Edge { point, .. } => {
            Some([point.x, point.y, point.z])
        }
        // The point picked, by its feature id when the pick carries one (#28984).
        Sel::ConstructionPoint { name, feature } => {
            let st = crate::open_meshing::shown_world(app);
            st.construct.iter().find_map(|c| match &c.geom {
                ConstructGeom::Point(p) if feature.map_or(c.name == *name, |id| c.feature == id) => Some([p.x, p.y, p.z]),
                _ => None,
            })
        }
        Sel::SketchPoint { id } => {
            let (sk, pt) = id.split_once(':')?;
            let sid: u64 = sk.parse().ok()?;
            let st = crate::open_meshing::shown_world(app);
            solidcraft_engine::doc::construct::sketch_point_position(&st, sid, pt).map(|p| [p.x, p.y, p.z])
        }
        _ => None,
    }
}

/// Extract occurrence paths from `inputs[0]`.
pub(crate) fn occurrence_paths(s: &Session, items: &[Sel]) -> Vec<Vec<u64>> {
    let mut out = Vec::new();
    for sel in items {
        let path = match sel {
            Sel::Occurrence { path } if !path.is_empty() => Some(path.clone()),
            Sel::Body { name } => crate::dialogs::occurrence_path_of_body(s, name),
            Sel::Face { body, .. } | Sel::Edge { body, .. } | Sel::Vertex { body, .. } => crate::dialogs::occurrence_path_of_body(s, body),
            _ => None,
        };
        if let Some(p) = path
            && !out.contains(&p)
        {
            out.push(p);
        }
    }
    out
}

/// Build the `scan.align` command JSON from dialog state.
pub(crate) fn build_params(app: &SolveApp, d: &Dialog, form: &ScanAlignForm, preview: bool) -> Result<Value, String> {
    let mut p = json!({"preview": preview});

    // Target: point cloud OR mesh occurrence(s)
    if let Some(cid) = form.target_cloud {
        if !app.session.doc.point_clouds.iter().any(|c| c.id == cid) {
            return Err(tr!("scan_align.err_pick_target").to_string());
        }
        p["cloud"] = json!(cid);
    } else {
        let items = d.inputs.first().map_or(&[][..], |i| i.items.as_slice());
        let paths = occurrence_paths(&app.session, items);
        if paths.is_empty() {
            return Err(tr!("scan_align.err_pick_target").to_string());
        }
        p["paths"] = json!(paths);
    }
    match form.method {
        Method::Datums => {}
        Method::Pairs => {
            crate::dialogs_scan_pairs::params(app, d, form, &mut p)?;
            return Ok(p);
        }
        Method::Fit => {
            crate::dialogs_scan_fit::params(app, d, form, &mut p)?;
            return Ok(p);
        }
    }

    p["flip_normal"] = json!(form.flip_normal);
    p["flip_direction"] = json!(form.flip_direction);
    if !form.target_frame.is_empty() && form.target_frame != "world" {
        p["target"] = json!(form.target_frame);
    }

    // Primary plane (existing plane / planar face OR >= 3 measured points)
    let base = plane_idx(form);
    let plane_items = d.inputs.get(base).map_or(&[][..], |i| i.items.as_slice());
    if plane_items.is_empty() {
        return Err(tr!("scan_align.err_need_plane").to_string());
    }
    if plane_items.len() == 1 {
        match &plane_items[0] {
            Sel::Plane { name, feature } => p["plane"] = json!(Sel::pick_key(name, *feature)),
            Sel::Face { point, .. } => p["plane"] = json!({"face": [point.x, point.y, point.z]}),
            _ => return Err(tr!("scan_align.err_need_three_points").to_string()),
        }
    } else {
        let mut pts = Vec::with_capacity(plane_items.len());
        for sel in plane_items {
            if let Some(pt) = sel_point(app, sel) {
                pts.push(pt);
            }
        }
        if pts.len() < 3 {
            return Err(tr!("scan_align.err_need_three_points").to_string());
        }
        p["plane"] = json!({"points": pts});
    }

    // Secondary direction (existing axis OR 2 distinct points OR straight edge)
    let dir_items = d.inputs.get(base + 1).map_or(&[][..], |i| i.items.as_slice());
    if dir_items.is_empty() {
        return Err(tr!("scan_align.err_need_direction").to_string());
    }
    if dir_items.len() == 1 {
        match &dir_items[0] {
            Sel::Axis { name, feature } => p["direction"] = json!(Sel::pick_key(name, *feature)),
            Sel::Edge { point, .. } => p["direction"] = json!({"edge": [point.x, point.y, point.z]}),
            _ => {
                return Err(tr!("scan_align.err_need_two_dir_points").to_string());
            }
        }
    } else {
        let a = sel_point(app, &dir_items[0]).ok_or_else(|| tr!("scan_align.err_need_two_dir_points").to_string())?;
        let b = sel_point(app, &dir_items[1]).ok_or_else(|| tr!("scan_align.err_need_two_dir_points").to_string())?;
        p["direction"] = json!({"from": a, "to": b});
    }

    // Explicit origin: one point, or several whose centroid the command takes (#32185).
    let origin_items = d.inputs.get(base + 2).map_or(&[][..], |i| i.items.as_slice());
    let origin_pts = origin_items
        .iter()
        .map(|sel| sel_point(app, sel))
        .collect::<Option<Vec<_>>>()
        .ok_or_else(|| tr!("scan_align.err_need_origin").to_string())?;
    match origin_pts.as_slice() {
        [] => return Err(tr!("scan_align.err_need_origin").to_string()),
        [one] => p["origin"] = json!(one),
        several => p["origin"] = json!({"points": several}),
    }

    Ok(p)
}

/// Command tuple for OK / occurrence live preview.
pub(crate) fn command(app: &SolveApp, d: &Dialog, form: &ScanAlignForm) -> Result<(&'static str, Value), String> {
    if form.method == Method::Fit {
        // A search is never begun by OK or a preview: they take what Fit found.
        let key = cache_key(app, d, form);
        let sol = match form.cached.as_ref().filter(|(cached, _)| *cached == key) {
            Some((_, found)) => found.clone()?,
            None => evaluate_preview(app, d, form)?,
        };
        if let Some(why) = crate::dialogs_scan_fit::no_place(&sol) {
            return Err(why);
        }
    }
    let p = build_params(app, d, form, false)?;
    Ok(("scan.align", p))
}

pub(crate) fn cache_key(app: &SolveApp, d: &Dialog, form: &ScanAlignForm) -> u64 {
    let mut h = DefaultHasher::new();
    app.session.revision.hash(&mut h);
    form.target_cloud.hash(&mut h);
    form.target_frame.hash(&mut h);
    form.flip_normal.hash(&mut h);
    form.flip_direction.hash(&mut h);
    form.method.hash(&mut h);
    match form.method {
        Method::Datums => {}
        Method::Pairs => crate::dialogs_scan_pairs::key(d, &form.pairs).hash(&mut h),
        Method::Fit => crate::dialogs_scan_fit::key(&form.fit).hash(&mut h),
    }
    for inp in &d.inputs {
        inp.items.len().hash(&mut h);
        for sel in &inp.items {
            format!("{sel:?}").hash(&mut h);
        }
    }
    h.finish()
}

/// Compute (or return cached) non-mutating alignment preview solution.
fn evaluate_preview(app: &SolveApp, d: &Dialog, form: &ScanAlignForm) -> Result<ScanAlignResult, String> {
    let params = build_params(app, d, form, true)?;
    if form.method == Method::Fit {
        return crate::dialogs_scan_fit::found(app, &params);
    }
    solidcraft_engine::preview_scan_align(&app.session, &params).map_err(|e| e.to_string())
}

/// Whether the view shows the scan where it is, because a place on it is being picked.
pub(crate) fn shows_in_place(d: &Dialog, form: &ScanAlignForm) -> bool {
    match form.method {
        Method::Datums => false,
        Method::Pairs => crate::dialogs_scan_pairs::picking(d, form),
        Method::Fit => crate::dialogs_scan_fit::picking(d),
    }
}

/// Live preview composed placement matrix for a point cloud while the `ScanAlign` dialog is open,
/// without mutating `app.session.doc`.
pub(crate) fn preview_cloud_transform(app: &SolveApp, cloud_id: ObjectId) -> Option<Mat> {
    let d = app.dialog.as_ref()?;
    let Kind::ScanAlign(form) = &d.kind else { return None };
    if form.target_cloud != Some(cloud_id) || shows_in_place(d, form) {
        return None;
    }
    let key = cache_key(app, d, form);
    let owned_res;
    let sol = if let Some((cached_key, cached_res)) = form.cached.as_ref()
        && *cached_key == key
    {
        cached_res.as_ref().ok()?
    } else {
        owned_res = evaluate_preview(app, d, form);
        owned_res.as_ref().ok()?
    };
    // A search that found no single place leaves the scan where it is.
    if crate::dialogs_scan_fit::no_place(sol).is_some() {
        return None;
    }
    sol.composed_transform
}

/// Draw the `scan.align` dialog fields inside the standard dialog card.
/// The meshes to align to, when the target is not a point cloud: under the Target row.
const MESH_OCCURRENCES: &str = "Mesh occurrences";

pub(crate) fn fields(host: &mut impl ToolBody, app: &SolveApp, d: &mut Dialog) {
    let Kind::ScanAlign(form_box) = &mut d.kind else { return };

    // Keep target_cloud valid if the cloud was deleted externally.
    let mut switched_cloud: Option<bool> = None;
    if let Some(cid) = form_box.target_cloud
        && !app.session.doc.point_clouds.iter().any(|c| c.id == cid)
    {
        form_box.target_cloud = None;
        switched_cloud = Some(false);
    }

    // 1. Target selector: any point cloud in the design, or mesh occurrence picks.
    let mut choices: Vec<(Option<ObjectId>, String)> = Vec::new();
    for c in &app.session.doc.point_clouds {
        choices.push((Some(c.id), c.name.clone()));
    }
    choices.push((None, tr!("scan_align.target_mesh_occurrences").to_string()));
    let selected_idx = choices.iter().position(|(id, _)| *id == form_box.target_cloud).unwrap_or(choices.len().saturating_sub(1));
    let labels: Vec<&str> = choices.iter().map(|(_, s)| s.as_str()).collect();
    let mut picked = selected_idx;
    host.show([Field::choice("scan_align_target", tr!("scan_align.target_label"), &mut picked, &labels)
        .reveals(&[MESH_OCCURRENCES])
        .with_help(tr!("scan_align.target_tip"))]);
    if let Some((next_cloud, _)) = choices.get(picked)
        && *next_cloud != form_box.target_cloud
    {
        form_box.target_cloud = *next_cloud;
        switched_cloud = Some(form_box.target_cloud.is_some());
    }

    // 2. How to align: a datum frame, pairs of matching points, or the closest fit.
    let mut method = Method::ALL.iter().position(|m| *m == form_box.method).unwrap_or(0);
    host.show([Field::choice(
        "scan_align_method",
        tr!("scan_align.method_label"),
        &mut method,
        &[tr!("scan_align.method_datums"), tr!("scan_align.method_pairs"), tr!("scan_align.method_fit")],
    )
    .reveals(&[
        crate::dialogs_scan_pairs::SCAN_POINT,
        crate::dialogs_scan_pairs::FIXED_POINT,
        crate::dialogs_scan_fit::REFERENCE,
        crate::dialogs_scan_fit::NEAR,
        crate::dialogs_scan_fit::NOT_NEAR,
    ])
    .with_help(tr!("scan_align.method_tip"))]);
    let switched_method = Method::ALL.get(method).copied().filter(|m| *m != form_box.method);

    if form_box.method == Method::Datums {
        datum_fields(host, app, form_box);
    }

    // Sync the pick boxes if the target kind or the method changed.
    if let Some(has_cloud) = switched_cloud {
        sync_inputs(d, has_cloud);
        crate::dialogs_scan_pairs::forget(d);
    }
    if let Some(method) = switched_method {
        switch_method(d, method);
        host.request_repaint();
        return;
    }

    let Kind::ScanAlign(form_box) = &d.kind else { return };
    if form_box.target_cloud.is_none() && crate::dialogs::align_moves_shared(&app.session, d.inputs.first().map_or(&[], |i| i.items.as_slice())) {
        host.show([Field::warning("shared_warning", tr!("scan_align.shared_warning"))]);
    }
    match form_box.method {
        Method::Datums => {
            refresh_preview(app, d);
            datum_outcome(host, app, d);
        }
        Method::Pairs => crate::dialogs_scan_pairs::fields(host, app, d),
        Method::Fit => crate::dialogs_scan_fit::fields(host, app, d),
    }
}

/// Work out the preview again when anything it hangs on changed.
pub(crate) fn refresh_preview(app: &SolveApp, d: &mut Dialog) {
    let Kind::ScanAlign(form) = &d.kind else { return };
    let key = cache_key(app, d, form);
    if form.cached.as_ref().is_some_and(|(cached, _)| *cached == key) {
        return;
    }
    let res = evaluate_preview(app, d, form);
    if let Kind::ScanAlign(form) = &mut d.kind {
        form.cached = Some((key, res));
    }
}

/// The target frame and the reversed axes.
fn datum_fields(host: &mut impl ToolBody, app: &SolveApp, form_box: &mut ScanAlignForm) {
    // Target frame selector: World Origin (XY), XZ, YZ, or any construction plane.
    let mut frames: Vec<(String, String)> =
        vec![("world".into(), tr!("scan_align.frame_world").to_string()), ("XZ".into(), "XZ".into()), ("YZ".into(), "YZ".into())];
    let st = crate::open_meshing::shown_world(app);
    for c in &st.construct {
        if matches!(c.geom, ConstructGeom::Plane(_)) && !frames.iter().any(|(k, _)| *k == c.name) {
            frames.push((c.name.clone(), c.name.clone()));
        }
    }
    let frame_idx = frames.iter().position(|(k, _)| *k == form_box.target_frame).unwrap_or(0);
    let frame_labels: Vec<&str> = frames.iter().map(|(_, l)| l.as_str()).collect();
    let mut picked_frame = frame_idx;
    host.show([Field::choice("scan_align_frame", tr!("scan_align.target_frame_label"), &mut picked_frame, &frame_labels)
        .with_help(tr!("scan_align.target_frame_tip"))]);
    if let Some((k, _)) = frames.get(picked_frame) {
        form_box.target_frame.clone_from(k);
    }

    // Axis reversal checkboxes (keep right-handed det = +1).
    let flip_n_lbl = tr!("scan_align.flip_normal");
    let flip_d_lbl = tr!("scan_align.flip_direction");
    host.show([
        Field::toggle("flip_normal", flip_n_lbl, &mut form_box.flip_normal).with_help(tr!("scan_align.flip_normal_tip")),
        Field::toggle("flip_direction", flip_d_lbl, &mut form_box.flip_direction).with_help(tr!("scan_align.flip_direction_tip")),
    ]);
}

/// What moves, how well the plane fits its points, and how far the origin was off it.
fn datum_outcome(host: &mut impl ToolBody, app: &SolveApp, d: &Dialog) {
    let Kind::ScanAlign(form_box) = &d.kind else { return };
    match form_box.cached.as_ref().map(|(_, r)| r) {
        Some(Ok(sol)) => {
            let moved = sol.moved_names.join(", ");
            host.show([crate::tool_form::Field::hint("scan_align.will_move", &tr!("scan_align.will_move", names = &moved))]);
            if let Some(plane) = sol.plane.as_ref().filter(|plane| plane.sample_count >= 3) {
                let rms = crate::length_input::model_drag(&app.session.doc, plane.rms_residual_mm, 0.001, 3);
                let max = crate::length_input::model_drag(&app.session.doc, plane.max_abs_residual_mm, 0.001, 3);
                let residuals = tr!("scan_align.plane_residuals", count = &plane.sample_count.to_string(), rms = &rms, max = &max);
                let residual = if plane.is_planar { Field::hint("residuals", &residuals) } else { Field::warning("residuals", &residuals) };
                host.show([residual]);
            }
            if let Some(origin) = sol.origin.as_ref().filter(|origin| origin.off_plane_distance_mm > 1e-4) {
                let off = crate::length_input::model_drag(&app.session.doc, origin.off_plane_distance_mm, 0.001, 3);
                host.show([crate::tool_form::Field::hint("scan_align.origin_projected", &tr!("scan_align.origin_projected", offset = &off))]);
            }
        }
        Some(Err(msg)) => {
            host.show([Field::warning("preview_error", msg)]);
        }
        None => {}
    }
}

fn arr_vec(a: [f64; 3]) -> Vec3 {
    Vec3::new(a[0], a[1], a[2])
}

fn draw_triad(painter: &egui::Painter, proj: &Proj, origin: Vec3, x: Vec3, y: Vec3, z: Vec3, axis_len: f64, alpha: f32, width: f32, t: &Tokens) {
    let Some(o2) = proj.to_screen(origin) else { return };
    for (dir, color) in [(x, t.axis_x), (y, t.axis_y), (z, t.axis_z)] {
        let Some(end2) = proj.to_screen(origin + dir * axis_len) else { continue };
        painter.line_segment([o2, end2], Stroke::new(width, color.gamma_multiply(alpha)));
    }
    painter.circle_filled(o2, 3.5, t.text.gamma_multiply(alpha));
    painter.circle_stroke(o2, 4.5, Stroke::new(1.5, t.accent.gamma_multiply(alpha)));
}

/// Mark a pair: a dot on the scan, a ring on the reference, a line between them, and its number.
fn draw_pair(painter: &egui::Painter, proj: &Proj, mark: &crate::dialogs_scan_pairs::Mark, t: &Tokens) {
    let on_screen = |p: Option<Vec3>| p.and_then(|p| proj.to_screen(p)).filter(|p| p.x.is_finite() && p.y.is_finite());
    let (scan, fixed) = (on_screen(mark.scan), on_screen(mark.fixed));
    let (color, size) = if mark.lit { (t.accent, 4.5) } else { (t.accent.gamma_multiply(0.6), 3.5) };
    if let (Some(a), Some(b)) = (scan, fixed) {
        painter.extend(ui_kit::dashed_line(&[a, b], painter.clip_rect(), Stroke::new(1.25, color), 4.5, 3.5));
    }
    if let Some(p) = scan {
        painter.circle(p, size, color, Stroke::new(1.25, t.text));
    }
    if let Some(p) = fixed {
        painter.circle_stroke(p, size + 2.0, Stroke::new(1.75, color));
    }
    // One number where the two points meet, one at each while they are apart.
    let near = |a: egui::Pos2, b: egui::Pos2| egui::Rect::from_center_size(a, egui::Vec2::splat(24.0)).contains(b);
    let numbered = [scan.filter(|a| !fixed.is_some_and(|b| near(*a, b))), fixed];
    for p in numbered.into_iter().flatten() {
        let font = egui::FontId::proportional(t.font_body);
        painter.text(p + egui::vec2(8.0, -8.0), egui::Align2::LEFT_BOTTOM, mark.number.to_string(), font, t.text);
    }
}

/// Mark a place to go by or to leave out: a dot, and how far round it the scan counts or not.
fn draw_place(painter: &egui::Painter, proj: &Proj, mark: &crate::dialogs_scan_fit::Mark, t: &Tokens) {
    let color = if mark.left_out { t.warning } else { t.accent };
    let (right, _, _) = proj.cam.basis();
    let on_screen = |p: Vec3| proj.to_screen(p).filter(|p| p.x.is_finite() && p.y.is_finite());
    let (Some(at), Some(rim)) = (on_screen(mark.at), on_screen(mark.at + right * mark.radius)) else { return };
    painter.circle(at, 3.5, color, Stroke::new(1.25, t.text));
    painter.circle(at, (rim - at).length(), color.gamma_multiply(0.12), Stroke::new(1.5, color));
}

/// Draw 3D datum triads (source and target frames) and off-plane origin projection on the canvas.
pub(crate) fn overlay(app: &SolveApp, painter: &egui::Painter, proj: &Proj, d: &Dialog) {
    let Kind::ScanAlign(form) = &d.kind else { return };
    let t = Tokens::get();
    match form.method {
        Method::Datums => {}
        Method::Pairs => {
            for mark in crate::dialogs_scan_pairs::marks(app, d, form) {
                draw_pair(painter, proj, &mark, &t);
            }
            return;
        }
        Method::Fit => {
            for mark in crate::dialogs_scan_fit::marks(app, d, form) {
                draw_place(painter, proj, &mark, &t);
            }
            return;
        }
    }
    let Some((_, Ok(sol))) = form.cached.as_ref() else { return };
    let (Some(source), Some(target), Some(origin)) = (&sol.source_frame, &sol.target_frame, &sol.origin) else { return };

    // Choose a readable triad axis length proportional to camera distance.
    let src_o = arr_vec(source.origin);
    let tgt_o = arr_vec(target.origin);
    let cam_dist = proj.cam.eye().dist(src_o).max(1.0);
    let axis_len = (cam_dist * 0.14).clamp(5.0, 200.0);

    // Draw target frame triad (subtle, dashed-like lower alpha) and source frame triad (bold).
    draw_triad(painter, proj, tgt_o, arr_vec(target.x_axis), arr_vec(target.y_axis), arr_vec(target.z_axis), axis_len, 0.55, 1.75, &t);
    draw_triad(painter, proj, src_o, arr_vec(source.x_axis), arr_vec(source.y_axis), arr_vec(source.z_axis), axis_len, 1.0, 2.5, &t);

    // If the picked origin lies off-plane, show both positions connected by a clipped dashed line.
    if origin.off_plane_distance_mm > 1e-4 {
        let raw_o = arr_vec(origin.raw_origin);
        if let (Some(a), Some(b)) = (proj.to_screen(raw_o), proj.to_screen(src_o))
            && a.x.is_finite()
            && a.y.is_finite()
            && b.x.is_finite()
            && b.y.is_finite()
        {
            painter.extend(ui_kit::dashed_line(&[a, b], painter.clip_rect(), Stroke::new(1.5, t.warning), 4.5, 3.5));
            painter.circle_filled(a, 3.5, t.warning);
            painter.circle_stroke(a, 5.0, Stroke::new(1.25, t.text));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dialogs::apply_commands;
    use crate::scenario::Harness;

    fn unique_tmp_dir(tag: &str) -> std::path::PathBuf {
        use std::sync::atomic::{AtomicU64, Ordering};
        static NEXT: AtomicU64 = AtomicU64::new(1);
        let seq = NEXT.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!("solidcraft-ui-scan-align-{tag}-{}-{seq}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn insert_tilted_cloud(h: &mut Harness) -> (ObjectId, std::path::PathBuf) {
        let dir = unique_tmp_dir("cloud");
        let ply = dir.join("tilted_scan.ply");
        // 4 points on a 30°-tilted plane + 1 off-plane origin point (+10 mm along tilted +Z above pt 0)
        let text = "\
ply
format ascii 1.0
element vertex 5
property float x
property float y
property float z
end_header
10.0 20.0 5.0
35.980762 20.0 20.0
35.980762 50.0 20.0
10.0 50.0 5.0
5.0 20.0 13.660254
";
        std::fs::write(&ply, text).unwrap();
        let ins = h.app.run("pointcloud.insert", json!({"path": ply.to_string_lossy()})).unwrap();
        (ObjectId::from_json(&ins["cloud"]).unwrap(), dir)
    }

    #[test]
    fn scan_align_picks_and_toggles_origins_on_the_previewed_cloud() {
        let mut h = Harness::new();
        let (cloud_id, tmp_dir) = insert_tilted_cloud(&mut h);
        let cloud = h.app.session.doc.point_clouds[0].clone();
        let source = |index| cloud.world_point(index).unwrap();
        let selected = |index| Sel::PointCloudPoint { cloud: cloud_id, index, point: source(index) };
        let click = |h: &mut Harness, p: Vec3| h.step(&json!({"click": {"world": [p.x, p.y, p.z]}})).unwrap();
        h.app.cam.target = Vec3::new(18.0, 25.0, 0.0);
        h.app.cam.yaw = 0.0;
        h.app.cam.pitch = std::f64::consts::FRAC_PI_2;
        h.app.cam.distance = 100.0;

        h.app.start("scan.align");
        {
            let d = h.app.dialog.as_mut().unwrap();
            d.inputs[0].items = (0..4).map(selected).collect();
            d.inputs[1].items = vec![selected(0), selected(1)];
            d.active = 2;
        }
        h.frames(2);
        click(&mut h, source(0));
        assert_eq!(h.app.dialog.as_ref().unwrap().inputs[2].items, [selected(0)]);

        let mut preview = cloud.clone();
        preview.transform = preview_cloud_transform(&h.app, cloud_id).unwrap();
        let shown = preview.world_point(3).unwrap();
        let old = source(3);
        let ray = |p: Vec3| json!({"origin": [p.x, p.y, 100.0], "dir": [0, 0, -1]});
        let picked = h.call("engine.execute", json!({"command": "view.pick", "params": {"rays": [ray(old), ray(shown)], "cloud_radius": 0.1}}));
        assert_eq!(picked["result"]["hits"][0]["point_index"], 3, "{picked}");
        assert_eq!(picked["result"]["hits"][0]["point"], json!([old.x, old.y, old.z]));
        assert!(picked["result"]["hits"][1].is_null(), "a script should not pick the previewed placement: {picked}");

        click(&mut h, old);
        assert_eq!(h.app.dialog.as_ref().unwrap().inputs[2].items, [selected(0)]);
        click(&mut h, shown);
        assert_eq!(h.app.dialog.as_ref().unwrap().inputs[2].items, [selected(0), selected(3)]);
        preview.transform = preview_cloud_transform(&h.app, cloud_id).unwrap();
        let midpoint = (preview.world_point(0).unwrap() + preview.world_point(3).unwrap()) * 0.5;
        assert!(midpoint.dist(Vec3::ZERO) < 1e-3, "the preview should align the source midpoint: {midpoint:?}");

        click(&mut h, preview.world_point(3).unwrap());
        assert_eq!(h.app.dialog.as_ref().unwrap().inputs[2].items, [selected(0)]);
        assert_eq!(h.app.session.doc.point_clouds[0].transform, cloud.transform);
        let _ = std::fs::remove_dir_all(tmp_dir);
    }

    #[test]
    fn scan_align_dialog_previews_without_mutating_cancels_cleanly_and_applies_in_one_undo_step() {
        let mut h = Harness::new();
        let (cloud_id, tmp_dir) = insert_tilted_cloud(&mut h);
        let initial_transform = h.app.session.doc.point_clouds[0].transform;
        let undo_before = h.app.session.undo.len();

        h.app.start("scan.align");
        h.frames(2);
        {
            let d = h.app.dialog.as_ref().expect("scan.align dialog opens");
            let Kind::ScanAlign(form) = &d.kind else { panic!("expected ScanAlign dialog") };
            assert_eq!(form.target_cloud, Some(cloud_id));
            assert_eq!(d.inputs.len(), 3, "cloud mode omits mesh-occurrence picker");
            assert_eq!(d.inputs[0].label, "Primary plane");
            assert_eq!(d.active, 0, "starts directly on Primary plane when single cloud is auto-selected");
        }

        let picks: Vec<Sel> = (0..5)
            .map(|idx| {
                let p = h.app.session.doc.point_clouds[0].world_point(idx).unwrap();
                Sel::PointCloudPoint { cloud: cloud_id, index: idx, point: p }
            })
            .collect();
        {
            let d = h.app.dialog.as_mut().unwrap();
            d.inputs[0].items = vec![picks[0].clone(), picks[1].clone(), picks[2].clone(), picks[3].clone()];
            d.inputs[1].items = vec![picks[0].clone(), picks[1].clone()];
            d.inputs[2].items = vec![picks[4].clone()]; // off-plane origin: 10 mm along tilted +Z
        }
        h.frames(2);

        // Live preview populates cached residuals and preview_cloud_transform without mutating doc.
        assert_eq!(h.app.session.doc.point_clouds[0].transform, initial_transform);
        assert_eq!(h.app.session.undo.len(), undo_before);
        let preview_mat = preview_cloud_transform(&h.app, cloud_id).expect("live preview transform ready");
        assert_ne!(preview_mat, initial_transform);
        {
            let d = h.app.dialog.as_ref().unwrap();
            let Kind::ScanAlign(form) = &d.kind else { panic!("expected ScanAlign") };
            let sol = form.cached.as_ref().expect("preview cached").1.as_ref().expect("valid solution");
            assert!(sol.plane.as_ref().unwrap().rms_residual_mm < 1e-4);
            assert!((sol.origin.as_ref().unwrap().off_plane_distance_mm - 10.0).abs() < 1e-3);
            assert!((sol.determinant - 1.0).abs() < 1e-9);
        }

        // Flip normal updates preview deterministically while preserving det = +1.
        {
            let d = h.app.dialog.as_mut().unwrap();
            if let Kind::ScanAlign(form) = &mut d.kind {
                form.flip_normal = true;
            }
        }
        h.frames(2);
        let flipped_mat = preview_cloud_transform(&h.app, cloud_id).expect("flipped preview ready");
        assert_ne!(flipped_mat, preview_mat);
        {
            let d = h.app.dialog.as_ref().unwrap();
            let Kind::ScanAlign(form) = &d.kind else { panic!("expected ScanAlign") };
            let sol = form.cached.as_ref().unwrap().1.as_ref().unwrap();
            assert!((sol.determinant - 1.0).abs() < 1e-9);
            assert_eq!(h.app.session.doc.point_clouds[0].transform, initial_transform);
        }

        // Cancel leaves document completely untouched.
        h.app.dialog = None;
        h.frames(1);
        assert_eq!(h.app.session.doc.point_clouds[0].transform, initial_transform);
        assert_eq!(h.app.session.undo.len(), undo_before);

        // Reopen, pick again, and apply OK in one undo step.
        h.app.start("scan.align");
        h.frames(1);
        {
            let d = h.app.dialog.as_mut().unwrap();
            d.inputs[0].items = vec![picks[0].clone(), picks[1].clone(), picks[2].clone(), picks[3].clone()];
            d.inputs[1].items = vec![picks[0].clone(), picks[1].clone()];
            d.inputs[2].items = vec![picks[4].clone()];
        }
        let cmds = apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap();
        assert_eq!(cmds.len(), 1);
        assert_eq!(cmds[0].0, "scan.align");
        h.app.run(&cmds[0].0, cmds[0].1.clone()).unwrap();
        h.app.dialog = None;

        assert_eq!(h.app.session.undo.len(), undo_before + 1);
        let aligned0 = h.app.session.doc.point_clouds[0].world_point(0).unwrap();
        let aligned1 = h.app.session.doc.point_clouds[0].world_point(1).unwrap();
        assert!(aligned0.dist(Vec3::ZERO) < 1e-3, "aligned origin landed at {aligned0:?}");
        assert!(aligned1.dist(Vec3::new(30.0, 0.0, 0.0)) < 1e-3, "aligned +X landed at {aligned1:?}");

        // Undo restores initial transform in one step.
        h.app.run("edit.undo", json!({})).unwrap();
        assert_eq!(h.app.session.doc.point_clouds[0].transform, initial_transform);

        let _ = std::fs::remove_dir_all(tmp_dir);
    }

    /// #14354: pairs are picked in the view, a point on the scan and then the same place on a solid.
    /// Three place the scan, a fourth shows which one is wrong, and nothing is changed before OK.
    #[test]
    fn pairs_of_points_are_picked_in_turn_and_place_the_scan() {
        let mut h = Harness::new();
        // The top corners of a 40 × 24 × 10 mm block, turned by 30° about Z and moved; then a
        // point 3 mm beside the third.
        let scan =
            [[100.0, 50.0, 10.0], [134.641016, 70.0, 10.0], [122.641016, 90.784610, 10.0], [88.0, 70.784610, 10.0], [125.641016, 90.784610, 10.0]];
        let dir = unique_tmp_dir("pairs");
        let ply = dir.join("scan.ply");
        let rows: String = scan.iter().map(|[x, y, z]| format!("{x} {y} {z}\n")).collect();
        let head = "ply\nformat ascii 1.0\nelement vertex 5\nproperty float x\nproperty float y\nproperty float z\nend_header\n";
        std::fs::write(&ply, format!("{head}{rows}")).unwrap();
        let ins = h.app.run("pointcloud.insert", json!({"path": ply.to_string_lossy()})).unwrap();
        let cloud = ObjectId::from_json(&ins["cloud"]).unwrap();
        h.app.run("solid.box", json!({"length": 40, "width": 24, "height": 10, "corner": [0, 0, 0]})).unwrap();
        let corners = [[0.0, 0.0, 10.0], [40.0, 0.0, 10.0], [40.0, 24.0, 10.0], [0.0, 24.0, 10.0]];
        let before = h.app.session.doc.clone();
        h.app.cam.target = Vec3::new(65.0, 45.0, 0.0);
        h.app.cam.yaw = 0.0;
        h.app.cam.pitch = std::f64::consts::FRAC_PI_2;
        h.app.cam.distance = 260.0;

        h.app.start("scan.align");
        h.frames(2);
        switch_method(h.app.dialog.as_mut().unwrap(), Method::Pairs);
        h.frames(3);
        let click = |h: &mut Harness, p: [f64; 3]| {
            h.step(&json!({"click": {"world": p}})).unwrap();
            h.frames(2);
        };
        let press = |h: &mut Harness, name: &str| {
            h.step(&json!({"click": {"handle": name}})).unwrap();
            h.frames(3);
        };
        let active = |h: &Harness| h.app.dialog.as_ref().unwrap().active_input().unwrap().label;
        fn solved(h: &Harness) -> Result<ScanAlignResult, String> {
            let Kind::ScanAlign(form) = &h.app.dialog.as_ref().unwrap().kind else { panic!("expected ScanAlign") };
            form.cached.as_ref().unwrap().1.clone()
        }

        // A corner of the block is not on the scan, nor a point of the scan on the reference.
        assert_eq!(active(&h), crate::dialogs_scan_pairs::SCAN_POINT);
        click(&mut h, corners[0]);
        assert_eq!(h.app.dialog.as_ref().unwrap().pick_refused, Some("scan_align.err_not_on_scan"));
        for i in 0..3 {
            assert_eq!(active(&h), crate::dialogs_scan_pairs::SCAN_POINT, "pair {i}");
            assert!(solved(&h).is_err() && preview_cloud_transform(&h.app, cloud).is_none());
            click(&mut h, scan[i]);
            assert_eq!(active(&h), crate::dialogs_scan_pairs::FIXED_POINT, "pair {i}");
            click(&mut h, scan[4]);
            assert_eq!(h.app.dialog.as_ref().unwrap().pick_refused, Some("scan_align.err_on_scan"));
            click(&mut h, corners[i]);
        }
        let three = solved(&h).unwrap();
        assert!(three.max_mm.unwrap() < 1e-3 && three.check == Some(vec![]) && three.pairs[0].rms_without_mm.is_none(), "{three:?}");
        assert!(preview_cloud_transform(&h.app, cloud).is_some(), "the scan shows in its new place");

        // A fourth pair. While it is picked the scan shows where it is.
        press(&mut h, "scan_align_pair_add");
        assert!(preview_cloud_transform(&h.app, cloud).is_none());
        click(&mut h, scan[3]);
        assert!(solved(&h).unwrap_err().contains("Pair 4"), "a pair with one point is not passed over");
        click(&mut h, corners[3]);
        assert!(solved(&h).unwrap().max_mm.unwrap() < 1e-3);
        // Pair 3 again, 3 mm off. Emptied, it is still one of the pairs.
        press(&mut h, "dialog:list:pair_3");
        press(&mut h, "scan_align_pair_again");
        assert!(solved(&h).unwrap_err().contains("Pair 3"));
        click(&mut h, scan[4]);
        click(&mut h, corners[2]);
        let off = solved(&h).unwrap();
        assert_eq!((off.within_tolerance, off.check.clone()), (Some(false), Some(vec![3])), "{off:?}");
        assert!(off.pairs[2].rms_without_mm.unwrap() < 1e-3 && (off.pairs[2].distance_without_mm.unwrap() - 3.0).abs() < 1e-3, "{off:?}");
        press(&mut h, "scan_align_pair_remove");
        assert!(solved(&h).unwrap().pairs.len() == 3 && solved(&h).unwrap().max_mm.unwrap() < 1e-3);
        assert_eq!(h.app.session.doc, before, "nothing moves before OK");

        // OK moves the scan in one step.
        let undo = h.app.session.undo.len();
        let cmds = apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap();
        assert_eq!((cmds.len(), cmds[0].0.as_str(), cmds[0].1["pairs"].as_array().map(Vec::len)), (1, "scan.align", Some(3)));
        h.app.run(&cmds[0].0, cmds[0].1.clone()).unwrap();
        assert_eq!(h.app.session.undo.len(), undo + 1);
        for (i, [x, y, z]) in corners.into_iter().enumerate() {
            let got = h.app.session.doc.point_clouds[0].world_point(i).unwrap();
            assert!(got.dist(Vec3::new(x, y, z)) < 1e-3, "{got:?}");
        }
        let _ = std::fs::remove_dir_all(dir);
    }

    /// #14354: when the solid a point was picked on goes or moves, its place is no longer the one
    /// picked: the window asks for the pair again. A scan that moves takes its points along.
    #[test]
    fn a_pair_picked_on_what_has_changed_since_is_asked_for_again() {
        let mut h = Harness::new();
        let (cloud, dir) = insert_tilted_cloud(&mut h);
        h.app.run("solid.box", json!({"length": 40, "width": 24, "height": 10, "corner": [0, 0, 0]})).unwrap();
        let body = crate::open_meshing::session_world(&h.app.session).bodies[0].name.clone();
        h.app.start("scan.align");
        h.frames(2);
        switch_method(h.app.dialog.as_mut().unwrap(), Method::Pairs);
        h.frames(2);
        for (index, at) in [[0.0, 0.0, 0.0], [40.0, 0.0, 0.0], [40.0, 24.0, 0.0]].into_iter().enumerate() {
            let point = h.app.session.doc.point_clouds[0].world_point(index).unwrap();
            let mut d = h.app.dialog.take().unwrap();
            d.pick(&h.app.session, Sel::PointCloudPoint { cloud, index, point });
            d.pick(&h.app.session, Sel::Vertex { body: body.clone(), point: arr_vec(at) });
            h.app.dialog = Some(d);
            h.frames(3);
        }
        let solved = |h: &Harness| {
            let Kind::ScanAlign(form) = &h.app.dialog.as_ref().unwrap().kind else { panic!("expected ScanAlign") };
            form.cached.as_ref().unwrap().1.clone()
        };
        let first = solved(&h).unwrap();

        h.app.run("pointcloud.edit", json!({"cloud": cloud, "matrix": [1, 0, 0, 5, 0, 1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1]})).unwrap();
        h.frames(2);
        let moved = solved(&h).unwrap();
        assert!((moved.rms_mm.unwrap() - first.rms_mm.unwrap()).abs() < 1e-9 && moved.world_transform != first.world_transform);

        h.app.run("solid.move", json!({"bodies": [body], "translate": [0, 0, 5]})).unwrap();
        h.frames(2);
        assert!(solved(&h).unwrap_err().contains("pair 1"), "{:?}", solved(&h));
        assert!(apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).is_err(), "OK applies no stale fit");
        let _ = std::fs::remove_dir_all(dir);
    }

    /// #14354: a point on another scan that stays holds only while that scan stays.
    #[test]
    fn a_pair_on_another_scan_is_asked_for_again_once_that_scan_moves() {
        let mut h = Harness::new();
        let (cloud, dir) = insert_tilted_cloud(&mut h);
        let (fixed, other_dir) = insert_tilted_cloud(&mut h);
        h.app.dialog = Some(start_for_cloud(&h.app.session, cloud));
        switch_method(h.app.dialog.as_mut().unwrap(), Method::Pairs);
        h.frames(2);
        let turned = json!({"cloud": fixed, "matrix": [0, -1, 0, 60, 1, 0, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1]});
        h.app.run("pointcloud.edit", turned).unwrap();
        for index in 0..3 {
            let mut d = h.app.dialog.take().unwrap();
            for (cloud, at) in [(cloud, 0), (fixed, 1)] {
                let point = h.app.session.doc.point_clouds[at].world_point(index).unwrap();
                d.pick(&h.app.session, Sel::PointCloudPoint { cloud, index, point });
            }
            h.app.dialog = Some(d);
            h.frames(3);
        }
        let solved = |h: &Harness| {
            let Kind::ScanAlign(form) = &h.app.dialog.as_ref().unwrap().kind else { panic!("expected ScanAlign") };
            form.cached.as_ref().unwrap().1.clone()
        };
        assert!(solved(&h).unwrap().max_mm.unwrap() < 1e-3, "{:?}", solved(&h));
        h.app.run("pointcloud.edit", json!({"cloud": fixed, "matrix": [1, 0, 0, 5, 0, 1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1]})).unwrap();
        h.frames(2);
        assert!(solved(&h).unwrap_err().contains("pair 1"), "{:?}", solved(&h));
        for dir in [dir, other_dir] {
            let _ = std::fs::remove_dir_all(dir);
        }
    }

    /// #14354: a part stands in every copy of its assembly at one placement, so aligning it moves
    /// it in all of them: its other copies are no reference, nor are they the scan that was picked.
    #[test]
    fn the_same_part_in_another_copy_of_its_assembly_is_no_reference() {
        let mut h = Harness::new();
        let sub = h.app.run("component.create", json!({"name": "Fixture"})).unwrap();
        let (first, fixture) = (sub["occurrence"].as_u64().unwrap(), sub["component"].as_u64().unwrap());
        h.app.run("component.activate", json!({"component": fixture})).unwrap();
        let part = h.app.run("component.create", json!({"name": "Part"})).unwrap();
        let (child, part) = (part["occurrence"].as_u64().unwrap(), part["component"].as_u64().unwrap());
        h.app.run("component.activate", json!({"component": part})).unwrap();
        h.app.run("solid.box", json!({"length": 40, "width": 24, "height": 10})).unwrap();
        h.app.run("component.activate", json!({"component": "root"})).unwrap();
        let second = h.app.run("occurrence.copy", json!({"component": fixture, "translate": [100, 0, 0]})).unwrap()["occurrence"].as_u64().unwrap();
        h.app.run("solid.box", json!({"length": 5, "width": 5, "height": 5, "corner": [0, 80, 0], "body_name": "Stays"})).unwrap();

        let s = &h.app.session;
        let mut d = build_dialog(None);
        d.inputs[0].items = vec![Sel::Occurrence { path: vec![first, child] }];
        switch_method(&mut d, Method::Pairs);
        let corner_of = |path: &[u64]| {
            let world = crate::open_meshing::session_world(s);
            let on = |b: &&solidcraft_engine::doc::ModelBody| crate::dialogs::body_placement_path(s, &b.name).unwrap_or_default() == path;
            Sel::Vertex { body: world.bodies.iter().find(on).unwrap().name.clone(), point: Vec3::ZERO }
        };
        let (here, copy) = (corner_of(&[first, child]), corner_of(&[second, child]));
        let stays = Sel::Vertex { body: "Stays".into(), point: Vec3::ZERO };
        let mut refused = |label: &str, sel: &Sel| {
            d.active = d.inputs.iter().position(|i| i.label == label).unwrap();
            let Kind::ScanAlign(form) = &d.kind else { panic!("expected ScanAlign") };
            crate::dialogs_scan_pairs::refused(s, &d, form, sel)
        };
        let (scan, fixed) = (crate::dialogs_scan_pairs::SCAN_POINT, crate::dialogs_scan_pairs::FIXED_POINT);
        assert_eq!([&here, &copy, &stays].map(|x| refused(scan, x)), [None, Some("scan_align.err_not_on_scan"), Some("scan_align.err_not_on_scan")]);
        assert_eq!([&here, &copy, &stays].map(|x| refused(fixed, x)), [Some("scan_align.err_on_scan"), Some("scan_align.err_on_scan"), None]);
    }

    /// Two boxes on each other as a mesh, and a scan of them that lies 1.2° and up to 2 mm off.
    /// The mesh's name, the scan and where its first and last points belong.
    fn insert_part_and_scan(h: &mut Harness) -> (String, ObjectId, [Vec3; 2]) {
        let mut stl = String::from("solid part\n");
        let mut home = Vec::new();
        for [lo, hi] in [[[0.0, 0.0, 0.0], [60.0, 40.0, 12.0]], [[0.0, 0.0, 12.0], [20.0, 30.0, 20.0]]] {
            let (a, b) = (arr_vec(lo), arr_vec(hi));
            let (x, y, z) = (Vec3::new(b.x - a.x, 0.0, 0.0), Vec3::new(0.0, b.y - a.y, 0.0), Vec3::new(0.0, 0.0, b.z - a.z));
            for [at, u, v] in [[a, x, y], [a, y, z], [a, z, x], [b, -x, -y], [b, -y, -z], [b, -z, -x]] {
                for t in [[at, at + u, at + u + v], [at, at + u + v, at + v]] {
                    let rows: String = t.iter().map(|p| format!("vertex {} {} {}\n", p.x, p.y, p.z)).collect();
                    stl += &format!("facet normal 0 0 0\nouter loop\n{rows}endloop\nendfacet\n");
                }
                for k in 0..100 {
                    home.push(at + u * (((k / 10) as f64 + 0.45) / 10.0) + v * (((k % 10) as f64 + 0.55) / 10.0));
                }
            }
        }
        let dir = unique_tmp_dir("fit");
        std::fs::write(dir.join("part.stl"), stl + "endsolid part\n").unwrap();
        let (sin, cos) = cad_geom::det::sin_cos(1.2_f64.to_radians());
        let rows: String = home.iter().map(|p| format!("{} {} {}\n", p.x * cos - p.y * sin + 1.1, p.x * sin + p.y * cos - 0.6, p.z + 0.8)).collect();
        let head = "property float x\nproperty float y\nproperty float z\nend_header\n";
        std::fs::write(dir.join("scan.ply"), format!("ply\nformat ascii 1.0\nelement vertex {}\n{head}{rows}", home.len())).unwrap();
        h.app.run("file.insert_mesh", json!({"path": dir.join("part.stl").to_string_lossy(), "units": "mm"})).unwrap();
        let ins = h.app.run("pointcloud.insert", json!({"path": dir.join("scan.ply").to_string_lossy()})).unwrap();
        let _ = std::fs::remove_dir_all(dir);
        let mesh = crate::open_meshing::session_world(&h.app.session).bodies[0].name.clone();
        (mesh, ObjectId::from_json(&ins["cloud"]).unwrap(), [home[0], home[home.len() - 1]])
    }

    fn press(h: &mut Harness, name: &str) {
        h.step(&json!({"click": {"handle": name}})).unwrap();
        h.frames(2);
    }

    fn fit_state(h: &Harness) -> &ScanAlignForm {
        let Kind::ScanAlign(form) = &h.app.dialog.as_ref().unwrap().kind else { panic!("expected ScanAlign") };
        form
    }

    /// Frames until the search beside the window has ended.
    fn wait_for_fit(h: &mut Harness) {
        for _ in 0..2000 {
            h.frames(1);
            if h.app.scan_fitting.is_none() && !fit_state(h).fit.running {
                h.frames(2);
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        panic!("the search did not end");
    }

    fn pick(h: &mut Harness, label: &str, sel: Sel) {
        let mut d = h.app.dialog.take().unwrap();
        d.active = d.inputs.iter().position(|i| i.label == label).unwrap();
        d.pick(&h.app.session, sel);
        h.app.dialog = Some(d);
        h.frames(2);
    }

    /// #14355: a scan near its place is fitted to a mesh once Fit is pressed. Nothing moves before
    /// OK, OK is one step, and a search that finds no single place can't be applied.
    #[test]
    fn a_scan_is_fitted_to_a_mesh_when_asked_and_moves_on_ok() {
        let mut h = Harness::new();
        let (mesh, cloud, home) = insert_part_and_scan(&mut h);
        let before = h.app.session.doc.clone();
        h.app.start("scan.align");
        h.frames(2);
        switch_method(h.app.dialog.as_mut().unwrap(), Method::Fit);
        h.frames(2);
        let answer = |h: &Harness| fit_state(h).cached.as_ref().unwrap().1.clone();
        assert_eq!(answer(&h).unwrap_err(), tr!("scan_align.err_need_reference"));
        // The scan lies on the mesh, right under the pointer: the click goes through it.
        h.app.cam.target = Vec3::new(30.0, 20.0, 0.0);
        h.app.cam.yaw = 0.0;
        h.app.cam.pitch = std::f64::consts::FRAC_PI_2;
        h.app.cam.distance = 160.0;
        let on_scan = h.app.session.doc.point_clouds[0].world_point(344).unwrap();
        // What a click on the mesh needs is made beside the window.
        for _ in 0..200 {
            h.step(&json!({"click": {"world": [on_scan.x, on_scan.y, on_scan.z]}})).unwrap();
            h.frames(2);
            if !h.app.dialog.as_ref().unwrap().inputs[0].items.is_empty() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        let d = h.app.dialog.as_ref().unwrap();
        assert_eq!(d.inputs[0].items, [Sel::Body { name: mesh }], "refused: {:?}", d.pick_refused);
        assert_eq!(answer(&h).unwrap_err(), tr!("scan_align.fit_press"), "it waits to be asked");
        assert!(apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).is_err() && preview_cloud_transform(&h.app, cloud).is_none());

        press(&mut h, "scan_align_fit_start");
        wait_for_fit(&mut h);
        let sol = answer(&h).unwrap();
        let info = sol.refine.as_ref().unwrap();
        assert!(info.before.rms_mm > 0.5 && info.after.rms_mm < 1e-3, "{info:?}");
        assert!(preview_cloud_transform(&h.app, cloud).is_some(), "the scan shows in its new place");
        assert_eq!(h.app.session.doc, before, "nothing moves before OK");

        // Other settings ask for a new search; the old ones find their answer again.
        let set = |h: &mut Harness, text: &str| {
            let Kind::ScanAlign(form) = &mut h.app.dialog.as_mut().unwrap().kind else { panic!("expected ScanAlign") };
            form.fit.set_distance(text);
            h.frames(2);
        };
        set(&mut h, "0.05 mm");
        assert_eq!(answer(&h).unwrap_err(), tr!("scan_align.fit_press"));
        press(&mut h, "scan_align_fit_start");
        wait_for_fit(&mut h);
        let sol = answer(&h).unwrap();
        assert!(crate::dialogs_scan_fit::no_place(&sol).is_some(), "almost nothing lies so near: {:?}", sol.refine);
        assert!(apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).is_err() && preview_cloud_transform(&h.app, cloud).is_none());

        set(&mut h, "");
        press(&mut h, "scan_align_fit_start");
        wait_for_fit(&mut h);
        let undo = h.app.session.undo.len();
        let cmds = apply_commands(&h.app, h.app.dialog.as_ref().unwrap()).unwrap();
        assert_eq!((cmds.len(), cmds[0].0.as_str()), (1, "scan.align"));
        h.app.run(&cmds[0].0, cmds[0].1.clone()).unwrap();
        assert_eq!(h.app.session.undo.len(), undo + 1);
        let scan = &h.app.session.doc.point_clouds[0];
        for (i, at) in [(0, home[0]), (scan.points.len() - 1, home[1])] {
            let got = scan.world_point(i).unwrap();
            assert!(got.dist(at) < 2e-3, "{got:?} instead of {at:?}");
        }
    }

    /// #14355: Stop, a change or another way to align calls a search off, and what it would have
    /// found is not taken. A solid, or the scan itself, is no reference.
    #[test]
    fn a_fit_called_off_leaves_no_answer_and_a_solid_is_no_reference() {
        let mut h = Harness::new();
        let (mesh, cloud, _) = insert_part_and_scan(&mut h);
        h.app.run("solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [90, 0, 0]})).unwrap();
        let solid = crate::open_meshing::session_world(&h.app.session).bodies.iter().find(|b| b.name != mesh).unwrap().name.clone();
        h.app.start("scan.align");
        h.frames(2);
        if fit_state(&h).target_cloud.is_none() {
            let Kind::ScanAlign(form) = &mut h.app.dialog.as_mut().unwrap().kind else { panic!("expected ScanAlign") };
            form.target_cloud = Some(cloud);
        }
        switch_method(h.app.dialog.as_mut().unwrap(), Method::Fit);
        h.frames(2);
        let refused = |h: &Harness, sel: &Sel| {
            let d = h.app.dialog.as_ref().unwrap();
            assert_eq!(d.active_input().unwrap().label, crate::dialogs_scan_fit::REFERENCE);
            crate::dialogs_scan_pairs::refused(&h.app.session, d, fit_state(h), sel)
        };
        let own = Sel::PointCloudPoint { cloud, index: 0, point: h.app.session.doc.point_clouds[0].world_point(0).unwrap() };
        assert_eq!(refused(&h, &Sel::Body { name: solid }), Some("scan_align.err_solid"));
        assert_eq!(refused(&h, &own), Some("scan_align.err_on_scan"));
        assert_eq!(refused(&h, &Sel::Body { name: mesh.clone() }), None);

        pick(&mut h, crate::dialogs_scan_fit::REFERENCE, Sel::Body { name: mesh });
        let ask = |h: &mut Harness, what: crate::dialogs_scan_fit::Ask| {
            let Kind::ScanAlign(form) = &mut h.app.dialog.as_mut().unwrap().kind else { panic!("expected ScanAlign") };
            form.fit.ask = Some(what);
            let ctx = egui::Context::default();
            crate::dialogs_scan_fit::tick(&mut h.app, &ctx);
        };
        let before = h.app.session.doc.clone();
        ask(&mut h, crate::dialogs_scan_fit::Ask::Start);
        assert!(h.app.scan_fitting.is_some());
        ask(&mut h, crate::dialogs_scan_fit::Ask::Stop);
        assert!(h.app.scan_fitting.is_none(), "stopped");
        h.frames(3);
        assert_eq!(fit_state(&h).cached.as_ref().unwrap().1.clone().unwrap_err(), tr!("scan_align.fit_press"));

        ask(&mut h, crate::dialogs_scan_fit::Ask::Start);
        assert!(h.app.scan_fitting.is_some());
        switch_method(h.app.dialog.as_mut().unwrap(), Method::Pairs);
        h.frames(1);
        assert!(h.app.scan_fitting.is_none(), "another way to align");
        switch_method(h.app.dialog.as_mut().unwrap(), Method::Fit);
        h.frames(2);
        ask(&mut h, crate::dialogs_scan_fit::Ask::Start);
        h.app.dialog = None;
        h.frames(1);
        assert!(h.app.scan_fitting.is_none(), "closed");
        assert_eq!(h.app.session.doc, before);
    }

    /// #32184: every pick of the dialog, for a cloud or for mesh parts, says on hover what it
    /// is for and what can be picked, and still does after the target is switched.
    #[test]
    fn every_pick_of_the_dialog_explains_itself_on_hover() {
        // The app's messages are installed with it.
        let _app = Harness::new();
        let explained = |d: &Dialog| {
            for input in &d.inputs {
                let id = input.tip.unwrap_or_else(|| panic!("{} has no hover text", input.label));
                let text = solidcraft_ui_text::tr_by_id(id);
                assert!(text != id && text.len() > 40, "{}: {text}", input.label);
            }
        };
        let mut meshes = build_dialog(None);
        assert_eq!(meshes.inputs.len(), 4);
        explained(&meshes);
        explained(&build_dialog(Some(ObjectId::numbered(1))));
        let mut by_pairs = build_dialog(Some(ObjectId::numbered(1)));
        switch_method(&mut by_pairs, Method::Pairs);
        assert_eq!(by_pairs.inputs.len(), 2);
        explained(&by_pairs);
        switch_method(&mut by_pairs, Method::Fit);
        assert_eq!(by_pairs.inputs.len(), 3);
        explained(&by_pairs);
        sync_inputs(&mut meshes, true);
        sync_inputs(&mut meshes, false);
        assert_eq!(meshes.inputs.len(), 4);
        explained(&meshes);
        // The pick of an axis or two points says which way the direction runs.
        assert!(solidcraft_ui_text::tr_by_id("scan_align.direction_tip").contains("X axis"));
    }

    /// #32185: the Origin takes several points, and the command gets them all (it uses their
    /// centroid); one point is passed as the point it is, as before.
    #[test]
    fn several_origin_points_are_passed_on_for_their_centre() {
        let mut h = Harness::new();
        let (cloud_id, tmp_dir) = insert_tilted_cloud(&mut h);
        h.app.start("scan.align");
        h.frames(2);
        let picks: Vec<Sel> = (0..4)
            .map(|idx| Sel::PointCloudPoint { cloud: cloud_id, index: idx, point: h.app.session.doc.point_clouds[0].world_point(idx).unwrap() })
            .collect();
        let point = |sel: &Sel| {
            let Sel::PointCloudPoint { point, .. } = sel else { panic!("a cloud point") };
            json!([point.x, point.y, point.z])
        };
        let params = |h: &Harness| {
            let d = h.app.dialog.as_ref().unwrap();
            let Kind::ScanAlign(form) = &d.kind else { panic!("expected ScanAlign") };
            build_params(&h.app, d, form, true).unwrap()
        };
        {
            let d = h.app.dialog.as_mut().unwrap();
            assert!(d.inputs[2].multi, "the Origin takes more than one point");
            d.inputs[0].items = picks.clone();
            d.inputs[1].items = vec![picks[0].clone(), picks[1].clone()];
            d.inputs[2].items = vec![picks[2].clone()];
        }
        assert_eq!(params(&h)["origin"], point(&picks[2]));
        h.app.dialog.as_mut().unwrap().inputs[2].items = vec![picks[0].clone(), picks[2].clone(), picks[3].clone()];
        assert_eq!(params(&h)["origin"], json!({"points": [point(&picks[0]), point(&picks[2]), point(&picks[3])]}));
        // The preview the dialog shows is built from them without an error.
        h.frames(2);
        let d = h.app.dialog.as_ref().unwrap();
        let Kind::ScanAlign(form) = &d.kind else { panic!("expected ScanAlign") };
        assert!(form.cached.as_ref().is_some_and(|(_, r)| r.is_ok()), "the preview of several origin points");
        let _ = std::fs::remove_dir_all(tmp_dir);
    }

    #[test]
    fn changing_alignment_target_preserves_mesh_occurrence_picks() {
        let mut dialog = build_dialog(None);
        let mesh = Sel::Occurrence { path: vec![12] };
        dialog.inputs[0].items.push(mesh.clone());
        sync_inputs(&mut dialog, true);
        assert_eq!(dialog.inputs.first().unwrap().label, "Primary plane");
        sync_inputs(&mut dialog, false);
        assert_eq!(dialog.inputs[0].items, vec![mesh]);
    }

    #[test]
    fn context_menu_targets_clicked_cloud_and_mesh_face_picks_feed_datum_inputs() {
        let mut h = Harness::new();
        let (c1, dir1) = insert_tilted_cloud(&mut h);
        let dir2 = unique_tmp_dir("second");
        let ply2 = dir2.join("second.ply");
        std::fs::write(
            &ply2,
            "ply\nformat ascii 1.0\nelement vertex 3\nproperty float x\nproperty float y\nproperty float z\nend_header\n0 0 0\n10 0 0\n0 10 0\n",
        )
        .unwrap();
        let c2 = ObjectId::from_json(&h.app.run("pointcloud.insert", json!({"path": ply2.to_string_lossy()})).unwrap()["cloud"]).unwrap();

        // Even with a point on c1 selected, opening Align Scan from c2's context menu targets c2.
        h.app.session.selection = vec![Sel::PointCloudPoint { cloud: c1, index: 0, point: Vec3::ZERO }];
        let d = start_for_cloud(&h.app.session, c2);
        let Kind::ScanAlign(form) = &d.kind else { panic!("expected ScanAlign") };
        assert_eq!(form.target_cloud, Some(c2));

        // Mesh-occurrence mode accepts mesh face hits as exact points for Primary plane, Direction, and Origin.
        let stl = dir2.join("plate.stl");
        std::fs::write(&stl, "solid p\nfacet normal 0 0 1\nouter loop\nvertex 0 0 0\nvertex 20 0 0\nvertex 0 20 0\nendloop\nendfacet\nendsolid p\n")
            .unwrap();
        let ins = h.app.run("file.insert_mesh", json!({"path": stl.to_string_lossy()})).unwrap();
        let occ = ins["occurrence"].as_u64().unwrap();
        let body_name = h.app.session.occurrence_bodies(&[occ], true).unwrap()[0].clone();

        let mut md = build_dialog(None);
        for active_idx in [1usize, 2, 3] {
            md.active = active_idx;
            let hit = crate::viewport::Hit::Face { body: body_name.clone(), index: 0, point: Vec3::new(5.0, 5.0, 0.0) };
            let cand = md.candidate_on(&h.app.session, &hit, None);
            assert_eq!(
                cand,
                Some(Sel::Vertex { body: body_name.clone(), point: Vec3::new(5.0, 5.0, 0.0) }),
                "input {active_idx} should accept mesh face pick as a 3D point"
            );
        }

        let _ = std::fs::remove_dir_all(dir1);
        let _ = std::fs::remove_dir_all(dir2);
    }
}
