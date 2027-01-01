//! Align's optional oriented pair. The two extra picks only set U, so a complete
//! frame from a component or datum needs no more clicks than ordinary Align.
use super::{Dialog, Kind, Mat, Sel, SolveApp, Value, Vec3, json, sels};
use crate::dialogs_assembly as assembly;
use crate::selection::{AXES, CONSTRUCTION_POINTS, EDGES, JOINT_ORIGINS, OCCURRENCES, SKETCH_LINES, SelInput};
use crate::viewport::Proj;
use cad_geom::vec_geom::Vec2Geom as _;
use solidcraft_engine::doc::{IDENTITY, mat_mul};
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
    let oriented = AXES | CONSTRUCTION_POINTS | JOINT_ORIGINS | if components { OCCURRENCES } else { 0 };
    for i in d.inputs.iter_mut().skip(1).take(2) {
        let plain = i.accept & !(AXES | CONSTRUCTION_POINTS | JOINT_ORIGINS | OCCURRENCES);
        if on != i.is_frame() {
            let side = if on { SelInput::frame(i.label) } else { SelInput::new(i.label, plain, false) };
            *i = SelInput { items: std::mem::take(&mut i.items), from_face: std::mem::take(&mut i.from_face), ..side };
        }
        i.accept = if on { plain | oriented } else { plain };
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

impl Picks {
    /// Whether both have the same From on the same moved parts. The U edges may differ: they turn
    /// the frame on the part, not the part under it.
    fn same_part(&self, other: &Picks) -> bool {
        self.revision == other.revision && self.refs[0] == other.refs[0] && self.moved == other.moved && self.components == other.components
    }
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

/// The move the preview shows the From frame's part at, which its arrows go along with. `None`
/// where the part is shown moved but its move is not known: the arrows are left out then, rather
/// than drawn on nothing.
fn from_move(app: &SolveApp, d: &Dialog) -> Option<Mat> {
    let replaced = app.preview.effective_replaced();
    match sels(d, 1).first() {
        _ if replaced.is_empty() => Some(IDENTITY),
        Some(Sel::Face { body, .. } | Sel::Edge { body, .. } | Sel::Vertex { body, .. }) if replaced.contains(body) => {
            app.preview.align_body_at(body)
        }
        // A frame on no moved body (an origin, a joint origin) is what the parts move by.
        _ if app.preview.shown_align_picks().is_some_and(|shown| shown.same_part(&picks(app, d))) => app.preview.align_all_at(),
        _ => Some(IDENTITY),
    }
}

/// The From and To frames where they are drawn, and which of the two carries the marks of the
/// fixed directions: From, or To where From is left out.
pub(crate) fn shown_frames(app: &SolveApp, d: &Dialog, ctx: &egui::Context) -> ([Option<Mat>; 2], usize) {
    let [from, to] = triads(app, d, ctx);
    let moved = from.and_then(|from| Some(mat_mul(&from_move(app, d)?, &from)));
    let marked = usize::from(from.is_some() && moved.is_none());
    ([moved, to], marked)
}

/// Where the letter of an arrow that ends at `end` along `dir` goes: past the letters in `taken`
/// that are in its way, as after a turn, where arrows of different directions end together.
fn letter_place(end: egui::Pos2, dir: egui::Vec2, taken: &[egui::Rect]) -> egui::Rect {
    // The places are far enough apart that a letter covers no more than two of them, so of
    // two for each letter and one more, one is free.
    let place = |step: usize| egui::Rect::from_center_size(end + dir * (12. + 26. * step as f32), egui::Vec2::splat(18.));
    let last = 2 * taken.len();
    (0..last).map(place).find(|p| !taken.iter().any(|t| t.intersects(*p))).unwrap_or_else(|| place(last))
}

pub(crate) fn overlay(app: &SolveApp, painter: &egui::Painter, proj: &Proj, d: &Dialog) {
    let t = Tokens::get();
    let allowed = axes(d);
    let len = app.cam.half_height() * 0.16;
    let vec = |[x, y, z, _]: [f64; 4]| Vec3::new(x, y, z);
    let (frames, marked) = shown_frames(app, d, painter.ctx());
    // Whether frames `a` and `b` agree in their origins and the directions `ways`.
    let agree = |a: &Mat, b: &Mat, ways: &[usize]| {
        let mut m = *b;
        ways.iter().chain(&[3]).for_each(|&i| m[i] = a[i]);
        super::near_pose(&m, b)
    };
    let mut labels: Vec<egui::Rect> = Vec::new();
    for (side, m) in frames.into_iter().enumerate() {
        let Some(m) = m else { continue };
        // A To arrow on the From arrow of the same direction is drawn once, with From's marks.
        let from = frames[0].filter(|from| side == 1 && agree(from, &m, &[]));
        let at = vec(m[3]);
        let Some(start) = proj.to_screen(at) else { continue };
        for (i, (label, color)) in [("U", t.axis_x), ("V", t.axis_y), ("W", t.axis_z)].into_iter().enumerate() {
            if from.is_some_and(|from| agree(&from, &m, &[i])) {
                continue;
            }
            let Some(end) = proj.to_screen(at + vec(m[i]) * len) else { continue };
            let delta = end - start;
            if delta.length() < 3.0 {
                continue;
            }
            if side == marked && !allowed[i] {
                painter.line_segment([start, end], egui::Stroke::new(1.5, color));
                painter.rect_filled(egui::Rect::from_center_size(end, egui::Vec2::splat(6.0)), 1.0, color);
            } else {
                painter.arrow(start, delta, egui::Stroke::new(4.0, t.icons.marker_halo));
                painter.arrow(start, delta, egui::Stroke::new(2.0, color));
            }
            if let Some(dir) = cad_values::Vec2::new(delta.x.into(), delta.y.into()).unit_above(14.) {
                let dir = egui::vec2(dir.x as f32, dir.y as f32);
                let place = letter_place(end, dir, &labels);
                let center = place.center();
                labels.push(place);
                painter.circle_filled(center, 9., t.panel);
                painter.circle_stroke(center, 9., egui::Stroke::new(1.5, color));
                painter.text(center, egui::Align2::CENTER_CENTER, label, egui::FontId::proportional(t.font_small), t.text);
            }
            if side == marked && !allowed[i + 3] {
                painter.circle_stroke(start + delta * 0.55, 3.5, egui::Stroke::new(1.75, color));
            }
        }
        if from.is_some() {
            continue;
        }
        painter.circle_filled(start, 4., t.icons.marker_halo);
        painter.circle_stroke(start, 4., egui::Stroke::new(2., if side == 0 { t.accent } else { t.text }));
    }
}
