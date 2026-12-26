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
use solidcraft_engine::{SectionPlane, Sel, Session};

use crate::SolveApp;
use crate::dialogs::{Dialog, Kind};
use crate::gpu::GpuScene;
use crate::selection::{CUT_FACES, FACES, PLANAR_FACES};
use crate::viewport::{Hit, Proj, section_show};

/// Why a tool that needs a face of the model doesn't take a cut face.
const NO_MODEL_FACE: &str = "cut_face.no_model_face";

/// Finding cut faces off the window thread, one body at a time.
#[derive(Default)]
pub struct Finder {
    job: Option<(Sought, Receiver<()>)>,
    /// A search that ended without an answer isn't started again while the design stays the same.
    gave_up: Option<Sought>,
    /// The session last seen and what its section cut with, to let go of what an open window has
    /// picked of a cut that moved.
    cuts: Option<(u64, Vec<SectionPlane>)>,
}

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
    let point = section_show::on_own_plane(app, *plane, point);
    let face = Some(lit(app, &Sel::CutFace { body: body.clone(), plane: plane.id, point })).filter(|f| *f != 0);
    Some(Hit::CutFace { body, plane: plane.id, point, face })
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

/// Where a cut is made in the design: what the section cuts with, and where the parts show, which a
/// preview or a drag moves.
#[derive(Clone, Debug, PartialEq)]
pub struct CutBy {
    planes: Vec<SectionPlane>,
    moves: [BTreeMap<u64, Mat>; 2],
    poses: Option<Vec<PlacedPose>>,
}

/// What cuts the cut faces among `items`, or nothing without such an item, which the section
/// leaves as it is. A measurement of `items` holds while this stays the same.
pub(crate) fn cut_by(s: &Session, items: &[Sel]) -> Option<CutBy> {
    items.iter().any(|x| matches!(x, Sel::CutFace { .. })).then(|| CutBy {
        planes: s.section_face_walls(),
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

/// Every cut face picked: in the selection, and in the open window's inputs.
fn picked(app: &SolveApp) -> impl Iterator<Item = &Sel> {
    let inputs = app.dialog.iter().flat_map(|d| &d.inputs).flat_map(|i| &i.items);
    app.session.selection.iter().chain(inputs).filter(|s| matches!(s, Sel::CutFace { .. }))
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
    let chips = || crate::agent_chat::chip_cuts(app);
    app.session.keep_cut_faces(picked(app).count() + chips().count());
    let sought = |sel: &Sel| match sel {
        Sel::CutFace { body, plane, .. } => Some(Sought { uid: app.session.uid, revision: app.session.revision, body: body.clone(), plane: *plane }),
        _ => None,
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
    if std::thread::Builder::new().name("cut face".into()).spawn(find).is_err() {
        app.cut_faces.gave_up = Some(what);
        return;
    }
    #[cfg(target_arch = "wasm32")]
    find();
    app.cut_faces.job = Some((what, rx));
    ctx.request_repaint_after(std::time::Duration::from_millis(30));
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
    let now = app.session.section_face_walls();
    let Some((uid, before)) = app.cut_faces.cuts.replace((app.session.uid, now.clone())) else { return };
    if uid != app.session.uid || before == now {
        return;
    }
    for input in app.dialog.iter_mut().flat_map(|d| &mut d.inputs) {
        input.items.retain(|x| !solidcraft_engine::cut_face::let_go(x, &before, &now));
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

/// Light a cut face: its fill and its outline, exactly on the section's plane, where neither the
/// section clips them nor the cut's own fill covers them. A cut face shown alone is lit on its
/// other side as well, which covers the plane from behind.
pub(crate) fn light(sc: &mut GpuScene, app: &SolveApp, sel: &Sel, fill: Color32, edge: Color32) {
    let Some((_, mesh)) = known(&app.session, sel) else { return };
    let fill = sc.color(crate::viewport::c4(fill));
    let edge = sc.color(crate::viewport::c4(edge));
    let behind = if let Sel::CutFace { plane, .. } = sel { section_show::behind(app, *plane) } else { None };
    let other_side = behind.map(|by| crate::viewport::carried_mesh(Some(by), mesh.clone()));
    for mesh in std::iter::once(mesh).chain(other_side) {
        crate::viewport::mesh_faces(&mesh, |_| true, |_, p, _| sc.trans_tri(p, [0.0; 3], fill));
        for line in &mesh.edges {
            for pair in line.windows(2) {
                sc.line(pair[0].to_f32(), pair[1].to_f32(), edge, 2.0, false);
            }
        }
    }
}

/// Whether an input takes faces of the model, and no cut face.
fn wants_model_face(d: &Dialog) -> bool {
    d.active_input().is_some_and(|i| i.accept & (FACES | PLANAR_FACES) != 0 && i.accept & CUT_FACES == 0)
}

/// A click that picked nothing on a cut face, in a window that waits for a face of the model: say
/// why the cut face isn't one. A click beside the cut takes that back.
pub(crate) fn refuse_click(app: &SolveApp, d: &mut Dialog, proj: &Proj, at: Pos2) {
    if wants_model_face(d) && crate::view_pick::section_cap_point(app, proj, at).is_some() {
        d.pick_refused = Some(NO_MODEL_FACE);
    } else {
        d.pick_refused = d.pick_refused.filter(|why| !refused(why));
    }
}

/// Whether the note `why` is about something of a cut. It stays while a value field has the
/// keyboard, as the first one has from the start in many windows.
pub(crate) fn refused(why: &str) -> bool {
    why == NO_MODEL_FACE
}

/// A window opened with a cut face selected that it can't take says so.
pub(crate) fn refuse_selected(d: &mut Dialog, selected: &[Sel]) {
    let cut = |s: &Sel| matches!(s, Sel::CutFace { .. });
    if selected.iter().any(cut) && wants_model_face(d) && !d.inputs.iter().any(|i| i.items.iter().any(cut)) {
        d.pick_refused = Some(NO_MODEL_FACE);
    }
}
