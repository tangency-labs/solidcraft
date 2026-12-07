//! Snapping while a part is dragged in Assemble mode (#28099): the dragged part's points (its
//! faces' corners, the middles of their straight edges, their centres and the centres of round
//! edges, a cylinder's end centres) land on the same kinds of points of the other parts when the pointer
//! brings them within a few pixels: centre to centre, centre to middle, corner to corner. A
//! centre whose round edge or face has an axis also slides onto another part's parallel axis
//! (a pin over a hole). The points are the ones point inputs already snap to
//! (`solidcraft_engine::snap`), so a hole's centre is the same point here as in Move or Measure.
//!
//! Only the drag's translation changes: the frame still runs `occurrence.drag`, so a snapped drop
//! is captured in the drag's one undo step. The snap bar (the mode's options panel) turns each
//! kind on or off for the session. This is the one place that decides a snap, so it can move onto
//! Align's picks later without the drag changing.

use cad_values::Vec3;
use solidcraft_engine::Sel;
use solidcraft_engine::doc::{Mat, apply_point, mat_inverse};
use solidcraft_engine::geom::prelude::*;
use solidcraft_engine::snap::{SnapKind, snap_points_from};

use crate::SolveApp;
use crate::viewport::Proj;

/// How close on screen (points) a dragged point comes to another before it snaps.
pub const REACH: f32 = 10.0;

/// Most faces of the other parts read for points when a drag starts: a large assembly snaps to
/// the parts read first rather than stall the press.
const MAX_FACES: usize = 1500;

/// Most faces of the dragged part read for points (after the grabbed one).
const MAX_OWN_FACES: usize = 300;

/// Which snaps are on. All of them by default; the snap bar turns them off and on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Kinds {
    /// Centres of holes, circles, cylinders' ends and flat faces.
    pub centres: bool,
    /// Middles of straight edges.
    pub middles: bool,
    /// Corners.
    pub corners: bool,
    /// A centre onto a parallel axis.
    pub axes: bool,
}

impl Default for Kinds {
    fn default() -> Self {
        Self { centres: true, middles: true, corners: true, axes: true }
    }
}

impl Kinds {
    fn takes(self, kind: SnapKind) -> bool {
        match kind {
            SnapKind::Centre | SnapKind::FaceCentre => self.centres,
            SnapKind::Middle => self.middles,
            SnapKind::End | SnapKind::Vertex => self.corners,
        }
    }

    /// Whether any snap is on.
    pub fn any(self) -> bool {
        self.centres || self.middles || self.corners || self.axes
    }
}

/// A point a snap can use: where it is, what it is and, for a centre, its axis.
#[derive(Clone, Copy, Debug)]
pub struct Point {
    pub at: Vec3,
    pub kind: SnapKind,
    pub axis: Option<Vec3>,
}

/// What a drag snaps with: the grabbed face's points in the dragged placement's own coordinates,
/// and the other parts' points in the world.
#[derive(Clone, Debug, Default)]
pub struct Points {
    pub own: Vec<Point>,
    pub targets: Vec<Point>,
}

/// A snap found for one frame: the move that puts the dragged point on the target, and the
/// target (where the marker is drawn).
#[derive(Clone, Copy, Debug)]
pub struct Snapped {
    pub delta: Vec3,
    pub at: Vec3,
    pub kind: SnapKind,
}

/// The points of the face `index` of `body` (world coordinates), with a centre's axis.
fn face_points(app: &SolveApp, body: &str, index: usize, on: Vec3) -> Vec<Point> {
    let face = Sel::Face { body: body.to_string(), index, point: on };
    snap_points_from(&app.session, &face)
        .into_iter()
        .map(|(p, from)| Point { at: p.at, kind: p.kind, axis: from.normal.filter(|_| p.kind == SnapKind::Centre).and_then(|n| n.normalized()) })
        .collect()
}

/// The points a drag of the placement `path` snaps with: those of every face of its bodies, the
/// grabbed one (`body`'s face `face`, grabbed at `at`) first. The parts that move with it
/// (`group`, by placement path) offer none.
pub fn gather(app: &SolveApp, path: &[u64], group: &[Vec<u64>], body: &str, face: usize, at: Vec3) -> Points {
    let Some(inv) = app.session.occurrence_placement(path).ok().and_then(|x| mat_inverse(&x.world)) else { return Points::default() };
    let world = crate::open_meshing::session_world(&app.session);
    let placed = |name: &str| crate::occurrence_drag::placement_of(app, name);
    let mut own = face_points(app, body, face, at);
    let mut targets = Vec::new();
    let (mut own_left, mut left) = (MAX_OWN_FACES, MAX_FACES);
    for b in &world.bodies {
        let place = placed(&b.name);
        let budget = if place.as_deref() == Some(path) {
            &mut own_left
        } else if place.as_ref().is_some_and(|p| group.iter().any(|g| p.starts_with(g))) || !crate::viewport::body_shown(app, &b.name) {
            continue;
        } else {
            &mut left
        };
        let faces = b.body.record().faces.len().min(*budget);
        *budget -= faces;
        // The face's point only says where it was picked; its points come from its exact shape.
        let found = (0..faces).flat_map(|f| face_points(app, &b.name, f, Vec3::ZERO));
        if place.as_deref() == Some(path) { own.extend(found) } else { targets.extend(found) }
    }
    let own = own
        .into_iter()
        .map(|p| Point { at: apply_point(&inv, p.at), kind: p.kind, axis: p.axis.map(|a| apply_point(&inv, a) - apply_point(&inv, Vec3::ZERO)) })
        .collect();
    Points { own, targets }
}

/// The snap for a frame that would move the dragged placement (now at `world`) by `delta`, seen
/// through `proj` looking along `view`: the target nearest on screen within [`REACH`], counting
/// how far it lies in depth from the dragged point as screen distance too, so a point behind the
/// one in view does not pull the part through the model. Points snap before axes.
pub fn snap(points: &Points, kinds: Kinds, proj: &Proj, view: Vec3, world: &Mat, delta: Vec3) -> Option<Snapped> {
    if !kinds.any() || points.own.is_empty() {
        return None;
    }
    let view = view.normalized()?;
    // The targets on screen, by x, so each dragged point looks only at those in reach.
    let mut shown: Vec<(egui::Pos2, &Point)> =
        points.targets.iter().filter(|t| kinds.takes(t.kind)).filter_map(|t| Some((proj.to_screen(t.at)?, t))).collect();
    shown.sort_by(|a, b| a.0.x.total_cmp(&b.0.x));
    let mut best: Option<(f32, Snapped)> = None;
    let origin = apply_point(world, Vec3::ZERO);
    for own in &points.own {
        let now = apply_point(world, own.at);
        let moved = now + delta;
        let Some(screen) = proj.to_screen(moved) else { continue };
        // Screen points per model unit at the dragged point, to weigh depth against the screen.
        let Some(side) = proj.to_screen(moved + view.any_perp()) else { continue };
        let scale = screen.distance(side);
        let depth = |q: Vec3| ((q - moved).dot(view).abs() as f32) * scale;
        if kinds.takes(own.kind) {
            let from = shown.partition_point(|(p, _)| p.x < screen.x - REACH);
            for (p, t) in shown[from..].iter().take_while(|(p, _)| p.x <= screen.x + REACH) {
                let d = p.distance(screen);
                if d <= REACH {
                    consider(d + depth(t.at), Snapped { delta: t.at - now, at: t.at, kind: t.kind }, &mut best);
                }
            }
        }
        if best.is_some() || !kinds.axes {
            continue;
        }
        // A centre onto the axis of another part's round edge or face, when the two are parallel.
        let Some(axis) = own.axis.map(|a| apply_point(world, a) - origin).and_then(|a| a.normalized()) else { continue };
        for t in &points.targets {
            let Some(other) = t.axis.filter(|b| b.dot(axis).abs() >= 1.0 - 1e-6) else { continue };
            let on = t.at + other * (moved - t.at).dot(other);
            let Some(d) = proj.to_screen(on).map(|p| p.distance(screen)).filter(|d| *d <= REACH) else { continue };
            // An axis is a weaker pull than a point: it only wins where no point is near.
            consider(d + depth(on) + REACH, Snapped { delta: on - now, at: on, kind: SnapKind::Centre }, &mut best);
        }
    }
    best.map(|(_, s)| s)
}

/// Whether the snap bar shows: in Assemble mode, with no sketch open.
pub fn bar_shown(app: &SolveApp) -> bool {
    app.session.assembling() && app.session.active_sketch.is_none()
}

/// The options panel's heading in Assemble mode: the mode's own name and icon.
pub(crate) fn presentation(app: &SolveApp) -> Option<crate::panel_runtime::PanelPresentation> {
    if !bar_shown(app) {
        return None;
    }
    let spec = solidcraft_engine::find_command("assemble.begin")?;
    Some(crate::panel_runtime::PanelPresentation {
        title: app.tr_command(spec.id, spec.label).to_owned(),
        icon: spec.icon.into(),
        status: None,
        attention: false,
        actions: Vec::new(),
        menu_heading: None,
    })
}

/// The snap bar: one checkbox per kind of snap a dragged part takes.
pub(crate) fn bar(app: &mut SolveApp, ui: &mut egui::Ui) {
    let k = app.viewport.assemble_snap;
    let clicked = crate::ui_kit::scope(ui, |ui| {
        crate::ui_kit::section(ui, "assemble_snap", tr!("ui.assemble_snap"), true, |ui| {
            [
                crate::ui_kit::checkbox_row(ui, "assemble_snap_centres", tr!("ui.assemble_snap_centres"), k.centres),
                crate::ui_kit::checkbox_row(ui, "assemble_snap_middles", tr!("ui.assemble_snap_middles"), k.middles),
                crate::ui_kit::checkbox_row(ui, "assemble_snap_corners", tr!("ui.assemble_snap_corners"), k.corners),
                crate::ui_kit::checkbox_row(ui, "assemble_snap_axes", tr!("ui.assemble_snap_axes"), k.axes),
            ]
        })
    });
    let Some([centres, middles, corners, axes]) = clicked else { return };
    let k = &mut app.viewport.assemble_snap;
    k.centres ^= centres;
    k.middles ^= middles;
    k.corners ^= corners;
    k.axes ^= axes;
}

/// Keep `s` when it scores below the best so far.
fn consider(score: f32, s: Snapped, best: &mut Option<(f32, Snapped)>) {
    if best.as_ref().is_none_or(|(b, _)| score < *b) {
        *best = Some((score, s));
    }
}
