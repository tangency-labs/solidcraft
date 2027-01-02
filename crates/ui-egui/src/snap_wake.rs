//! Snap points (#5912): while a point input that takes them is active (Move's From and To,
//! Measure), hovering an edge, a face or a sketch curve wakes the points it offers (`solidcraft_engine::snap`):
//! a hole's centre, an edge's middle and ends, a face's centre. Woken points are drawn as small
//! glyphs and picked like vertices from further away, so a centre in empty space can be clicked.
//! Sketch tools that place points take them too (#11229): a 2D tool's point lands on the
//! sketch plane where the snap point projects to, a 3D sketch tool's on the point itself.
//! On by default; `snap_points` turns hover snapping off. Hover snaps stay awake across empty
//! space and faces, and sleep when another edge or curve is hovered (a face only replaces a
//! face's points), or when the input stops taking them. An explicit face-pivot pick instead
//! shows just the selected face's points from the start, independent of hover and that preference.

use cad_values::Vec3;
use egui::{Painter, Pos2, Stroke};
use solidcraft_engine::Sel;
use solidcraft_engine::geom::prelude::*;
use solidcraft_engine::snap::{JointSlot, SnapKind, SnapPoint};

use crate::dialogs::{Dialog, Kind};
use crate::viewport::{Hit, Proj};
use crate::{SolveApp, tr};
use solidcraft_theme::Tokens;

/// How far from the pointer a woken point is picked (screen points): twice a vertex's reach.
pub const REACH: f32 = 16.0;
/// Within this of the pointer a woken point wins over the edge or curve it lies on.
pub const ON: f32 = 4.0;

/// The woken points and the item that woke them.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Woken {
    pub item: Option<Sel>,
    /// A face of the rim's own body crossed on the way to its centre: its points are woken too.
    pub face: Option<Sel>,
    pub points: Vec<SnapPoint>,
    /// The last item hovered that offered nothing the woken points lack: it is not asked again
    /// while it stays under the pointer.
    pub kept_over: Option<Sel>,
    /// The woken holes' centres, each with a point on its rim, where the design keeps them: inside
    /// a hole's circle the pointer is on its way to the centre, whatever shows through the hole
    /// (#11476).
    pub rims: Vec<(Vec3, Vec3)>,
    /// Keep the slot's face with its middle so a hover never rereads the body's holes.
    pub slots: Vec<JointSlot>,
    /// The design's revision the points were found in: an edit, undo or redo sleeps them.
    pub revision: u64,
    /// Whether this offer included placement-only points. No offer yet in a fresh cache.
    pub(crate) placement: Option<bool>,
}

impl Woken {
    /// Whether `sel` is the item, or the crossed face, whose points are awake.
    pub fn has(&self, sel: &Sel) -> bool {
        [&self.item, &self.face].into_iter().flatten().any(|w| same_item(w, sel))
    }

    /// Only the body that offered a slot middle can supply the joint's normal.
    pub(crate) fn slot(&self, sel: &Sel) -> Option<&JointSlot> {
        let Sel::Vertex { body, point } = sel else { return None };
        self.slots.iter().find(|slot| &slot.point.body == body && &slot.point.at == point)
    }

    /// Only this item's handles, without any contributed by a second face.
    fn only_item(&self, item: &Sel, revision: u64) -> bool {
        self.revision == revision && self.face.is_none() && self.item.as_ref().is_some_and(|w| same_item(w, item))
    }
}

/// Whether snap points are on and the active dialog input or sketch tool takes them.
pub fn wanted(app: &SolveApp) -> bool {
    pivot_face(app).is_some() || (app.preferences.snap_points && (input_takes(app) || sketch_drawing(app)))
}

/// The only source of point handles while picking an explicit Transform Face pivot.
pub(crate) fn pivot_face(app: &SolveApp) -> Option<&Sel> {
    app.dialog.as_ref().and_then(crate::dialogs::transform_face::pivot_face)
}

/// Validate a committed pick, including one sent directly to the dialog before its first frame.
pub(crate) fn is_face_snap(s: &solidcraft_engine::Session, face: &Sel, pick: &Sel) -> bool {
    matches!((face, pick), (Sel::Face { body, .. }, Sel::Vertex { body: owner, point })
        if body == owner && solidcraft_engine::snap::snap_points(s, face).iter().any(|p| p.at == *point))
}

/// Whether the active dialog input takes snap points (Move, Align, Measure, joints, a section's
/// plane while that is the active field).
/// Not a joint origin's while the selection filter leaves Vertices out: its points could not be
/// picked (#18255).
fn input_takes(app: &SolveApp) -> bool {
    app.dialog.as_ref().is_some_and(|d| takes(app, d))
}

fn takes(app: &SolveApp, d: &Dialog) -> bool {
    if !crate::dialogs::section::offers_picks(d) {
        return false;
    }
    let joint = crate::dialogs_assembly::takes_snaps(d);
    d.active_input().is_some_and(|i| i.accept & crate::selection::SNAP_POINTS != 0) && !(joint && app.ui.pick_off.iter().any(|x| x == "vertices"))
}

/// Only direct point picks can use a cylinder-axis midpoint. A construction, for
/// example, needs a reference that can be resolved again when dimensions change.
fn placement(d: &Dialog) -> bool {
    matches!(d.kind, Kind::Move { .. } | Kind::Measure { .. } | Kind::Align { .. }) || crate::dialogs_assembly::takes_snaps(d)
}

fn accepts(choice: usize, kind: SnapKind) -> bool {
    match choice {
        1 => matches!(kind, SnapKind::Centre | SnapKind::FaceCentre),
        2 => matches!(kind, SnapKind::Middle | SnapKind::AxisMiddle),
        3 => matches!(kind, SnapKind::End | SnapKind::Vertex),
        _ => true,
    }
}

/// Keep the filter with the tool, shared by its successive picks. It controls the
/// offered markers only. A face, edge or vertex can still be picked directly.
pub(crate) fn rows(app: &SolveApp, d: &mut Dialog, host: &mut impl crate::dialogs::tool_body::ToolBody) {
    use crate::tool_form::Field;
    use crate::tool_modifiers::{ModAction, Scope};
    if !app.preferences.snap_points || !placement(d) || !takes(app, d) {
        return;
    }
    let options = [tr!("pick_snap.all"), tr!("pick_snap.centers"), tr!("pick_snap.middles"), tr!("pick_snap.ends")];
    host.show([Field::choice("point_snaps", tr!("pick_snap.filter"), &mut d.point_snap_filter, &options)]);
    let Some(chord) = Scope::PointPick.bindings().iter().find(|b| b.action == ModAction::KeepSnapPoints).and_then(|b| b.defaults.first()) else {
        return;
    };
    let key = chord.shown_label();
    let label = tr!("pick_snap.through", key = &key);
    host.show([Field::toggle("move_pick_through", &label, &mut d.point_pick_through)]);
    if visible_markers(app, Some(d)).next().is_some() {
        let hint = if app.viewport.holding_points { tr!("pick_snap.held").to_string() } else { tr!("pick_snap.hold", key = &key) };
        host.show([Field::hint("point_snap_help", &hint)]);
    }
}

/// Keeping the markers visible is independent of picking through a body.
pub(crate) fn holding(app: &SolveApp, keep: bool) -> bool {
    keep && app.preferences.snap_points
        && app.viewport.woken.revision == app.session.revision
        && app.dialog.as_ref().is_some_and(|d| placement(d) && takes(app, d) && visible_markers(app, Some(d)).next().is_some())
}

/// Holding keeps the markers. Only an explicit choice lets them win through a body (#26147).
pub(crate) fn pick_through(app: &SolveApp) -> bool {
    app.viewport.holding_points && app.dialog.as_ref().is_some_and(|d| d.point_pick_through)
}

/// Even with pick-through enabled, Shift-click on a visible face centre selects the body.
pub(crate) fn held_through(app: &SolveApp, hit: &Hit, hits: &[Hit], ray: Vec3) -> bool {
    let Hit::Vertex { body, point } = hit else { return false };
    if !pick_through(app) {
        return false;
    }
    let in_front = hits.iter().find_map(|h| match h {
        Hit::Face { body, index, point } => Some((body, index, point)),
        _ => None,
    });
    let crossed = in_front.is_some_and(|(front, face, surface)| {
        if front != body {
            return true;
        }
        match &app.viewport.woken.item {
            Some(Sel::Face { index, .. }) => index != face,
            // A rim can offer its centre through the wall of its own body. Use the
            // same depth tolerance as picking so a centre on the near cap stays visible.
            Some(Sel::Edge { .. }) => {
                let depth = cad_geom::vector::distance_along((*point).into(), (*surface).into(), ray.into());
                crate::open_meshing::session_world(&app.session).body(body).is_some_and(|b| depth > crate::viewport::pick_slack(b.body.size()))
            }
            _ => false,
        }
    });
    shown(app).iter().any(|(at, p)| at == point && &p.body == body && (crossed || p.kind == SnapKind::AxisMiddle))
}

/// Whether the active dialog input is a field for one point of the model (`SelInput::point`)
/// whose command keeps the point picked. Cell Grid and Living Hinge save only where it is, so
/// the middle of an edge is not offered there: it would not follow the edge.
fn keeps_point(app: &SolveApp) -> bool {
    app.dialog.as_ref().is_some_and(|d| {
        matches!(d.kind, Kind::OffsetPlane { .. } | Kind::AnglePlane { .. })
            && d.active_input().is_some_and(|i| i.purpose == crate::selection::Purpose::Point)
    })
}

/// Whether a sketch tool that places points is active (2D or 3D).
fn sketch_drawing(app: &SolveApp) -> bool {
    app.session.active_sketch.is_some() && app.tool.as_ref().is_some_and(|t| crate::sketch_tools::places_points(t) || crate::sketch3d::drawing(app))
}

/// Whether woken points may be picked or drawn: as [`wanted`], or in a sketch whose tool a click
/// has taken out of the app while it runs (the woken points are the last hover's; `update`
/// puts them to sleep once nothing takes them).
fn usable(app: &SolveApp) -> bool {
    wanted(app) || (app.preferences.snap_points && app.tool.is_none() && app.session.active_sketch.is_some())
}

/// The item a hit wakes points of: an edge or a face of a body, or a sketch curve (a line's
/// middle, a circle's centre). Not a curve of the sketch being edited: its tools snap to its own
/// points and middles already.
fn item_of(app: &SolveApp, h: &Hit) -> Option<Sel> {
    match h {
        Hit::SketchCurve { sketch, .. } if app.tool.is_some() && app.session.active_sketch == Some(*sketch) => None,
        Hit::Edge { body, index, mid, .. } => Some(Sel::Edge { body: body.clone(), index: *index, point: *mid }),
        Hit::Face { body, index, point } => Some(Sel::Face { body: body.clone(), index: *index, point: *point }),
        Hit::SketchCurve { sketch, id, .. } => Some(Sel::ExternalSketchCurve { sketch: *sketch, id: id.clone() }),
        _ => None,
    }
}

/// Whether two picks are the same edge or face (wherever on it).
fn same_item(a: &Sel, b: &Sel) -> bool {
    match (a, b) {
        (Sel::Edge { body: x, index: i, .. }, Sel::Edge { body: y, index: j, .. })
        | (Sel::Face { body: x, index: i, .. }, Sel::Face { body: y, index: j, .. }) => x == y && i == j,
        (Sel::ExternalSketchCurve { sketch: s, id: i }, Sel::ExternalSketchCurve { sketch: t, id: j }) => s == t && i == j,
        _ => false,
    }
}

/// After the hover was found this frame: a newly hovered edge or curve wakes its points (and the
/// earlier ones sleep); a face does too unless an edge's or curve's points are awake, so the
/// pointer can cross the faces between a rim and its centre. Anything else keeps them. All sleep
/// when the input doesn't take them. So that the pointer can travel to a point it was shown:
/// - nothing changes them while `keep` is held in a dialog's point input (the Keep Snap Points
///   binding, Shift by default; in a sketch, Shift targets a midpoint instead), or while the
///   pointer is within reach of one of them (`near`: within [`REACH`] of a point, or inside a
///   woken rim's or a woken face's hole's circle on its way to the centre);
/// - an item that offers nothing the woken points lack keeps them (a hole's rim after its wall, a
///   woken face's own edge on the way to its corners).
///
/// A vertex of another body puts them to sleep.
///
/// A sketch curve under the pointer wakes its points even where the input doesn't take the
/// curve itself (Move's points), so it is looked for among all the hits (`hits`), not only the
/// hover. So does an edge in a field that keeps one point of the model ([`keeps_point`]) and takes
/// no edges: the hover never holds a straight one there, and its middle could not be picked
/// (#39319).
///
/// In a joint origin input snap points belong to a face (#11476): an edge, or a body vertex that
/// isn't a woken point, stands for the flat face beside it ([`face_context`]; `hits` again),
/// whose normal a pick there takes and which is lit ([`lit_face`]).
pub fn update(app: &mut SolveApp, hits: &[Hit], keep: bool, near: Option<(&Proj, Pos2)>) {
    if app.dialog.is_none() {
        app.viewport.snapped.clear();
    }
    if !wanted(app) {
        app.viewport.woken = Woken::default();
        return;
    }
    // A tool switch can change what the same face offers without a model edit.
    let placement = app.dialog.as_ref().is_some_and(placement);
    if app.viewport.woken.revision != app.session.revision || app.viewport.woken.placement.is_some_and(|before| before != placement) {
        app.viewport.woken = Woken { revision: app.session.revision, ..Woken::default() };
    }
    app.viewport.woken.placement = Some(placement);
    if let Some(face) = pivot_face(app) {
        if app.viewport.woken.only_item(face, app.session.revision) {
            return;
        }
        app.viewport.woken = Woken {
            points: solidcraft_engine::snap::snap_points(&app.session, face),
            item: Some(face.clone()),
            placement: Some(placement),
            revision: app.session.revision,
            ..Woken::default()
        };
        return;
    }
    // A filter can hide every marker on a face. Keep searching in that case:
    // locking an empty set would make the next face's markers unreachable.
    if keep && app.viewport.woken.item.is_some() && app.dialog.as_ref().is_some_and(|d| if placement { holding(app, keep) } else { takes(app, d) }) {
        return;
    }
    if let Some(Hit::Vertex { body, .. }) = app.viewport.hover.as_ref()
        && app.viewport.woken.points.first().is_some_and(|p| !p.body.is_empty() && p.body != *body)
    {
        app.viewport.woken = Woken { revision: app.session.revision, ..Woken::default() };
        return;
    }
    let joint = joint_input(app);
    let is_woken = |p: Vec3| app.viewport.woken.points.iter().any(|w| w.at.dist(p) <= 1e-6 * (1.0 + p.len()));
    let hovered = match app.viewport.hover.as_ref() {
        Some(h @ Hit::Edge { .. }) if joint => face_context(app, h, hits, near).or_else(|| item_of(app, h)),
        Some(h @ Hit::Vertex { point, .. }) if joint && !is_woken(*point) => face_context(app, h, hits, near),
        Some(h) => item_of(app, h),
        // A section's pivot takes points only, so the edge or face under the pointer is no hover,
        // but still shows its points (#44065).
        None if app.dialog.as_ref().is_some_and(crate::dialogs::section::picks_pivot) => hits.iter().find_map(|h| item_of(app, h)),
        None => None,
    };
    let edges = keeps_point(app);
    let under = hits
        .iter()
        .find_map(|h| item_of(app, h))
        .filter(|i| matches!(i, Sel::ExternalSketchCurve { .. }) || (edges && matches!(i, Sel::Edge { .. })));
    let Some(item) = under.or(hovered) else { return };
    if app.viewport.woken.has(&item) || app.viewport.woken.kept_over.as_ref().is_some_and(|k| same_item(k, &item)) {
        return;
    }
    // On the way to a woken point (within reach of one), nothing else takes over: not a rim seen
    // through a hole at its centre, nor the next face at a corner they share.
    if near.is_some_and(|(proj, pos)| in_reach(app, proj, pos)) {
        return;
    }
    // Crossing a face of the rim's own body on the way to its centre keeps the rim's points and
    // adds the face's; a face of another body sleeps them and wakes its own.
    let offered_item = offered(app, &item);
    if let Sel::Face { body: face_body, .. } = &item
        && let Some(rim) = app.viewport.woken.item.clone().filter(|w| matches!(w, Sel::Edge { body, .. } if body == face_body))
    {
        // The rim's own points, without any an earlier crossed face added; then this face's.
        let rim_points = offered(app, &rim);
        let w = &mut app.viewport.woken;
        w.points = rim_points.points;
        // Only the face's own points are remembered as the face's: a point the rim already
        // shows there stays the rim's, as it is drawn and picked.
        let mut added = Vec::new();
        for p in offered_item.points {
            let tol = 1e-6 * (1.0 + p.at.x.abs().max(p.at.y.abs()).max(p.at.z.abs()));
            if !w.points.iter().any(|q| (q.at.x - p.at.x).abs() <= tol && (q.at.y - p.at.y).abs() <= tol && (q.at.z - p.at.z).abs() <= tol) {
                added.push(p);
            }
        }
        w.points.extend(added.iter().cloned());
        w.rims = rim_points.rims.into_iter().chain(offered_item.rims).collect();
        w.slots = offered_item.slots.into_iter().filter(|slot| added.iter().any(|p| p.at == slot.point.at)).collect();
        w.face = Some(item.clone());
        remember(app, &item, &added);
        return;
    }
    // An item that offers nothing the woken points lack (a hole's rim after its wall, a woken
    // face's own edge) keeps them; it is remembered, so it is not asked again while it stays
    // under the pointer.
    // Coincident copies can offer identical points. A slot still belongs to the hovered copy.
    let slot = !offered_item.slots.is_empty() || !app.viewport.woken.slots.is_empty();
    let within = |a: &[SnapPoint], b: &[SnapPoint]| {
        a.iter().all(|x| b.iter().any(|y| (!slot || x.body == y.body) && y.at.dist(x.at) <= 1e-6 * (1.0 + x.at.len())))
    };
    if !app.viewport.woken.points.is_empty() && within(&offered_item.points, &app.viewport.woken.points) {
        app.viewport.woken.kept_over = Some(item);
        return;
    }
    remember(app, &item, &offered_item.points);
    app.viewport.woken = offered_item;
}

/// The points an item offers, found where the design keeps it ([`in_model`]), and the holes'
/// centres among them, each with a point on its rim (#11476).
fn offered(app: &SolveApp, item: &Sel) -> Woken {
    use crate::dialogs_assembly::Asm;
    let model = in_model(app, item);
    let placement = app.dialog.as_ref().is_some_and(placement);
    let from = if placement {
        solidcraft_engine::snap::placement_points_from(&app.session, &model)
    } else {
        solidcraft_engine::snap::snap_points_from(&app.session, &model)
    };
    let mut w = Woken { item: Some(item.clone()), revision: app.session.revision, placement: Some(placement), ..Default::default() };
    if joint_input(app) && matches!(app.dialog.as_ref().map(|d| &d.kind), Some(Kind::Assembly(Asm::Joint(_) | Asm::JointOrigin { .. }))) {
        w.slots = solidcraft_engine::snap::joint_slot_points(&app.session, &model, &from);
    }
    w.rims = from.iter().filter(|(p, _)| p.kind == SnapKind::Centre).filter_map(|(p, source)| source.edge.map(|e| (p.at, e))).collect();
    w.points = from.into_iter().map(|(p, _)| p).chain(w.slots.iter().map(|slot| slot.point.clone())).collect();
    w
}

/// Whether the active input takes joint origins (Joint, Joint Origin, Motion Trace).
fn joint_input(app: &SolveApp) -> bool {
    app.dialog.as_ref().and_then(|d| d.active_input()).is_some_and(|i| i.accept == crate::dialogs_assembly::SNAPS)
}

/// The face an edge or a body vertex under the pointer stands for in a joint origin input: of the
/// flat faces beside the edge (or around the vertex), the one under the pointer, else the one
/// facing the view most. `None` when no flat face is beside it (an edge between curved faces
/// keeps its own points).
fn face_context(app: &SolveApp, hover: &Hit, hits: &[Hit], near: Option<(&Proj, Pos2)>) -> Option<Sel> {
    let (body, at) = match hover {
        Hit::Edge { body, mid, .. } => (body, *mid),
        Hit::Vertex { body, point } => (body, *point),
        _ => return None,
    };
    let st = crate::open_meshing::session_world(&app.session);
    let b = st.body(body)?;
    let m = b.mesh();
    let beside: Vec<u32> = match hover {
        Hit::Edge { index, .. } => m.edge_faces.get(*index)?.clone(),
        _ => {
            // The faces of the edges that end at the vertex.
            let tol = 1e-6 * (1.0 + at.len());
            let ends_here = |e: &Vec<Vec3>| [e.first(), e.last()].into_iter().flatten().any(|p| p.dist(at) <= tol);
            let mut fs: Vec<u32> = m
                .edges
                .iter()
                .enumerate()
                .filter(|(_, e)| ends_here(e))
                .flat_map(|(i, _)| m.edge_faces.get(i).cloned().unwrap_or_default())
                .collect();
            fs.sort_unstable();
            fs.dedup();
            fs
        }
    };
    let flat = |f: u32| b.body.planar_face(f as usize).and_then(|p| p.normal().normalized());
    let under = hits.iter().find_map(|h| match h {
        Hit::Face { body: hb, index, point } if hb == body && beside.contains(&(*index as u32)) && flat(*index as u32).is_some() => {
            Some((*index, *point))
        }
        _ => None,
    });
    let (index, point) = match under {
        Some(x) => x,
        None => {
            let back = near.map(|(proj, _)| proj.cam.back())?;
            let (f, _) = beside.iter().filter_map(|&f| flat(f).map(|n| (f, n.dot(back)))).max_by(|x, y| x.1.total_cmp(&y.1))?;
            // A point inside the face: the middle of its triangle nearest the edge or vertex.
            let inside = m
                .triangles
                .iter()
                .zip(&m.tri_face)
                .filter(|(_, tf)| **tf == f)
                .filter_map(|(t, _)| m.tri(t))
                .map(|[a, b, c]| (a + b + c) / 3.0)
                .min_by(|x, y| x.dist(at).total_cmp(&y.dist(at)))?;
            (f as usize, inside)
        }
    };
    Some(Sel::Face { body: body.clone(), index, point })
}

/// The face to light in a joint origin input while the pointer is on one of its woken points or
/// edges: the face a pick there lies on, and whose normal it takes (#11476). A face under the
/// pointer lights itself.
pub(crate) fn lit_face(app: &SolveApp) -> Option<Hit> {
    let Some(Sel::Face { body, index, point }) = app.viewport.woken.item.as_ref().filter(|_| wanted(app) && joint_input(app)) else {
        return None;
    };
    match app.viewport.hover.as_ref()? {
        Hit::Vertex { .. } | Hit::Edge { .. } => Some(Hit::Face { body: body.clone(), index: *index, point: *point }),
        _ => None,
    }
}

/// Whether the pointer is still where the woken points lead it: within reach of one of them, or
/// inside the circle a woken rim, or a hole of a woken face, spans about its centre on screen (a
/// hole's opening), the points where they show (see [`shown`]).
fn in_reach(app: &SolveApp, proj: &Proj, pos: Pos2) -> bool {
    let shown = shown(app);
    if shown.iter().filter_map(|(at, _)| proj.to_screen(*at)).any(|p| p.distance(pos) <= reach(app)) {
        return true;
    }
    let inside = |c: Vec3, rim: Vec3| match (proj.to_screen(c), proj.to_screen(rim)) {
        (Some(c), Some(e)) => pos.distance(c) <= c.distance(e) + ON,
        _ => false,
    };
    let Some((at, _)) = shown.iter().find(|(_, p)| p.kind == SnapKind::Centre) else { return false };
    let cut = own_cut(app);
    if shown_rims(app).into_iter().any(|(c, rim)| crate::view_pick::section_keeps(&cut, c) && inside(c, rim)) {
        return true;
    }
    let centre = proj.to_screen(*at);
    let on_edge = match &app.viewport.woken.item {
        Some(Sel::Edge { point, .. }) => proj.to_screen(*point),
        _ => None,
    };
    match (centre, on_edge) {
        (Some(c), Some(e)) => pos.distance(c) <= c.distance(e) + ON,
        _ => false,
    }
}

/// A hovered item taken back to where the design keeps it: on a body a Move dialog moves, the
/// item is picked where the move so far draws the body (see [`shown`]), and its points are
/// found on the design.
fn in_model(app: &SolveApp, item: &Sel) -> Sel {
    let Some((bodies, back)) = crate::dialogs_move::chained(app).and_then(|(b, m)| Some((b, solidcraft_engine::doc::mat_inverse(&m)?))) else {
        return item.clone();
    };
    let undo = |p: &Vec3| solidcraft_engine::doc::apply_point(&back, *p);
    match item {
        Sel::Edge { body, index, point } if bodies.contains(body) => Sel::Edge { body: body.clone(), index: *index, point: undo(point) },
        Sel::Face { body, index, point } if bodies.contains(body) => Sel::Face { body: body.clone(), index: *index, point: undo(point) },
        other => other.clone(),
    }
}

/// What an open Section Analysis cuts away: it offers no point there (#44065). Empty for every
/// other dialog and tool, and while nothing is awake.
fn own_cut(app: &SolveApp) -> Vec<solidcraft_engine::SectionPlane> {
    let section = app.dialog.as_ref().is_some_and(|d| matches!(d.kind, crate::dialogs::Kind::Section { .. }));
    if section && !app.viewport.woken.points.is_empty() { crate::viewport::section_planes(app) } else { Vec::new() }
}

/// The woken points where they show: a point of a body a Move dialog moves is where the move
/// so far draws that body, not where the design keeps it.
pub fn shown(app: &SolveApp) -> Vec<(Vec3, &SnapPoint)> {
    // A control-channel pick between frames must not see the previous input's handles.
    if pivot_face(app).is_some_and(|face| !app.viewport.woken.only_item(face, app.session.revision)) {
        return Vec::new();
    }
    let moved = crate::dialogs_move::chained(app);
    let at = |p: &SnapPoint| match &moved {
        Some((bodies, m)) if bodies.contains(&p.body) => solidcraft_engine::doc::apply_point(m, p.at),
        _ => p.at,
    };
    let cut = own_cut(app);
    visible_markers(app, app.dialog.as_ref().filter(|d| placement(d)))
        .map(|p| (at(p), p))
        .filter(|(at, _)| crate::view_pick::section_keeps(&cut, *at))
        .collect()
}

/// Match the marker where hit testing put it, before undoing any Move steps.
/// Its stored point is in the design. Inverting the move on the hit instead
/// can lose the exact identity of an axis midpoint.
pub(crate) fn move_marker_source(app: &SolveApp, sel: &Sel) -> Option<(SnapKind, solidcraft_engine::snap::SnapSource)> {
    let Sel::Vertex { body, point } = sel else { return None };
    let (_, marker) = shown(app).into_iter().find(|(at, p)| at == point && &p.body == body)?;
    let woken = &app.viewport.woken;
    let item = match marker.kind {
        SnapKind::AxisMiddle => woken.face.as_ref().or(woken.item.as_ref()),
        SnapKind::End | SnapKind::Middle | SnapKind::Centre => woken.item.as_ref(),
        _ => None,
    }?;
    if !matches!(item, Sel::Face { body: owner, .. } if owner == body) {
        return None;
    }
    solidcraft_engine::snap::placement_points_from(&app.session, &in_model(app, item))
        .into_iter()
        .find(|(p, source)| p.kind == marker.kind && p.at == marker.at && p.body == marker.body && source.normal.is_some())
        .map(|(p, source)| (p.kind, source))
}

/// The hint, the drawing and hit testing must agree when a filter changes or an
/// item is hidden since it woke. The tool body draws with its dialog apart from app.
fn visible_markers<'a>(app: &'a SolveApp, dialog: Option<&Dialog>) -> impl Iterator<Item = &'a SnapPoint> {
    let hidden = matches!(&app.viewport.woken.item, Some(Sel::ExternalSketchCurve { sketch, .. }) if !crate::browser::sketch_visible(app, *sketch));
    let choice = dialog.map_or(0, |d| d.point_snap_filter);
    let show_axis = dialog.is_some();
    app.viewport
        .woken
        .points
        .iter()
        .filter(move |p| !hidden && (p.kind != SnapKind::AxisMiddle || show_axis) && accepts(choice, p.kind))
        .filter(move |p| p.body.is_empty() || app.body_drawn(&p.body))
}

/// The woken holes' rims (centre, point on the rim) where they show, as [`shown`] places the
/// points: on the body a Move dialog moves, where the move so far draws it.
fn shown_rims(app: &SolveApp) -> Vec<(Vec3, Vec3)> {
    let w = &app.viewport.woken;
    let body = match &w.item {
        Some(Sel::Edge { body, .. } | Sel::Face { body, .. }) => body.as_str(),
        _ => "",
    };
    match crate::dialogs_move::chained(app) {
        Some((bodies, m)) if bodies.iter().any(|b| b == body) => {
            let at = |p: Vec3| solidcraft_engine::doc::apply_point(&m, p);
            w.rims.iter().map(|(c, e)| (at(*c), at(*e))).collect()
        }
        _ => w.rims.clone(),
    }
}

/// How near the pointer must be to a woken point: [`REACH`] at the usual selection distance, and in proportion to the
/// one that is set (#42042). The points a pivot face shows are handles to click, not things to pick out of others:
/// they keep [`REACH`].
fn reach(app: &SolveApp) -> f32 {
    if pivot_face(app).is_some() { REACH } else { REACH * crate::viewport::pick_scale(app) }
}

/// How many woken points a dialog remembers besides the picked ones (the oldest are forgotten
/// first).
const REMEMBERED: usize = 256;

/// Remember points woken by `item`, for [`snapped`]. A point the dialog holds as a pick stays,
/// however many others wake after it: the pick is only its place, and without the item that woke
/// it an edge's middle would be sent as a vertex, which is the nearest corner.
fn remember(app: &mut SolveApp, item: &Sel, points: &[SnapPoint]) {
    let seen = &mut app.viewport.snapped;
    seen.retain(|(_, p)| !points.iter().any(|q| q.at == p.at));
    seen.extend(points.iter().map(|p| (item.clone(), p.clone())));
    if seen.len() <= REMEMBERED {
        return;
    }
    let picks: Vec<Vec3> = app
        .dialog
        .iter()
        .flat_map(|d| &d.inputs)
        .flat_map(|i| &i.items)
        .filter_map(|s| match s {
            Sel::Vertex { point, .. } => Some(*point),
            _ => None,
        })
        .collect();
    // The picks don't count: a field that holds more of them than this still remembers the points
    // just woken, which the next click can take.
    let mut over = seen.iter().filter(|(_, p)| !picks.contains(&p.at)).count().saturating_sub(REMEMBERED);
    seen.retain(|(_, p)| {
        let forget = over > 0 && !picks.contains(&p.at);
        over -= usize::from(forget);
        !forget
    });
}

/// The snap point picked at `at` while this dialog was open, and the item that woke it.
pub fn snapped(app: &SolveApp, at: Vec3) -> Option<&(Sel, SnapPoint)> {
    app.viewport.snapped.iter().rev().find(|(_, p)| p.at == at)
}

/// The woken points within reach of `pos`, nearest first, as vertex hits (with their distance
/// and kind).
pub fn hits(app: &SolveApp, proj: &Proj, pos: Pos2) -> Vec<(f32, Hit, SnapKind)> {
    if !usable(app) {
        return Vec::new();
    }
    let reach = reach(app);
    let mut v: Vec<(f32, Hit, SnapKind)> = shown(app)
        .into_iter()
        .filter_map(|(at, p)| {
            let d = proj.to_screen(at)?.distance(pos);
            (d < reach).then(|| (d, Hit::Vertex { body: p.body.clone(), point: at }, p.kind))
        })
        .collect();
    v.sort_by(|a, b| a.0.total_cmp(&b.0));
    v
}

/// Draw the woken points: a ring with a cross for a centre, a ring with a dot for a face's
/// centre, a triangle for a middle, a square for an end. Vertices draw as vertices already.
pub fn draw(app: &SolveApp, painter: &Painter, proj: &Proj) {
    if !usable(app) {
        return;
    }
    for (at, p) in shown(app) {
        if let Some(c) = proj.to_screen(at) {
            glyph(painter, c, p.kind);
        }
    }
}

/// A snap point's glyph at `c`: a centre's cross in a ring, a face centre's dot in a ring, a
/// middle's triangle and an end's square (a vertex draws none: the vertex shows).
pub(crate) fn glyph(painter: &Painter, c: Pos2, kind: SnapKind) {
    let t = Tokens::get();
    let line = Stroke::new(1.5, t.hover_edge);
    let r = 5.0;
    match kind {
        SnapKind::Centre => {
            painter.circle(c, r, t.hover_edge_halo, line);
            painter.line_segment([c - egui::vec2(r + 3.0, 0.0), c + egui::vec2(r + 3.0, 0.0)], line);
            painter.line_segment([c - egui::vec2(0.0, r + 3.0), c + egui::vec2(0.0, r + 3.0)], line);
        }
        SnapKind::FaceCentre => {
            painter.circle(c, r, t.hover_edge_halo, line);
            painter.circle_filled(c, 1.5, t.hover_edge);
        }
        SnapKind::Middle | SnapKind::AxisMiddle => {
            let pts = vec![c + egui::vec2(0.0, -r), c + egui::vec2(r, r * 0.8), c + egui::vec2(-r, r * 0.8)];
            painter.add(egui::Shape::convex_polygon(pts, t.hover_edge_halo, line));
        }
        SnapKind::End => {
            painter.rect(egui::Rect::from_center_size(c, egui::vec2(r * 1.6, r * 1.6)), 0.0, t.hover_edge_halo, line, egui::StrokeKind::Middle);
        }
        SnapKind::Vertex => {}
    }
}

/// The woken points for `ui.inspect`: where each shows (as `shown` draws it) and what it is.
pub fn inspect(app: &SolveApp) -> serde_json::Value {
    let points: Vec<SnapPoint> = shown(app).into_iter().map(|(at, p)| SnapPoint { at, ..p.clone() }).collect();
    serde_json::to_value(&points).unwrap_or_default()
}

/// A world point's label in an input ("(x, y, z) mm").
pub fn label(p: Vec3) -> String {
    format!("({:.2}, {:.2}, {:.2}) mm", p.x, p.y, p.z)
}

/// The woken point at `at`, if `at` is one (a vertex hit made by [`hits`]).
pub fn woken_at(app: &SolveApp, at: Vec3) -> Option<&SnapPoint> {
    app.viewport.woken.points.iter().find(|p| p.at == at)
}
