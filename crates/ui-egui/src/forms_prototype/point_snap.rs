//! Snap to points: a free move of Form cage elements (a drag in the view plane, or the gizmo's
//! centre ball) lands a moving point exactly on another point once the pointer brings the two
//! within a few pixels of each other. The points it lands on are the Form's other points, the
//! points a shown body offers point inputs (corners, middles of edges and centres, from
//! `solidcraft_engine::snap`, as Assemble's part drag takes them) and the points of the shown
//! sketches. The pair is picked on screen by `solidcraft_viewport::point_snap`, the same pick as
//! Assemble's, and the point it landed on is marked with the snap point glyph (`snap_wake`).
//!
//! The points are read once a gesture, on its first frame (bypass held or not, before anything
//! has moved), and kept until release. Arrows, plane squares, Shift extrusion, rotation and scale
//! never snap to points, and the manipulator bypass modifier turns it off for as long as it is
//! held.
use super::*;
use solidcraft_engine::Sel;
use solidcraft_engine::doc::ModelBody;
use solidcraft_engine::snap::{SnapKind, snap_points_from};
use solidcraft_ui_kit::BackingTooltipExt as _;
use solidcraft_viewport::point_snap::{SnapPoint, snap_points};

/// Most curves of the shown sketches read for points, a curve counted once for each place its
/// sketch is drawn at.
const MAX_CURVES: usize = 4096;

#[derive(Default)]
pub(super) struct State {
    pub enabled: bool,
}
/// One gesture's snap: the points read for it, and where its last frame snapped to.
#[derive(Default)]
pub(super) struct Gesture {
    targets: Option<Targets>,
    snapped: Option<(Vec3, SnapKind)>,
}
#[derive(Default)]
struct Targets {
    moving: Vec<SnapPoint>,
    fixed: Vec<SnapPoint>,
    kinds: Vec<SnapKind>,
}

/// The snap a pointer drag keeps: only a drag in the view plane, never an extrusion.
pub(super) fn pointer(app: &SolveApp, extrude: bool) -> Option<Gesture> {
    (app.forms_prototype.point_snap.enabled && app.forms_prototype.axis == Axis::View && !extrude).then(Gesture::default)
}
/// The snap a gizmo gesture keeps: only a move on its centre ball.
pub(super) fn gizmo(app: &SolveApp, handle: crate::gizmo::Handle, translation: bool) -> Option<Gesture> {
    (app.forms_prototype.point_snap.enabled && translation && handle == crate::gizmo::Handle::Ball).then(Gesture::default)
}

fn drag(app: &SolveApp, gizmo: bool) -> Option<&Drag> {
    if gizmo { app.forms_prototype.gizmo_drag.as_ref() } else { app.forms_prototype.drag.as_ref() }
}
fn gesture_mut(app: &mut SolveApp, gizmo: bool) -> Option<&mut Gesture> {
    let drag = if gizmo { app.forms_prototype.gizmo_drag.as_mut() } else { app.forms_prototype.drag.as_mut() };
    drag?.point_snap.as_mut()
}

/// The move that lands the gesture's nearest moving point on a point within reach of it on
/// screen, for a frame that would move the selection by `delta` as `proj` shows it; `None` when
/// nothing is in reach, the gesture does not snap to points, or `free` (the bypass modifier) is
/// held. The point it landed on is kept for the marker.
pub(super) fn snap(app: &mut SolveApp, gizmo: bool, delta: Vec3, proj: &Proj, free: bool) -> Option<Vec3> {
    let snaps = drag(app, gizmo).is_some_and(|d| d.point_snap.is_some() && !d.extrude && !d.scale);
    // Read on the gesture's first call, bypass held or not: it has moved nothing yet, so the
    // points are where it starts, where the moves it is given are measured from.
    if snaps && drag(app, gizmo).and_then(|d| d.point_snap.as_ref()).is_some_and(|g| g.targets.is_none()) {
        let targets = drag(app, gizmo).map(|d| gather(app, d, gizmo, proj));
        if let Some(gesture) = gesture_mut(app, gizmo) {
            gesture.targets = targets;
        }
    }
    let wanted = snaps && !free && delta.is_finite();
    let found =
        drag(app, gizmo).and_then(|d| d.point_snap.as_ref()?.targets.as_ref()).filter(|_| wanted).and_then(|targets| find(targets, delta, proj));
    if let Some(gesture) = gesture_mut(app, gizmo) {
        gesture.snapped = found.map(|(_, at, kind)| (at, kind));
    }
    found.map(|(delta, _, _)| delta)
}

fn find(targets: &Targets, delta: Vec3, proj: &Proj) -> Option<(Vec3, Vec3, SnapKind)> {
    let to_screen = |p: Vec3| proj.to_screen(p).map(|s| (s.x, s.y));
    let found = snap_points(&targets.moving, &targets.fixed, delta, proj.cam.back(), crate::assemble_snap::REACH, to_screen)?;
    Some((found.delta, found.at, *targets.kinds.get(found.to)?))
}

/// The points a gesture snaps with: the points that take its whole move and, where it moves with
/// them, its anchor (the middle of the selection); and the points it may land on, each with its
/// kind for the marker.
fn gather(app: &SolveApp, drag: &Drag, gizmo: bool, proj: &Proj) -> Targets {
    let Some(form) = &app.session.forms_prototype else { return Targets::default() };
    let point = |at: Vec3| SnapPoint { at, point: true, axis: None };
    // The points a drag moves: those on the surface or, with Cage chosen, the control points.
    let positions = cage::positions(app);
    // A point lands where it is pulled only if the surface solve takes it there: a frozen point
    // stays put, so does a Form Surface's rim handle (the solve keeps it on the support's rim), a
    // point on a mirror plane stays on it, and a point moved together with one of its mirror
    // images meets that image halfway.
    let fixed = form.profile.as_ref().map(|profile| profile.boundary()).unwrap_or_default();
    let lands = |id: usize| {
        !form.frozen.contains(&id)
            && !fixed.contains(&id)
            && form.symmetry.as_ref().is_none_or(|symmetry| {
                symmetry.orbit(id).is_ok_and(|orbit| orbit.len() > 1 && orbit.iter().all(|&v| v == id || !drag.indices.contains(&v)))
            })
    };
    let whole =
        drag.indices.iter().zip(&drag.weights).filter(|&(&id, &weight)| weight >= 1.0 && lands(id)).filter_map(|(&id, _)| positions.get(id).copied());
    // The middle of the selection is a moving point only if every selected point follows the
    // move: not about a custom pivot, which stays where it is, not across a mirror plane, and
    // not with a frozen point or a fixed rim handle in the selection.
    let frozen = app.forms_prototype.selected.iter().any(|id| form.frozen.contains(id) || fixed.contains(id));
    let anchor = (form.symmetry.is_none() && !(gizmo && app.forms_prototype.pivot.is_some()) && !frozen).then_some(drag.anchor);
    // Every one of them: the pick looks at the targets within reach of each, so a moving point
    // costs a search among them, not a pass over all of them.
    let moving = anchor.into_iter().chain(whole).map(point).collect();
    let mut targets = Targets { moving, ..Targets::default() };
    let mut add = |at: Vec3, kind: SnapKind| {
        targets.fixed.push(point(at));
        targets.kinds.push(kind);
    };
    // Every point the gesture moves, soft-selected and mirrored ones included, moves with it.
    let mut moved: BTreeSet<usize> = drag.indices.iter().chain(drag.influence.keys()).chain(&app.forms_prototype.selected).copied().collect();
    if let Some(symmetry) = &form.symmetry {
        for id in moved.clone() {
            moved.extend(symmetry.orbit(id).unwrap_or_default());
        }
    }
    // The surface solve carries every point that shares a face with a moved one: a point's
    // surface position depends on the cage points of the faces around it. With a Match, whose
    // extension rows reach one face further, so do the points that share a face with those. A
    // refined Form spreads a move over its coarser levels, so none of its points is a target.
    // With Cage chosen the control points themselves are moved, and the others stay.
    let mut carried = moved;
    let rings = match (form.matching.is_some(), cage::on(app)) {
        (true, _) => 2,
        (false, true) => 0,
        (false, false) => 1,
    };
    for _ in 0..rings {
        let ring: Vec<usize> = form.cage.faces.iter().filter(|face| face.iter().any(|v| carried.contains(v))).flatten().copied().collect();
        carried.extend(ring);
    }
    let own_points = form.hierarchy.is_none();
    for (id, &at) in positions.iter().enumerate().filter(|_| own_points) {
        if !carried.contains(&id) && form.selectable_control(id) && live_cad::handle_available(app, id) && surface::visible(app, proj, at) {
            add(at, SnapKind::Vertex);
        }
    }
    // The bodies the main view shows: not those the Form stands in for while it is edited.
    let replaced = replaced_bodies(app);
    let world = crate::open_meshing::session_world(&app.session);
    let shown = |body: &ModelBody| (!replaced.contains(&body.name) && crate::viewport::body_pickable(app, &body.name)).then_some(0);
    crate::assemble_snap::for_each_face(&world.bodies, &mut [crate::assemble_snap::MAX_FACES], shown, |body, _, index| {
        // The face's point only says where it was picked; its points come from its exact shape.
        let face = Sel::Face { body: body.name.clone(), index, point: Vec3::ZERO };
        for (found, _) in snap_points_from(&app.session, &face) {
            add(found.at, found.kind);
        }
    });
    // The shown sketches' curves, as the view draws them: where each sketch is edited if it is
    // shown there, and on every shown copy of its part; curves the view hides are no targets.
    let shown = crate::open_meshing::shown_world(app);
    let own: BTreeSet<u64> = crate::viewport::visible_sketches(app).into_iter().collect();
    let mut curves_left = MAX_CURVES;
    for solved in &shown.sketches {
        let sketch = solved.feature;
        let frames = crate::viewport::sketch_frames(app, &shown, sketch, own.contains(&sketch));
        if frames.is_empty() {
            continue;
        }
        let visible = solidcraft_engine::view::sketch_curves_visible(&solved.sketch);
        for (curve, _) in solved.sketch.curves.iter().zip(visible).filter(|(_, visible)| *visible) {
            // Each copy reads as many points as one more curve would.
            let Some(left) = curves_left.checked_sub(frames.len()) else { break };
            curves_left = left;
            let sel = Sel::SketchCurve { id: curve.id.clone(), sketch: Some(sketch) };
            for (found, _) in snap_points_from(&app.session, &sel) {
                for frame in &frames {
                    add(solidcraft_engine::doc::apply_point(frame, found.at), found.kind);
                }
            }
        }
    }
    for (_, at) in crate::viewport::standalone_sketch_points(app) {
        add(at, SnapKind::Vertex);
    }
    targets
}

/// The point the current gesture snapped to, marked as point inputs mark a snap point.
pub(super) fn paint(app: &SolveApp, ui: &egui::Ui, proj: &Proj) {
    if let Some((at, kind)) = snapped(app)
        && let Some(centre) = proj.to_screen(at)
    {
        crate::snap_wake::glyph(ui.painter(), centre, kind);
    }
}
fn snapped(app: &SolveApp) -> Option<(Vec3, SnapKind)> {
    [&app.forms_prototype.drag, &app.forms_prototype.gizmo_drag].into_iter().flatten().find_map(|d| d.point_snap.as_ref()?.snapped)
}
pub(super) fn inspect(app: &SolveApp) -> serde_json::Value {
    snapped(app).map_or(serde_json::Value::Null, |(at, kind)| json!({"at":[at.x, at.y, at.z],"kind":kind}))
}
pub(super) fn show(app: &mut SolveApp, ui: &mut egui::Ui) {
    let active = app.forms_prototype.drag.is_some() || app.forms_prototype.gizmo_drag.is_some();
    ui.add_enabled_ui(!active, |ui| {
        let label = tr!(app, "forms.point_snap.enabled").to_owned();
        let help = tr!(app, "forms.point_snap.help").to_owned();
        let response = crate::ui_kit::checkbox(ui, &label, &mut app.forms_prototype.point_snap.enabled).backing_on_hover_text(help);
        crate::scenario::publish_handle("forms_point_snap", response.rect.center());
    });
}
