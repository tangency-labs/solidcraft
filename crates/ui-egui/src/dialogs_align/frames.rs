//! Align's optional oriented pair. The two extra picks only set U, so a complete
//! frame from a component or datum needs no more clicks than ordinary Align.
use super::{Dialog, Kind, Mat, Sel, SolveApp, Value, Vec3, json, sels};
use crate::dialogs_assembly as assembly;
use crate::selection::{AXES, EDGES, JOINT_ORIGINS, OCCURRENCES, SKETCH_LINES, SelInput};
use crate::viewport::Proj;
use cad_geom::vec_geom::Vec2Geom as _;
use solidcraft_theme::Tokens;

pub(crate) fn enabled(d: &Dialog) -> bool {
    d.extra.contains_key("match_axes")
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
    // The kinds only an oriented side takes. Bodies follow a frame on their own component, so
    // they take no component.
    let components = matches!(d.kind, Kind::Align { components: true, .. });
    let oriented = AXES | JOINT_ORIGINS | if components { OCCURRENCES } else { 0 };
    for i in d.inputs.iter_mut().skip(1).take(2) {
        let plain = i.accept & !(AXES | JOINT_ORIGINS | OCCURRENCES);
        if on != i.is_frame() {
            let side = if on { SelInput::frame(i.label) } else { SelInput::new(i.label, plain, false) };
            *i = SelInput { items: std::mem::take(&mut i.items), from_face: std::mem::take(&mut i.from_face), ..side };
        }
        i.accept = plain;
        if on {
            i.accept |= oriented;
            // The hint names components, which only the Components mode takes.
            i.tip = SelInput::frame(i.label).tip.filter(|_| components);
        }
    }
}

/// One side's frame, with the direction its own U pick gives it.
fn reference(app: &SolveApp, d: &Dialog, i: usize) -> Result<Value, String> {
    let s = &app.session;
    let input = d.inputs.get(i).ok_or(tr!("align.frame_pick"))?;
    let pick = input.items.first().ok_or(tr!("align.frame_pick"))?;
    let mut origin = crate::pick_frame::reference(app, input, pick)?;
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

pub(super) fn command(
    app: &SolveApp,
    d: &Dialog,
    mut p: Value,
    components: bool,
    moved: &[String],
    angle: &str,
) -> Result<(&'static str, Value), String> {
    let allowed = axes(d);
    if !allowed.contains(&true) {
        return Err(tr!("align.enable_axis").into());
    }
    for (i, key) in [(1, "from_frame"), (2, "to_frame")] {
        let fixed = reference(app, d, i)?;
        // Bodies follow a construction point, as they follow a sketch point.
        p[key] = match sels(d, i).first() {
            Some(pick @ Sel::ConstructionPoint { .. }) if !components && super::follows_point(&app.session, pick, moved) => {
                super::construct_ref(app, pick)?
            }
            _ => fixed,
        };
    }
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
            if let Some(dir) = cad_values::Vec2::new(delta.x.into(), delta.y.into()).unit_above(14.) {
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
