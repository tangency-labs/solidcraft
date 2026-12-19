//! Snapping while a part is dragged in Assemble mode (#28099): the dragged part's points (its
//! faces' corners, the middles of their straight edges, their centres and the centres of round
//! edges, a cylinder's end centres) land on the same kinds of points of the other parts when the pointer
//! brings them within a few pixels: centre to centre, centre to middle, corner to corner. A
//! centre whose round edge or face has an axis also slides onto another part's parallel axis
//! (a pin over a hole). The points are the ones point inputs already snap to
//! (`solidcraft_engine::snap`), so a hole's centre is the same point here as in Move or Measure.
//!
//! A flat face of the dragged part also comes flush against a flat face of another part that it
//! faces, when the gap closes to within a few pixels and the two overlap
//! (`solidcraft_viewport::point_snap::snap_faces`): the part goes on along that face's normal until
//! the two lie in one plane, and both faces light up. The faces' planes come from their exact
//! outlines, as their points do.
//!
//! Only the drag's translation changes: the frame still runs `occurrence.drag`, so a snapped drop
//! is captured in the drag's one undo step. The snap bar (the mode's options panel) turns each
//! kind on or off for the session. This is the one place that decides a snap, so it can move onto
//! Align's picks later without the drag changing.

use cad_geom::plane_geom::{FlatOutline, FlushTarget};
use cad_values::Vec3;
use solidcraft_engine::Sel;
use solidcraft_engine::doc::{Mat, apply_point, mat_inverse};
use solidcraft_engine::snap::{SnapKind, snap_points_from};
use solidcraft_viewport::point_snap::{AffineScreen, SnapPoint, snap_faces, snap_points_in};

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
    /// A flat face flush onto a flat face it faces.
    pub faces: bool,
}

impl Default for Kinds {
    fn default() -> Self {
        Self { centres: true, middles: true, corners: true, axes: true, faces: true }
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
        self.centres || self.middles || self.corners || self.axes || self.faces
    }
}

/// A point a snap can use: where it is, what it is and, for a centre, its axis.
#[derive(Clone, Copy, Debug)]
pub struct Point {
    pub at: Vec3,
    pub kind: SnapKind,
    pub axis: Option<Vec3>,
}

/// What a drag snaps with: the dragged part's points and flat faces in its placement's own
/// coordinates, and the other parts' in the world, read once when the drag starts.
#[derive(Clone, Debug, Default)]
pub struct Points {
    pub own: Vec<Point>,
    pub targets: Vec<Point>,
    /// The dragged part's flat faces, and which face each is (body, index).
    pub own_faces: Vec<FlatOutline>,
    pub own_names: Vec<(String, usize)>,
    /// The other parts' flat faces, made ready once to be met flush, and which face each is.
    pub target_faces: Vec<FlushTarget>,
    pub target_names: Vec<(String, usize)>,
}

/// A face snap found for one frame: the move that puts the dragged part's face flush on the other
/// part's, and the two faces (body, index), lit while the drag lasts.
#[derive(Clone, Debug, PartialEq)]
pub struct Flush {
    pub delta: Vec3,
    pub own: (String, usize),
    pub target: (String, usize),
}

/// A snap found for one frame: the move that puts the dragged point on the target, and the
/// target (where the marker is drawn).
#[derive(Clone, Copy, Debug)]
pub struct Snapped {
    pub delta: Vec3,
    pub at: Vec3,
    pub kind: SnapKind,
}

/// A flat face's exact outline from the snap points its exact edges give it (`snap_points_from` on
/// the face): its outward normal, its corners and edge middles, and each round edge as its centre
/// and a point on its rim. `None` for a face that is not flat (it has no face centre). The
/// face centre itself, found from the face's triangles, is left out.
pub(crate) fn flat_outline(found: &[(solidcraft_engine::snap::SnapPoint, solidcraft_engine::snap::SnapSource)]) -> Option<FlatOutline> {
    let normal = found.iter().find(|(p, _)| p.kind == SnapKind::FaceCentre).and_then(|(_, from)| from.normal)?;
    let mut outline = FlatOutline { normal, ..Default::default() };
    for (p, from) in found.iter().filter(|(_, from)| from.normal.is_some()) {
        match (p.kind, from.edge) {
            (SnapKind::FaceCentre, _) => {}
            (SnapKind::Centre, Some(rim)) => outline.circles.push((p.at, rim)),
            (SnapKind::Centre, None) => {}
            _ => outline.points.push(p.at),
        }
    }
    (!outline.points.is_empty() || !outline.circles.is_empty()).then_some(outline)
}

/// The points of the face `index` of `body` (world coordinates), with a centre's axis, and the
/// face's exact outline when it is flat ([`flat_outline`]).
fn face_points(app: &SolveApp, body: &str, index: usize, on: Vec3) -> (Vec<Point>, Option<FlatOutline>) {
    let face = Sel::Face { body: body.to_string(), index, point: on };
    let found = snap_points_from(&app.session, &face);
    let flat = flat_outline(&found);
    let points =
        found.into_iter().map(|(p, from)| Point { at: p.at, kind: p.kind, axis: from.normal.filter(|_| p.kind == SnapKind::Centre) }).collect();
    (points, flat)
}

/// The points a drag of the placement `path` snaps with: those of every face of its bodies, the
/// grabbed one (`body`'s face `face`, grabbed at `at`) first. The parts that move with it
/// (`group`, by placement path) offer none.
pub fn gather(app: &SolveApp, path: &[u64], group: &[Vec<u64>], body: &str, face: usize, at: Vec3) -> Points {
    let Some(inv) = app.session.occurrence_placement(path).ok().and_then(|x| mat_inverse(&x.world)) else { return Points::default() };
    let world = crate::open_meshing::session_world(&app.session);
    // Each body's placement path: a body under `path` moves with the drag, as does one under a
    // member of `group`.
    let paths: std::collections::HashMap<String, Vec<u64>> =
        app.session.doc.body_frames(&app.session.model.state()).into_iter().map(|(name, _, path, _)| (name, path)).collect();
    let placed = |name: &str| paths.get(name);
    let (mut own, grabbed) = face_points(app, body, face, at);
    let mut own_faces: Vec<(String, usize, FlatOutline)> = grabbed.into_iter().map(|f| (body.to_string(), face, f)).collect();
    let (mut targets, mut target_faces, mut target_names) = (Vec::new(), Vec::new(), Vec::new());
    let (mut own_left, mut left) = (MAX_OWN_FACES, MAX_FACES);
    for b in &world.bodies {
        let place = placed(&b.name);
        let mine = place.is_some_and(|p| p.starts_with(path));
        let budget = if mine {
            &mut own_left
        } else if place.is_some_and(|p| group.iter().any(|g| p.starts_with(g))) || !crate::viewport::body_shown(app, &b.name) {
            continue;
        } else {
            &mut left
        };
        let faces = b.body.try_record().map_or(0, |r| r.faces.len()).min(*budget);
        *budget -= faces;
        // The face's point only says where it was picked; its points come from its exact shape.
        for f in 0..faces {
            if mine && b.name == body && f == face {
                continue;
            }
            let (points, flat) = face_points(app, &b.name, f, Vec3::ZERO);
            if mine {
                own.extend(points);
                own_faces.extend(flat.map(|flat| (b.name.clone(), f, flat)));
            } else {
                targets.extend(points);
                // A target's plane and extent are worked out here, once, not on every frame.
                if let Some(target) = flat.as_ref().and_then(FlatOutline::flush_target) {
                    target_faces.push(target);
                    target_names.push((b.name.clone(), f));
                }
            }
        }
    }
    let local = |p: Vec3| apply_point(&inv, p);
    let own = own.into_iter().map(|p| Point { at: local(p.at), kind: p.kind, axis: p.axis.map(|a| local(a) - local(Vec3::ZERO)) }).collect();
    let own_names = own_faces.iter().map(|(name, f, _)| (name.clone(), *f)).collect();
    let own_faces = own_faces.into_iter().map(|(_, _, flat)| placed_outline(&flat, local)).collect();
    Points { own, targets, own_faces, own_names, target_faces, target_names }
}

/// The face snap for a frame that would move the dragged placement (now at `world`) by `delta`,
/// seen through `proj` looking along `view`, when the snap bar has Faces on: a flat face of the
/// part flush on a flat face of another part it faces, within [`REACH`].
pub fn flush(points: &Points, kinds: Kinds, proj: &Proj, view: Vec3, world: &Mat, delta: Vec3) -> Option<Flush> {
    if !kinds.faces || points.own_faces.is_empty() {
        return None;
    }
    let moving: Vec<FlatOutline> = points.own_faces.iter().map(|f| placed_outline(f, |p| apply_point(world, p))).collect();
    let found = snap_faces(&moving, &points.target_faces, delta, view, REACH, |p| proj.to_screen(p).map(|s| (s.x, s.y)))?;
    let (own, target) = (points.own_names.get(found.from)?, points.target_names.get(found.to)?);
    Some(Flush { delta: found.delta, own: own.clone(), target: target.clone() })
}

/// `flat` placed by the point map `place` (a placement's matrix or its inverse): its points, its
/// circles' centres and rims, and its normal as the difference of two placed points.
fn placed_outline(flat: &FlatOutline, place: impl Fn(Vec3) -> Vec3) -> FlatOutline {
    FlatOutline {
        normal: place(flat.normal) - place(Vec3::ZERO),
        points: flat.points.iter().map(|p| place(*p)).collect(),
        circles: flat.circles.iter().map(|(c, rim)| (place(*c), place(*rim))).collect(),
    }
}

/// The snap for a frame that would move the dragged placement (now at `world`) by `delta`, seen
/// through `proj` looking along `view`: the kinds the snap bar has on, picked on screen by
/// `solidcraft_viewport::point_snap` within [`REACH`].
pub fn snap(points: &Points, kinds: Kinds, proj: &Proj, view: Vec3, world: &Mat, delta: Vec3) -> Option<Snapped> {
    if !kinds.any() || points.own.is_empty() {
        return None;
    }
    let origin = apply_point(world, Vec3::ZERO);
    let taking = |p: &Point, at: Vec3, axis: Option<Vec3>| SnapPoint { at, point: kinds.takes(p.kind), axis: axis.filter(|_| kinds.axes) };
    let moving: Vec<SnapPoint> =
        points.own.iter().map(|p| taking(p, apply_point(world, p.at), p.axis.map(|a| apply_point(world, a) - origin))).collect();
    let fixed: Vec<SnapPoint> = points.targets.iter().map(|p| taking(p, p.at, p.axis)).collect();
    let found = snap_points_in(&moving, &fixed, delta, view, REACH, |p| proj.to_screen(p).map(|s| (s.x, s.y)), affine(proj).as_ref())?;
    let kind = if found.on_axis { SnapKind::Centre } else { points.targets.get(found.to)?.kind };
    Some(Snapped { delta: found.delta, at: found.at, kind })
}

/// `proj.to_screen` as an affine map, in a parallel view (the clip space's `w` the same for
/// every point): the axes a snap measures are then found on screen first.
fn affine(proj: &Proj) -> Option<AffineScreen> {
    let m = proj.vp.0;
    let w = m[3][3];
    if m[0][3] != 0.0 || m[1][3] != 0.0 || m[2][3] != 0.0 || !w.is_finite() || w <= 1e-9 {
        return None;
    }
    let (left, top) = (f64::from(proj.rect.left()), f64::from(proj.rect.top()));
    let (width, height) = (f64::from(proj.rect.width()), f64::from(proj.rect.height()));
    // `to_screen`: left + (x / w + 1) width / 2, top + (1 - y / w) height / 2.
    let (kx, ky) = (0.5 * width / w, -0.5 * height / w);
    Some(AffineScreen {
        x: [m[0][0] * kx, m[1][0] * kx, m[2][0] * kx, m[3][0] * kx + left + 0.5 * width],
        y: [m[0][1] * ky, m[1][1] * ky, m[2][1] * ky, m[3][1] * ky + top + 0.5 * height],
    })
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
    let top = ui.cursor().top();
    // The same inset as the sketch palette's body, so the rows and checkboxes clear the panel's
    // edges and rounded corners.
    let clicked = crate::ui_kit::scope(ui, |ui| {
        egui::Frame::NONE
            .inner_margin(crate::sketch_palette::body_inset())
            .show(ui, |ui| {
                crate::ui_kit::section(ui, "assemble_snap", tr!("ui.assemble_snap"), true, |ui| {
                    [
                        crate::ui_kit::checkbox_row(ui, "assemble_snap_centres", tr!("ui.assemble_snap_centres"), k.centres),
                        crate::ui_kit::checkbox_row(ui, "assemble_snap_middles", tr!("ui.assemble_snap_middles"), k.middles),
                        crate::ui_kit::checkbox_row(ui, "assemble_snap_corners", tr!("ui.assemble_snap_corners"), k.corners),
                        crate::ui_kit::checkbox_row(ui, "assemble_snap_axes", tr!("ui.assemble_snap_axes"), k.axes),
                        crate::ui_kit::checkbox_row(ui, "assemble_snap_faces", tr!("ui.assemble_snap_faces"), k.faces),
                    ]
                })
            })
            .inner
    });
    // The section sizes to its own rows, not the column or a sketch's height left from before.
    crate::panel_runtime::report_content_extent(ui, top, ui.min_rect().bottom() - top, false);
    let Some([centres, middles, corners, axes, faces]) = clicked else { return };
    let k = &mut app.viewport.assemble_snap;
    k.centres ^= centres;
    k.middles ^= middles;
    k.corners ^= corners;
    k.axes ^= axes;
    k.faces ^= faces;
}
