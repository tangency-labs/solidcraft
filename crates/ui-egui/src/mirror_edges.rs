//! The Mirror Plane choice beside a surface's continuity levels (#40202): an edge or a curve that
//! lies in a mirror plane, which Patch, Boundary Surface and Match Surface leave at a right angle,
//! so that the mirror image carries on with no visible line. Choosing it adds the Mirror Plane
//! input, where a plane is picked for straight edges; a curved edge lies in one plane, which the
//! command finds by itself.

use cad_values::Vec3;
use serde_json::{Value, json};
use solidcraft_engine::doc::{FaceAnchor, IDENTITY, Mat, MirrorSide, PlaneRef, apply_point, is_identity, map_plane_ref, mat_inverse};
use solidcraft_engine::geom::prelude::*;
use solidcraft_engine::kernel::Continuity;
use solidcraft_engine::{Sel, Session};

use crate::SolveApp;
use crate::dialogs::ModeDrafts;
use crate::dialogs::tool_body::{ToolBody, render};
use crate::selection::{PLANAR_FACES, PLANES, SelInput};
use crate::tool_form::Field;
use solidcraft_ui_intent::continuity::{self, Levels};

/// The choice's label, and the label of the input its planes are picked in.
pub(crate) const MIRROR_PLANE: &str = "Mirror Plane";

/// The plane a saved mirrored edge had, sent again while the picked planes are the ones the edit
/// opened with.
#[derive(Clone, Debug, PartialEq)]
pub enum SavedPlane {
    /// The one the edge lies in, found by the command.
    Found,
    /// One the command takes as it was saved: given by coordinates or formulas, which no pick
    /// stands for, or an origin plane, whose name is the feature's component's own.
    Kept(Value),
    Picked(Sel),
}

/// An edge (or a curve) in a mirror plane: with its plane as saved and the planes the edit opened
/// with, for one that was. A new one takes the picked plane it is nearest.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Side {
    saved: Option<(SavedPlane, Vec<Sel>)>,
}

/// A pick that lies in a mirror plane, kept on the pick as an edge's own continuity is.
#[derive(Clone, Debug, PartialEq)]
pub struct Mirrored {
    /// The input that holds the pick.
    pub input: usize,
    pub pick: Sel,
    /// The tangent strength as typed; empty: 1.
    pub strength: String,
    pub side: Side,
}

impl Mirrored {
    fn holds(&self, input: usize, sel: &Sel) -> bool {
        self.input == input
            && match (&self.pick, sel) {
                // an edge's number can change with the body; the point it was picked at stays
                (Sel::Edge { body: a, point: p, .. }, Sel::Edge { body: b, point: q, .. }) => a == b && p == q,
                (a, b) => a == b,
            }
    }
}

/// What makes the curve of `picks` a mirrored one: its first pick's that is.
pub(crate) fn of<'a>(mirrors: &'a [Mirrored], input: usize, picks: &[&Sel]) -> Option<&'a Mirrored> {
    picks.iter().find_map(|x| mirrors.iter().find(|m| m.holds(input, x)))
}

/// Make the curve of `picks` a mirrored one, on each of its picks, with this strength and side; or
/// with `None` no longer one.
pub(crate) fn set(mirrors: &mut Vec<Mirrored>, input: usize, picks: &[&Sel], to: Option<(String, Side)>) {
    mirrors.retain(|m| !picks.iter().any(|x| m.holds(input, x)));
    if let Some((strength, side)) = to {
        mirrors.extend(picks.iter().map(|x| Mirrored { input, pick: (*x).clone(), strength: strength.clone(), side: side.clone() }));
    }
}

/// Put what the curve of `picks` reads on each of its picks, so it stays mirrored when the pick it
/// was set on is taken out.
pub(crate) fn spread(mirrors: &mut Vec<Mirrored>, input: usize, picks: &[&Sel]) {
    if let Some(m) = of(mirrors, input, picks).cloned() {
        set(mirrors, input, picks, Some((m.strength, m.side)));
    }
}

/// Drop what is on no pick of `inputs` any more.
pub(crate) fn retain(mirrors: &mut Vec<Mirrored>, inputs: &[SelInput]) {
    mirrors.retain(|m| crate::selection::items(inputs, m.input).iter().any(|x| m.holds(m.input, x)));
}

/// The Mirror Plane input: one plane for most surfaces, several where edges lie in different ones.
fn input() -> SelInput {
    SelInput::new(MIRROR_PLANE, PLANES | PLANAR_FACES, true).tip("ui.mirror_plane_pick_tip")
}

/// Show the Mirror Plane input while an edge is mirrored (`on`), with the planes picked before.
pub(crate) fn sync_input(inputs: &mut Vec<SelInput>, active: &mut usize, drafts: &mut ModeDrafts, on: bool) {
    drafts.pick_as(inputs, active, MIRROR_PLANE, input, on);
}

/// Add the Mirror Plane input to an edited feature's, holding `planes`.
pub(crate) fn restore_input(inputs: &mut Vec<SelInput>, planes: Vec<Sel>) {
    let mut input = input();
    input.items = planes;
    inputs.push(input);
}

/// The planes picked for the mirrored edges.
fn picked(inputs: &[SelInput]) -> &[Sel] {
    inputs.iter().find(|i| i.label == MIRROR_PLANE).map_or(&[], |i| &i.items)
}

/// The hover text of a level choice whose last option is Mirror Plane.
pub(crate) fn help(levels: Levels, note: Option<&str>) -> String {
    format!("{}\n{}", crate::dialogs_surface::continuity_help(levels, note), tr!("ui.mirror_plane_continuity_tip"))
}

/// A Continuity row whose last option is Mirror Plane, chosen while `side` is some. A saved level
/// that `allowed` does not hold stays shown and kept, as in `dialogs_surface::continuity_row`.
pub(crate) fn row(host: &mut impl ToolBody, id: &str, value: &mut Continuity, side: &mut Option<Side>, allowed: &[Continuity], note: Option<&str>) {
    let levels = crate::dialogs_surface::levels(allowed);
    let help = help(levels, note);
    let mut orders: Vec<usize> = levels.iter().collect();
    if !levels.contains(value.order()) {
        orders.push(value.order());
        orders.sort_unstable();
    }
    let labels: Vec<&str> = orders.iter().map(|g| continuity::label(*g)).chain([MIRROR_PLANE]).collect();
    let level = orders.iter().position(|g| *g == value.order()).unwrap_or_default();
    let mut index = if side.is_some() { orders.len() } else { level };
    render(host, [Field::choice(id, "Continuity", &mut index, &labels).with_help(&help)]);
    match orders.get(index).copied().and_then(Continuity::from_order) {
        Some(chosen) => (*value, *side) = (chosen, None),
        None if side.is_none() => *side = Some(Side::default()),
        None => {}
    }
}

/// How far the points `along` a curve are from the plane `sel` stands for: the farthest of them.
fn off(s: &Session, sel: &Sel, along: &[Vec3]) -> f64 {
    let plane = match sel {
        Sel::Plane { name, feature } => crate::dialogs::plane_of_pick(s, name, *feature).map(|p| (p.origin, p.normal())),
        Sel::Face { body, index, .. } => crate::dialogs::planar_face(s, body, *index),
        _ => None,
    };
    let to = |v: Vec3| [v.x, v.y, v.z];
    let Some((o, n)) = plane else { return f64::INFINITY };
    along.iter().map(|at| cad_geom::affine::distance_along(to(o), to(n), to(*at)).abs()).fold(0.0, f64::max)
}

/// How far a curve may bend away between two of the points it is compared with planes at, mm.
const ALONG_SAG: f64 = 1e-2;

/// Points of the picked curves, on the curves themselves: an edge's from the body's exact curve,
/// never the lines the view draws.
fn along(s: &Session, picks: &[&Sel]) -> Vec<Vec3> {
    let st = crate::open_meshing::session_world(s);
    let mut points = Vec::new();
    for x in picks {
        match x {
            Sel::Edge { body, index, .. } => {
                let Some(b) = st.body(body).filter(|b| !b.body.is_mesh()) else { continue };
                let exact = solidcraft_engine::kernel::query::Query::of(&b.body).edge_points(*index, ALONG_SAG);
                points.extend(exact.into_iter().flatten().map(|(_, p)| p));
            }
            Sel::SketchCurve { .. } => points.extend(crate::boundary_curves::sketch_curve(s, x).into_iter().flatten()),
            _ => {}
        }
    }
    points
}

/// The plane pick `sel` as the command takes it, for a surface of component `own`.
fn sent(app: &SolveApp, own: u64, sel: &Sel) -> Result<Value, String> {
    match sel {
        Sel::Plane { name, feature } => {
            let shown = crate::dialogs::shown_origin_plane_for(app, name, own);
            Ok(shown.unwrap_or_else(|| json!(Sel::pick_key(name, *feature))))
        }
        face => crate::sketch_attachment_ui::face_plane(app, face).ok_or_else(|| "the mirror plane must be a plane or a planar face".into()),
    }
}

/// The mirror plane the command is given for the curve of `picks`: the picked one, of several the
/// one it lies nearest to all along. `None`: the command finds it from the curve, or asks for it.
fn plane(app: &SolveApp, own: u64, inputs: &[SelInput], picks: &[&Sel], side: &Side) -> Result<Option<Value>, String> {
    let s = &app.session;
    let planes = picked(inputs);
    if let Some((saved, opened)) = &side.saved
        && opened == planes
    {
        return match saved {
            SavedPlane::Found => Ok(None),
            SavedPlane::Kept(plane) => Ok(Some(plane.clone())),
            SavedPlane::Picked(sel) => sent(app, own, sel).map(Some),
        };
    }
    let nearest = match planes {
        [] | [_] => None,
        _ => {
            let along = along(s, picks);
            let near = |sel: &Sel| off(s, sel, &along);
            planes.iter().filter(|_| !along.is_empty()).min_by(|a, b| near(a).total_cmp(&near(b)))
        }
    };
    nearest.or(planes.first()).map(|sel| sent(app, own, sel)).transpose()
}

/// Put what the command is told of the mirrored curve of `picks` into `v`: the word under `key`,
/// and its plane. `own`: the component the surface is made in.
pub(crate) fn send(app: &SolveApp, own: u64, inputs: &[SelInput], picks: &[&Sel], side: &Side, key: &str, v: &mut Value) -> Result<(), String> {
    v[key] = json!("mirror");
    if let Some(plane) = plane(app, own, inputs, picks, side)? {
        v["plane"] = plane;
    }
    Ok(())
}

/// The face a saved mirror plane follows, found on its body as it is now; at the saved point where
/// that is still on it.
fn followed_face(s: &Session, anchor: &FaceAnchor, saved: Vec3) -> Option<Sel> {
    let (doc, st) = (s.placed_document(), s.model.state());
    let body = doc.anchored_body(&st, &anchor.target)?;
    let (faces, _) = doc.anchored_face_indices(&st, body, &anchor.target).ok()?;
    let world = doc.world_body_name(&st, &body.name, anchor.component, &anchor.path);
    let placed = doc.body_frames(&st).into_iter().find(|(name, ..)| *name == world).map_or(IDENTITY, |(.., m)| m);
    let on_body = apply_point(&mat_inverse(&placed)?, saved);
    let reach = solidcraft_engine::doc::appearance::pick_tolerance(body);
    if let Some(index) = body.body.face_at(on_body, reach).filter(|index| faces.contains(index)) {
        return Some(Sel::Face { body: world, index, point: saved });
    }
    let index = *faces.first()?;
    let point = apply_point(&placed, body.body.point_inside_face(index).ok()?);
    Some(Sel::Face { body: world, index, point })
}

/// A saved mirror side as the dialog shows it (Edit Feature), its picked plane added to `planes`
/// ([`opened`] ends it). `component` is the feature's, and `frame` takes its plane to where it is
/// shown. `None`: no pick stands for its plane, so the dialog can't edit it.
pub(crate) fn restored(s: &Session, saved: &MirrorSide, (component, frame): (u64, &Mat), planes: &mut Vec<Sel>) -> Option<Side> {
    let (plane, shown) = match &saved.plane {
        None => (SavedPlane::Found, None),
        Some(PlaneRef::Custom { plane }) => (SavedPlane::Kept(crate::dialogs::fixed_plane_value(frame, plane)), None),
        // Its formulas go back as they are written, taken with the plane where the part is moved.
        Some(formulas @ PlaneRef::Placed { .. }) => {
            let mut placed = formulas.clone();
            if !is_identity(frame) {
                map_plane_ref(frame, &mut placed);
            }
            let PlaneRef::Placed { origin, x_dir, y_dir } = &placed else { return None };
            let dir = |v: &Vec3| json!([v.x, v.y, v.z]);
            // A coordinate saved as a number is mm, whatever unit the design shows.
            let coordinate = |e: &str| e.trim().parse::<f64>().map_or_else(|_| json!(e), |mm| json!(mm));
            let origin: Vec<Value> = origin.iter().map(|e| coordinate(e.as_str())).collect();
            (SavedPlane::Kept(json!({"origin": origin, "x_dir": dir(x_dir), "y_dir": dir(y_dir)})), None)
        }
        Some(PlaneRef::Origin { name }) => (SavedPlane::Kept(json!(name)), Some(crate::dialogs::own_origin_plane(s, component, name))),
        Some(PlaneRef::Datum { datum }) => picked_plane(Sel::Plane { name: datum.key(), feature: None }),
        Some(PlaneRef::Face { anchor: Some(anchor), at, .. }) => picked_plane(followed_face(s, anchor, apply_point(frame, *at))?),
        Some(plane) => picked_plane(crate::dialogs::plane_sel(s, plane).filter(|x| matches!(x, Sel::Plane { .. } | Sel::Face { .. }))?),
    };
    if let Some(sel) = shown
        && !planes.contains(&sel)
    {
        planes.push(sel);
    }
    Some(Side { saved: Some((plane, Vec::new())) })
}

fn picked_plane(sel: Sel) -> (SavedPlane, Option<Sel>) {
    (SavedPlane::Picked(sel.clone()), Some(sel))
}

/// Tell the restored `side` the planes the edit opened with.
pub(crate) fn opened(side: &mut Side, planes: &[Sel]) {
    if let Some((_, at)) = &mut side.saved {
        *at = planes.to_vec();
    }
}
