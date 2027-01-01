//! A section's cut face in the view (#6620): a click picks it, it lights up under the pointer and
//! while it is selected, and Measure and the quick readout take it. What it is comes from the
//! engine ([`solidcraft_engine::cut_face`]): an exact region of the section's plane, found off the
//! window thread the first time the pointer rests on it. It is no face of its body, so tools that
//! need one refuse it with a sentence of their own.

use std::collections::BTreeMap;
use std::sync::Arc;
use std::sync::mpsc::{Receiver, TryRecvError, channel};

use cad_values::Vec3;
use egui::{Color32, Pos2};
use solidcraft_engine::cut_face::CutFace;
use solidcraft_engine::doc::{Mat, joints::PlacedPose};
use solidcraft_engine::geom::Mesh;
use solidcraft_engine::geom::prelude::*;
use solidcraft_engine::{SectionPlane, SectionScopes, Sel, Session};

use crate::SolveApp;
use crate::dialogs::{Dialog, Kind};
use crate::gpu::GpuScene;
use crate::selection::{Accept, CUT_FACES, EDGES, FACES, PLANAR_FACES, VERTICES};
use crate::viewport::{Hit, Proj, polyline_mid, ray_segment_closest, seg_dist};

/// Why a tool that needs a face of the model doesn't take a cut face.
const NO_MODEL_FACE: &str = "cut_face.no_model_face";
/// Why a tool that needs an edge or a corner of the model doesn't take one of a cut.
const NO_MODEL_EDGE: &str = "cut_edge.no_model_edge";

/// Finding cut faces off the window thread, one body at a time.
#[derive(Default)]
pub struct Finder {
    job: Option<(Sought, Receiver<()>)>,
    /// A search that ended without an answer isn't started again while the design stays the same.
    gave_up: Option<Sought>,
    /// The cut faces the pointer was on: their edges and corners can be picked, too.
    found: Vec<Sel>,
    /// The session last seen, what its section cut with and which bodies, to let go of what an open
    /// window has picked of a cut that moved.
    cuts: Option<(u64, Vec<SectionPlane>, SectionScopes)>,
}

impl Finder {
    /// How many cut faces offer their edges and corners now.
    #[cfg(test)]
    pub(crate) fn offered(&self) -> usize {
        self.found.len()
    }
}

/// How many cut faces offer their edges and corners at once.
const OFFERED: usize = 24;

/// What a search was for.
#[derive(Clone, PartialEq)]
struct Sought {
    uid: u64,
    revision: u64,
    body: String,
    plane: u64,
}

/// Whether the view offers cut faces now: with no tool, sketch or Section Analysis window open, and
/// in a window whose active input takes them.
fn offered(app: &SolveApp) -> bool {
    app.tool.is_none()
        && crate::sketch_view::active_sketch(app).is_none()
        && !crate::render_workspace::active(app)
        && app.dialog.as_ref().is_none_or(|d| !d.wants_picks() || d.active_input().is_some_and(|i| i.accept & CUT_FACES != 0))
        && !app.dialog.as_ref().is_some_and(|d| matches!(d.kind, Kind::Section { .. }))
}

/// The cut face of `body` where the pointer's ray meets the section's plane `plane` at `point`.
/// `None` where nothing is to pick: a preview's plane, or a mesh body, whose cut has no exact face.
pub(crate) fn hit(app: &SolveApp, plane: &SectionPlane, body: String, point: Vec3) -> Option<Hit> {
    if !offered(app) || !app.session.section_cuts().contains(plane) {
        return None;
    }
    if crate::open_meshing::session_world(&app.session).body(&body).is_none_or(|b| b.body.is_mesh()) {
        return None;
    }
    let face = Some(lit(app, &Sel::CutFace { body: body.clone(), plane: plane.id, point })).filter(|f| *f != 0);
    Some(Hit::CutFace { body, plane: plane.id, point, face })
}

/// The corners of the cut faces found so far and their edges near the pointer, each with how far
/// it is on screen.
pub(crate) fn borders(app: &SolveApp, proj: &Proj, pos: Pos2, reach: f32) -> Vec<(f32, Hit)> {
    let mut out = Vec::new();
    if !offered(app) {
        return out;
    }
    let (o, d) = proj.ray(pos);
    for sel in &app.cut_faces.found {
        let (Some((body, plane, _)), Some((face, mesh))) = (sel.cut(), known(&app.session, sel)) else { continue };
        if !crate::viewport::body_shown(app, body) {
            continue;
        }
        if crate::viewport::screen_box(proj, &mesh.bounds(), 8.0).is_some_and(|r| !r.contains(pos)) {
            continue;
        }
        for point in face.corners() {
            if let Some(at) = proj.to_screen(point) {
                out.push((seg_dist(pos, at, at), Hit::CutVertex { body: body.into(), plane, point }));
            }
        }
        let across = mesh.bounds().diagonal();
        for (i, line) in mesh.edges.iter().enumerate() {
            let near = line.windows(2).filter_map(|w| {
                let (a, b) = (proj.to_screen(w[0])?, proj.to_screen(w[1])?);
                Some((seg_dist(pos, a, b), ray_segment_closest(o, d, w[0], w[1])))
            });
            let Some(drawn) = near.min_by(|a, b| a.0.total_cmp(&b.0)).filter(|(dd, _)| *dd < reach) else { continue };
            // A curved edge's lines can run further off it than the other rim of a thin ring is
            // away: how near the edge is to the pointer is measured on its exact curve.
            let exact = face.edge_beside(i, drawn.1 - d * across, drawn.1 + d * across);
            let exact = exact.and_then(|p| proj.to_screen(p).map(|at| (seg_dist(pos, at, at), p)));
            let (dd, point) = exact.unwrap_or(drawn);
            out.push((dd, Hit::CutEdge { body: body.into(), plane, mid: middle(&mesh, i), point }));
        }
    }
    out
}

/// The middle of an edge, the same for every piece of one circle: where a pick of it is kept. On a
/// curved edge a point its line is drawn through: those lie on the edge, and the line between two
/// of them can run nearer to the other rim of a thin ring.
pub(crate) fn middle(mesh: &Mesh, edge: usize) -> Vec3 {
    let first = mesh.circular_rim(edge).into_iter().min().unwrap_or(edge);
    let Some(line) = mesh.edges.get(first) else { return Vec3::default() };
    if line.len() > 2 { line.get(line.len() / 2).copied().unwrap_or_default() } else { polyline_mid(line) }
}

/// The exact face of a picked cut face and the mesh it is drawn as, once both are made.
fn known(s: &Session, sel: &Sel) -> Option<(Arc<CutFace>, Arc<Mesh>)> {
    let face = s.cut_face_ready(sel)?.ok()?;
    let mesh = face.sheet_ready()?.cached_mesh()?;
    Some((face, mesh))
}

/// Whether the face of `sel` is still to be found, or to be meshed: a measurement can find a face
/// without drawing it. An error is an answer too: there is no such face.
fn unknown(s: &Session, sel: &Sel) -> bool {
    match s.cut_face_ready(sel) {
        None => true,
        Some(Err(_)) => false,
        Some(Ok(_)) => known(s, sel).is_none(),
    }
}

/// Where a cut is made in the design: what the section cuts with, which bodies its planes cut, and
/// where the parts show, which a preview or a drag moves.
#[derive(Clone, Debug, PartialEq)]
pub struct CutBy {
    planes: Vec<SectionPlane>,
    scopes: SectionScopes,
    moves: [BTreeMap<u64, Mat>; 2],
    poses: Option<Vec<PlacedPose>>,
}

/// What cuts the cut faces, edges and corners among `items`, or nothing without such an item, which
/// the section leaves as it is. A measurement of `items` holds while this stays the same.
pub(crate) fn cut_by(s: &Session, items: &[Sel]) -> Option<CutBy> {
    items.iter().any(|x| x.cut().is_some()).then(|| CutBy {
        planes: s.section_cuts(),
        scopes: s.section_scopes.clone(),
        moves: [s.pending_moves.clone(), s.drag_moves().clone()],
        poses: s.pending_poses.clone(),
    })
}

/// `sel`, or the pick of the same cut face already among `items`: two clicks on one cut face are
/// one item, wherever on it they were.
pub(crate) fn as_picked(s: &Session, items: &[Sel], sel: Sel) -> Sel {
    if !matches!(sel, Sel::CutFace { .. }) {
        return sel;
    }
    items.iter().find(|x| matches!(x, Sel::CutFace { .. }) && s.same_cut_face(x, &sel)).cloned().unwrap_or(sel)
}

/// Which face is lit for `sel`: the highlight is made again once its exact face can be drawn.
pub(crate) fn lit(app: &SolveApp, sel: &Sel) -> usize {
    known(&app.session, sel).map_or(0, |(f, _)| Arc::as_ptr(&f) as usize)
}

/// The hovered cut face, as a pick.
fn hovered(app: &SolveApp) -> Option<Sel> {
    app.viewport.hover.as_ref().filter(|h| matches!(h, Hit::CutFace { .. })).and_then(crate::viewport::hit_sel)
}

/// Every cut face, edge and corner of one picked: in the selection, and in the open window's inputs.
fn picked(app: &SolveApp) -> impl Iterator<Item = &Sel> {
    let inputs = app.dialog.iter().flat_map(|d| &d.inputs).flat_map(|i| &i.items);
    app.session.selection.iter().chain(inputs).filter(|s| s.cut().is_some())
}

/// Each frame: look for the exact faces of the cut faces hovered and picked, and let go of picks
/// that are no cut face any more (the section moved, the body changed there).
pub(crate) fn poll(app: &mut SolveApp, ctx: &egui::Context) {
    let_go_moved(app);
    if let Some((sought, job)) = &app.cut_faces.job {
        match job.try_recv() {
            Err(TryRecvError::Empty) => {
                ctx.request_repaint_after(std::time::Duration::from_millis(30));
                return;
            }
            Ok(()) => {
                app.cut_faces.job = None;
                settle(app);
            }
            Err(TryRecvError::Disconnected) => {
                app.cut_faces.gave_up = Some(sought.clone());
                app.cut_faces.job = None;
            }
        }
        // The hover is worked out again: which face it is on is known now.
        app.viewport.last_pick = None;
        ctx.request_repaint();
    }
    drop_gone(app);
    offer_borders(app);
    let chips = || crate::agent_chat::chip_cuts(app);
    app.session.keep_cut_faces(picked(app).count() + app.cut_faces.found.len() + chips().count());
    let sought = |sel: &Sel| {
        let (body, plane, _) = sel.cut()?;
        Some(Sought { uid: app.session.uid, revision: app.session.revision, body: body.to_string(), plane })
    };
    let next = hovered(app).iter().chain(picked(app)).chain(chips()).find_map(|sel| {
        let what = sought(sel).filter(|w| app.cut_faces.gave_up.as_ref() != Some(w))?;
        unknown(&app.session, sel).then_some(())?;
        Some((what, app.session.cut_face_work(sel).ok()?))
    });
    let Some((what, work)) = next else { return };
    let (tx, rx) = channel();
    let find = move || {
        // The mesh it is drawn as is made here too.
        if let Ok(face) = work.run()
            && let Some(sheet) = face.sheet_ready()
        {
            sheet.mesh();
        }
        let _ = tx.send(());
    };
    #[cfg(not(target_arch = "wasm32"))]
    if solidcraft_engine::kernel::kernel_thread("cut face").spawn(find).is_err() {
        app.cut_faces.gave_up = Some(what);
        return;
    }
    #[cfg(target_arch = "wasm32")]
    find();
    app.cut_faces.job = Some((what, rx));
    ctx.request_repaint_after(std::time::Duration::from_millis(30));
}

/// The cut face under the pointer offers its edges and corners from now on.
fn offer_borders(app: &mut SolveApp) {
    let Some(sel) = hovered(app).filter(|sel| known(&app.session, sel).is_some()) else { return };
    if app.cut_faces.found.iter().any(|x| app.session.same_cut_face(x, &sel)) {
        return;
    }
    let SolveApp { cut_faces, session, .. } = app;
    cut_faces.found.retain(|x| !matches!(session.cut_face_ready(x), Some(Err(_))));
    if cut_faces.found.len() >= OFFERED {
        cut_faces.found.remove(0);
    }
    cut_faces.found.push(sel);
    app.viewport.last_pick = None;
}

/// Whether a cut face among `items` is still being looked for ([`poll`]): measured now, it would
/// be cut on the window thread.
pub(crate) fn awaited(app: &SolveApp, items: &[Sel]) -> bool {
    app.cut_faces.gave_up.is_none() && items.iter().any(|x| app.session.cut_face_ready(x).is_none())
}

/// A second click on a cut face takes it out again, also when it came before the face was found and
/// so before both were known to be on one: such picks go now, in pairs.
fn settle(app: &mut SolveApp) {
    let settled = |items: &[Sel]| {
        let mut kept: Vec<Sel> = Vec::new();
        for x in items {
            match kept.iter().position(|y| matches!(x, Sel::CutFace { .. }) && app.session.same_cut_face(x, y)) {
                Some(first) => drop(kept.remove(first)),
                None => kept.push(x.clone()),
            }
        }
        (kept.len() < items.len()).then_some(kept)
    };
    let selection = settled(&app.session.selection);
    let inputs: Vec<_> = app.dialog.iter().flat_map(|d| &d.inputs).map(|i| settled(&i.items)).collect();
    if let Some(kept) = selection {
        app.session.selection = kept;
    }
    for (input, kept) in app.dialog.iter_mut().flat_map(|d| &mut d.inputs).zip(inputs) {
        if let Some(kept) = kept {
            input.items = kept;
        }
    }
}

/// Let go of what the open window has picked of a cut whose plane moved or went, as the session
/// does with the selection.
fn let_go_moved(app: &mut SolveApp) {
    let now = app.session.section_cuts();
    let scopes = app.session.section_scopes.clone();
    let Some((uid, before, scoped)) = app.cut_faces.cuts.replace((app.session.uid, now.clone(), scopes.clone())) else { return };
    if uid != app.session.uid || (before == now && scoped == scopes) {
        return;
    }
    for input in app.dialog.iter_mut().flat_map(|d| &mut d.inputs) {
        input.items.retain(|x| !solidcraft_engine::cut_face::let_go(x, &before, &now, &scopes));
    }
}

fn drop_gone(app: &mut SolveApp) {
    let mut why = None;
    let gone: Vec<Sel> = picked(app)
        .filter(|sel| match app.session.cut_face_ready(sel) {
            Some(Err(e)) => {
                why.get_or_insert(e);
                true
            }
            _ => false,
        })
        .cloned()
        .collect();
    let Some(why) = why else { return };
    app.session.selection.retain(|x| !gone.contains(x));
    for input in app.dialog.iter_mut().flat_map(|d| &mut d.inputs) {
        input.items.retain(|x| !gone.contains(x));
    }
    app.set_status(why, false);
}

/// Light a cut face, its fill and its outline, or an edge of one: exactly on the section's plane,
/// where neither the section clips them nor the cut's own fill covers them.
pub(crate) fn light(sc: &mut GpuScene, app: &SolveApp, sel: &Sel, fill: Color32, edge: Color32) {
    let Some((face, mesh)) = known(&app.session, sel) else { return };
    // The section's other planes clip it as they clip its body.
    let body = sel.cut().map_or("", |(body, ..)| body);
    let skip = solidcraft_engine::section_clip_skip(&crate::viewport::section_scopes(app), &crate::viewport::section_planes(app), body);
    let palette = Arc::make_mut(&mut sc.palette);
    let [fill, edge] = [fill, edge].map(|c| palette.intern_scoped(crate::viewport::c4(c), 0, skip));
    let mut draw = |line: &[Vec3], width: f32| {
        for pair in line.windows(2) {
            sc.line(pair[0].to_f32(), pair[1].to_f32(), edge, width, false);
        }
    };
    if let Sel::CutEdge { point, .. } = sel {
        // A script's pick may be anywhere on the edge.
        let clicked = (0..mesh.edges.len()).find(|i| middle(&mesh, *i) == *point);
        let Some(picked) = clicked.or_else(|| face.edge_at(*point).map(|(i, _)| i)) else { return };
        for i in mesh.circular_rim(picked).into_iter().chain([picked]) {
            mesh.edges.get(i).into_iter().for_each(|line| draw(line, 3.0));
        }
        return;
    }
    mesh.edges.iter().for_each(|line| draw(line, 2.0));
    crate::viewport::mesh_faces(&mesh, |_| true, |_, p, _| sc.trans_tri(p, [0.0; 3], fill));
}

/// Why the active input doesn't take what a section cuts: `None` when it does, or takes nothing of
/// the model.
fn refusal(d: &Dialog) -> Option<&'static str> {
    let takes = |a: Accept| d.active_input().is_some_and(|i| i.accept & a != 0);
    if takes(CUT_FACES) {
        None
    } else if takes(FACES | PLANAR_FACES) {
        Some(NO_MODEL_FACE)
    } else {
        takes(EDGES | VERTICES).then_some(NO_MODEL_EDGE)
    }
}

/// A click that picked nothing on a cut face, in a window that waits for a face or an edge of the
/// model: say why the cut isn't one. A click beside the cut takes that back.
pub(crate) fn refuse_click(app: &SolveApp, d: &mut Dialog, proj: &Proj, at: Pos2) {
    if let Some(why) = refusal(d).filter(|_| crate::view_pick::section_cap_point(app, proj, at).is_some()) {
        d.pick_refused = Some(why);
    } else {
        d.pick_refused = d.pick_refused.filter(|why| !refused(why));
    }
}

/// Whether the note `why` is about something of a cut. It stays while a value field has the
/// keyboard, as the first one has from the start in many windows.
pub(crate) fn refused(why: &str) -> bool {
    why == NO_MODEL_FACE || why == NO_MODEL_EDGE
}

/// A window opened with something of a cut selected that it can't take says so.
pub(crate) fn refuse_selected(d: &mut Dialog, selected: &[Sel]) {
    let taken = |s: &Sel| d.inputs.iter().any(|i| i.items.contains(s));
    let Some(cut) = selected.iter().find(|s| s.cut().is_some() && !taken(s)) else { return };
    let face = matches!(cut, Sel::CutFace { .. });
    if let Some(why) = refusal(d) {
        d.pick_refused = Some(if face { why } else { NO_MODEL_EDGE });
    }
}
