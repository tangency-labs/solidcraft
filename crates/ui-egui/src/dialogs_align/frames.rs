//! Align's optional oriented pair. The two extra picks only set U, so a complete
//! frame from a component or datum needs no more clicks than ordinary Align.
use super::{Dialog, Kind, Mat, Sel, SolveApp, Value, Vec3, construct_ref, json, pt, sels};
use crate::dialogs_assembly as assembly;
use crate::selection::{AXES, CONSTRUCTION_POINTS, EDGES, OCCURRENCES, SKETCH_LINES, SelInput};
use crate::viewport::Proj;
use solidcraft_math::vec_geom::Vec2Geom as _;
use solidcraft_theme::Tokens;

pub(crate) fn enabled(d: &Dialog) -> bool {
    d.extra.contains_key("match_axes")
}

/// The Browser can supply a complete frame in either primary pick slot.
pub(crate) fn picking(d: &Dialog) -> bool {
    matches!(&d.kind, Kind::Align { .. }) && matches!(d.active, 1 | 2) && enabled(d)
}

/// Keep the ownership of a Browser pick until after the moving paths
/// have been determined. Converting a frame to world coordinates loses it.
pub(crate) fn owner(app: &SolveApp, pick: &Sel) -> Option<Vec<u64>> {
    let s = &app.session;
    match pick {
        Sel::Occurrence { path } => Some(path.clone()),
        Sel::JointOrigin { name } => {
            let origin = s.joint_origin_for_alignment(&json!(name)).ok()?;
            let mut path = s.doc.occurrence_path(origin.occurrence)?;
            path.extend(origin.inside);
            Some(path)
        }
        Sel::ConstructionPoint { name, feature: None } | Sel::Axis { name, feature: None } | Sel::Plane { name, feature: None } => {
            solidcraft_engine::origins::datum(name).map(|d| d.path)
        }
        Sel::ConstructionPoint { feature: Some(id), .. } | Sel::Axis { feature: Some(id), .. } | Sel::Plane { feature: Some(id), .. } => {
            Some(s.feature_path(s.doc.feature(*id)?.component))
        }
        _ => None,
    }
}

pub(crate) fn axes(d: &Dialog) -> [bool; 6] {
    d.extra.get("match_axes").and_then(|v| serde_json::from_value(v.clone()).ok()).unwrap_or([true; 6])
}

pub(crate) fn configure(d: &mut Dialog, on: bool) {
    if on && d.inputs.len() == 3 {
        for label in ["align.from_u", "align.to_u"] {
            d.inputs.push(SelInput::new(label, EDGES | AXES | SKETCH_LINES, false).tip("align.u_tip"));
        }
    }
    if !on && enabled(d) {
        d.inputs.truncate(3);
        d.active = d.active.min(2);
        d.extra.remove("match_axes");
    }
    for i in d.inputs.iter_mut().skip(1).take(2) {
        i.accept &= !(OCCURRENCES | AXES | CONSTRUCTION_POINTS);
        if on {
            i.accept |= AXES | CONSTRUCTION_POINTS;
            if matches!(d.kind, Kind::Align { components: true, .. }) {
                i.accept |= OCCURRENCES;
            }
        }
    }
}

fn placement(m: Mat) -> Value {
    let v = |[x, y, z, _]: [f64; 4]| [x, y, z];
    json!({"occurrence":0,"frame":{"origin":v(m[3]),"x":v(m[0]),"z":v(m[2])}})
}

fn reference(app: &SolveApp, d: &Dialog, i: usize) -> Result<Value, String> {
    let s = &app.session;
    let pick = sels(d, i).first().ok_or(tr!("align.frame_pick"))?;
    let placed = |path: &[u64]| s.occurrence_placement(path).map(|p| placement(p.world)).map_err(|e| e.to_string());
    let mut origin = match pick {
        Sel::Occurrence { path } => placed(path)?,
        Sel::JointOrigin { name } => json!(name),
        Sel::ConstructionPoint { name, .. } if s.origin_point(name).is_some() => {
            let (path, _) = solidcraft_engine::origins::item(name).ok_or(tr!("align.frame_pick"))?;
            placed(&path)?
        }
        Sel::Vertex { body, point } if body.is_empty() => json!({"occurrence":0,"frame":{"origin":pt(*point),"x":[1,0,0],"z":[0,0,1]}}),
        Sel::SketchPoint { .. } | Sel::SketchCurve { .. } => construct_ref(app, pick)?,
        // Let the exact joint resolver decide the edge's middle or circle center.
        Sel::Edge { body, index, point } => {
            let path = assembly::placement_of_body(s, body).ok_or(tr!("align.frame_pick"))?;
            let key = if super::is_circle(s, body, *index) { "circle" } else { "edge" };
            let mut value = json!({"occurrence":path.last().copied().unwrap_or(0)});
            value[key] = pt(*point);
            if !path.is_empty() {
                value["path"] = json!(path);
            }
            value
        }
        _ => assembly::snap_in(app, d.inputs.get(i).ok_or(tr!("align.frame_pick"))?, pick).ok_or(tr!("align.frame_pick"))?.param,
    };
    if let Some(extra) = sels(d, i + 2).first() {
        if !["face", "circle", "plane", "axis"].iter().any(|k| origin.get(k).is_some()) {
            return Err(tr!("align.u_tip").into());
        }
        let line = match extra {
            Sel::SketchCurve { sketch: Some(sketch), id } => Some(Sel::ExternalSketchCurve { sketch: *sketch, id: id.clone() }),
            _ => None,
        };
        let mut x = assembly::alignment_pick(s, line.as_ref().unwrap_or(extra), false)?;
        if let Some(fields) = x.as_object_mut()
            && fields.remove("occurrence").and_then(|o| o.as_u64()) != Some(origin["occurrence"].as_u64().unwrap_or(0))
        {
            return Err(tr!("align.same_part").into());
        }
        origin["x"] = x;
    }
    Ok(origin)
}

pub(super) fn command(app: &SolveApp, d: &Dialog, mut p: Value, components: bool, angle: &str) -> Result<(&'static str, Value), String> {
    let allowed = axes(d);
    if !allowed.contains(&true) {
        return Err(tr!("align.enable_axis").into());
    }
    p["from_frame"] = reference(app, d, 1)?;
    p["to_frame"] = reference(app, d, 2)?;
    p["match_axes"] = json!(allowed);
    if allowed[3..].contains(&true) && !angle.trim().is_empty() {
        p["angle"] = json!(angle.trim());
    }
    Ok((if components { "occurrence.align" } else { "solid.align" }, p))
}

/// A preview can stand in for a refused axis change only while its frame picks
/// and moving objects still match this session. A new pick needs its own preview.
#[derive(Clone, PartialEq)]
pub(crate) struct Picks {
    revision: (u64, u64, u64),
    refs: [Option<Sel>; 4],
    moved: Vec<Sel>,
    components: bool,
}

fn picks(app: &SolveApp, d: &Dialog) -> Picks {
    let s = &app.session;
    Picks {
        revision: (d.opened, s.doc_revision(), s.model_revision()),
        refs: std::array::from_fn(|i| sels(d, i + 1).first().cloned()),
        moved: sels(d, 0).to_vec(),
        components: matches!(d.kind, Kind::Align { components: true, .. }),
    }
}

pub(crate) fn preview_picks(app: &SolveApp) -> Option<Box<Picks>> {
    let d = app.dialog.as_ref()?;
    (matches!(d.kind, Kind::Align { .. }) && enabled(d) && d.preview_enabled && !d.awaiting_pick).then(|| Box::new(picks(app, d)))
}

// Cache only the two display frames. Commands always resolve their own picks,
// including when a linked edge or face changes on a later rebuild.
fn triads(app: &SolveApp, d: &Dialog, ctx: &egui::Context) -> [Option<Mat>; 2] {
    let s = &app.session;
    let key = picks(app, d);
    let id = egui::Id::unique("align_frame_arrows");
    if let Some((saved, frames)) = ctx.data(|data| data.get_temp::<(Picks, [Option<Mat>; 2])>(id))
        && saved == key
    {
        return frames;
    }
    let frames = [1, 2].map(|i| {
        let p = reference(app, d, i).ok()?;
        let origin = s.joint_origin_for_alignment(&p).ok()?;
        solidcraft_engine::doc::joints::resolve_for_align(&s.placed_document(), &s.model.state(), &origin, true).ok()
    });
    ctx.data_mut(|data| data.insert_temp(id, (key, frames)));
    frames
}

pub(crate) fn overlay(app: &SolveApp, painter: &egui::Painter, proj: &Proj, d: &Dialog) {
    let t = Tokens::get();
    let allowed = axes(d);
    let len = app.cam.half_height() * 0.16;
    let vec = |[x, y, z, _]: [f64; 4]| Vec3::new(x, y, z);
    for (side, m) in triads(app, d, painter.ctx()).into_iter().enumerate() {
        let Some(m) = m else { continue };
        let at = vec(m[3]);
        let Some(start) = proj.to_screen(at) else { continue };
        for (i, (label, color)) in [("U", t.axis_x), ("V", t.axis_y), ("W", t.axis_z)].into_iter().enumerate() {
            let Some(end) = proj.to_screen(at + vec(m[i]) * len) else { continue };
            let delta = end - start;
            if delta.length() < 3.0 {
                continue;
            }
            if side == 0 && !allowed[i] {
                painter.line_segment([start, end], egui::Stroke::new(1.5, color));
                painter.rect_filled(egui::Rect::from_center_size(end, egui::Vec2::splat(6.0)), 1.0, color);
            } else {
                painter.arrow(start, delta, egui::Stroke::new(4.0, t.icons.marker_halo));
                painter.arrow(start, delta, egui::Stroke::new(2.0, color));
            }
            if let Some(dir) = solidcraft_values::Vec2::new(delta.x.into(), delta.y.into()).unit_above(14.) {
                let center = end + egui::vec2(dir.x as f32, dir.y as f32) * 12.;
                painter.circle_filled(center, 9., t.panel);
                painter.circle_stroke(center, 9., egui::Stroke::new(1.5, color));
                painter.text(center, egui::Align2::CENTER_CENTER, label, egui::FontId::proportional(t.font_small), t.text);
            }
            if side == 0 && !allowed[i + 3] {
                painter.circle_stroke(start + delta * 0.55, 3.5, egui::Stroke::new(1.75, color));
            }
        }
        painter.circle_filled(start, 4., t.icons.marker_halo);
        painter.circle_stroke(start, 4., egui::Stroke::new(2., if side == 0 { t.accent } else { t.text }));
    }
}
