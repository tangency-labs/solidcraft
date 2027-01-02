//! A design that has just opened shows its parts as they are meshed (#3053).
//!
//! Opening hands the design to the window once its timeline is evaluated (or taken from its
//! file) and placed; the display meshes are made afterwards, off the UI thread. Until they all
//! are, the viewport draws the bodies already meshed ([`shown_world`]), so the first parts show
//! within moments and the window stays responsive while the rest come in. The first placement of
//! every part is meshed first: its other placements are drawn from that mesh. The view is framed from
//! the bodies' outlines meanwhile, and framed again from the meshes when they are all made, unless
//! the camera was moved in between. Editing the design meanwhile meshes the new world instead.
//!
//! The picture lists the bodies in the order they were meshed, and is kept once complete until
//! the design changes: the viewport's scene keeps the blocks it built for the bodies already
//! shown and builds only the new ones, and finishing does not build the whole scene again. It is
//! remade at most every [`REFRESH`] seconds, and less often while a remake takes longer.
//!
//! Display only: commands, picking of what is drawn and exports read the session's world as ever.

use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use solidcraft_engine::doc::{BodyList, ModelBody, ModelState};

use crate::SolveApp;
use crate::viewport::ShadedEdges;

/// How often a growing picture is remade at most (s).
const REFRESH: f64 = 0.25;
/// A remake waits this many times as long as the last scene build took, so remakes take at most
/// a small share of the window thread.
const REFRESH_SHARE: f64 = 6.0;

pub(crate) struct Meshing {
    /// The world being meshed (the session's when it started).
    world: Arc<ModelState>,
    /// The bodies of `world` whose display (mesh, and plans when drawn from them) is made, in
    /// the order they were made.
    ready: Arc<Mutex<Vec<usize>>>,
    done: Arc<AtomicUsize>,
    /// All are meshed and framed: the picture is kept until the design changes.
    complete: bool,
    stop: Arc<AtomicBool>,
    /// The picture so far: the bodies shown, and how many were ready when it was made.
    shown: Option<(usize, Arc<ModelState>)>,
    shown_at: f64,
    /// The camera the outline framing left (a refit at the end only replaces that one).
    framed: Option<crate::Camera>,
    /// Draw the design's Home picture when all is meshed.
    remember: Option<String>,
    /// When it started, and whether the first bodies have been shown (`SOLIDCRAFT_PROFILE_OPEN`).
    began: Option<f64>,
    first_shown: bool,
    /// The parts placed more than once, made ahead for the scenes that draw them as instances.
    parts: crate::viewport::WarmedParts,
    /// What the viewport drew with when it started ([`Caps`]): a viewport that changes (its GPU
    /// pipelines ready after the design opened) meshes again for the new one.
    caps: Caps,
}

/// What a viewport draws bodies from, which the meshing makes ahead: display plans (`plans`),
/// shared vertices (`shared`, a GPU viewport), instances' shared edges (`edges`) and the display
/// quality (`quality`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Caps {
    plans: bool,
    shared: bool,
    edges: bool,
    quality: solidcraft_engine::doc::display_quality::DisplayQuality,
}

impl Caps {
    fn of(app: &SolveApp) -> Caps {
        let gpu = app.viewport.gpu;
        Caps {
            plans: gpu.is_some_and(|g| g.tess),
            shared: gpu.is_some(),
            edges: gpu.is_some_and(|g| g.edges),
            quality: crate::prefs::drawn_quality(app),
        }
    }
}

/// Whether `b` already has the display geometry the viewport draws at quality `q`.
fn body_ready(b: &ModelBody, q: solidcraft_engine::doc::display_quality::DisplayQuality) -> bool {
    use solidcraft_engine::doc::display_quality::DisplayQuality;
    if q == DisplayQuality::Normal {
        b.mesh_in_place_made()
    } else {
        b.plan_mesh_in_place_made(q) && (b.plan_mesh_in_place_at(q).is_some() || b.mesh_in_place_made())
    }
}

impl Meshing {
    /// `plans`: the bodies are drawn from their display plans; `shared`: large meshes and parts
    /// placed more than once are drawn from shared vertices (a GPU viewport), made here too, with
    /// the parts' shared edges when the renderer draws instances' edges (`edges`).
    fn start(world: Arc<ModelState>, caps: Caps, browser: bool, style: ShadedEdges) -> Meshing {
        Self::start_inner(world, caps, browser, false, style)
    }

    fn start_inner(world: Arc<ModelState>, caps: Caps, browser: bool, seed_ready: bool, style: ShadedEdges) -> Meshing {
        let quality = caps.quality;
        let n = world.bodies.len();
        let mut already = Vec::new();
        // The first placement of each part first: the others only move its mesh.
        let mut seen = std::collections::HashSet::new();
        let (mut first, mut rest) = (Vec::new(), Vec::new());
        for (i, b) in world.bodies.iter().enumerate() {
            if seed_ready && body_ready(b, quality) {
                already.push(i);
            } else if seen.insert(b.definition_name().to_string()) {
                first.push(i);
            } else {
                rest.push(i);
            }
        }
        first.extend(rest);
        let shown = (!already.is_empty()).then(|| {
            let st = world.with_bodies(already.iter().filter_map(|&i| world.bodies.as_slice().get(i).cloned()).collect::<BodyList>());
            (already.len(), Arc::new(st))
        });
        let seeded = already.len();
        let mut ready_vec = Vec::with_capacity(n);
        ready_vec.extend(already);
        let ready = Arc::new(Mutex::new(ready_vec));
        let (done, stop) = (Arc::new(AtomicUsize::new(seeded)), Arc::new(AtomicBool::new(false)));
        let repeated = repeated_parts(&world);
        let parts = crate::viewport::WarmedParts::new(style);
        let todo = first.clone();
        let spawned = !browser && threads() && {
            let worker_ready = ready.clone();
            let worker_done = done.clone();
            let worker_stop = stop.clone();
            let worker_parts = parts.clone();
            let spawn = if todo.len() <= 64 {
                let bodies: Vec<(usize, ModelBody)> = todo.iter().filter_map(|&i| world.bodies.get(i).cloned().map(|b| (i, b))).collect();
                solidcraft_engine::kernel::kernel_thread("open-meshing").spawn(move || {
                    solidcraft_engine::kernel::for_each_on_threads(&bodies, 16, |(i, b)| {
                        if worker_stop.load(Ordering::Acquire) {
                            return;
                        }
                        warm_index(*i, b, caps, &repeated, &worker_parts, &worker_ready, &worker_done);
                    });
                })
            } else {
                let weak_world = Arc::downgrade(&world);
                solidcraft_engine::kernel::kernel_thread("open-meshing").spawn(move || {
                    solidcraft_engine::kernel::for_each_on_threads(&todo, 16, |&i| {
                        if worker_stop.load(Ordering::Acquire) {
                            return;
                        }
                        let Some(b) = weak_world.upgrade().and_then(|w| w.bodies.get(i).cloned()) else {
                            return;
                        };
                        warm_index(i, &b, caps, &repeated, &worker_parts, &worker_ready, &worker_done);
                    });
                })
            };
            spawn.is_ok()
        };
        if !spawned && !browser {
            // No thread (the web build): the viewport meshes as it draws, as before. Every body
            // is listed ready too, or the picture stays empty with "Loading parts n/n" (#10198).
            if let Ok(mut r) = ready.lock() {
                r.extend(first);
            }
            done.store(n, Ordering::Release);
        }
        Meshing {
            world,
            ready,
            done,
            stop,
            complete: false,
            shown,
            shown_at: f64::NEG_INFINITY,
            framed: None,
            remember: None,
            began: None,
            first_shown: false,
            parts,
            caps,
        }
    }

    // The staged browser session fills the same reference cells. Only expose
    // completed placements, including copies of the same part. Keep the old
    // prefix stable for incremental scene builds.
    fn follow_browser(&mut self) {
        let Ok(mut ready) = self.ready.lock() else { return };
        if self.shown.is_none() {
            ready.clear();
        }
        let mut seen = vec![false; self.world.bodies.len()];
        for &i in ready.iter() {
            if let Some(flag) = seen.get_mut(i) {
                *flag = true;
            }
        }
        for (i, (body, seen)) in self.world.bodies.iter().zip(seen).enumerate() {
            if !seen && body.reference_ready() {
                ready.push(i);
            }
        }
        self.done.store(ready.len(), Ordering::Release);
    }

    fn finished(&self) -> bool {
        self.done.load(Ordering::Acquire) >= self.world.bodies.len()
    }
}

impl Drop for Meshing {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
    }
}

fn warm_index(
    i: usize,
    b: &ModelBody,
    caps: Caps,
    repeated: &std::collections::HashSet<usize>,
    parts: &crate::viewport::WarmedParts,
    ready: &Mutex<Vec<usize>>,
    done: &AtomicUsize,
) {
    warm(b, caps.plans, caps.shared, repeated, caps.quality);
    if caps.shared && b.placed_definition().is_some_and(|id| repeated.contains(&id)) {
        warm_part(b, parts, caps.edges, caps.quality);
    }
    if let Ok(mut r) = ready.lock() {
        r.push(i);
    }
    done.fetch_add(1, Ordering::Release);
}

/// Start meshing the session's world off the UI thread (an opened design), framing the view from
/// the bodies' outlines; `remember`: then draw the Home picture of that file.
pub(crate) fn start(app: &mut SolveApp, remember: Option<String>) {
    app.open_meshing_next = false;
    let browser = crate::file_load::browser_preview(app);
    let mut meshing = Meshing::start(session_world(&app.session), Caps::of(app), browser, ShadedEdges::of(app));
    if browser {
        meshing.follow_browser();
    }
    meshing.remember = remember;
    app.open_meshing = Some(meshing);
    app.fit_view();
    if let Some(m) = app.open_meshing.as_mut() {
        m.framed = Some(app.cam);
    }
}

/// Resume background meshing for the active session's world when it still has cold bodies (such as
/// returning to a tab whose initial meshing was interrupted or accepting a link reload), keeping
/// already-ready bodies visible and leaving the camera untouched. When `same_design` is true (a
/// reload), any in-flight `framed` and Home `remember` request carry over so the Home picture and
/// finish reframe are not lost; switching tabs (`same_design == false`) drops the other tab's.
pub(crate) fn resume_if_cold(app: &mut SolveApp, same_design: bool) {
    if app.open_meshing_next || crate::file_load::browser_preview(app) {
        return;
    }
    let world = session_world(&app.session);
    let caps = Caps::of(app);
    if app.open_meshing.as_ref().is_some_and(|m| Arc::ptr_eq(&world, &m.world) && m.caps == caps) {
        return;
    }
    let carried = same_design.then(|| app.open_meshing.as_ref().filter(|m| !m.complete).map(|m| (m.framed, m.remember.clone()))).flatten();
    if world.bodies.is_empty() || world.bodies.iter().all(|b| body_ready(b, caps.quality)) {
        if app.open_meshing.as_ref().is_some_and(|m| !Arc::ptr_eq(&world, &m.world)) {
            if let Some((framed, remember)) = carried {
                if framed == Some(app.cam) {
                    app.fit_view();
                }
                if let Some(key) = remember {
                    crate::home::remember_source(&mut app.home, &app.session, &key);
                }
            }
            app.open_meshing = None;
        }
        return;
    }
    let mut next = Meshing::start_inner(world, caps, false, true, ShadedEdges::of(app));
    if let Some((framed, remember)) = carried {
        (next.framed, next.remember) = (framed, remember);
    }
    app.open_meshing = Some(next);
}

/// Record that `app.cam` was framed from outlines while meshing is active (for example, a tab
/// opened in the background and shown for the first time), so finishing background meshing refits
/// to the meshes unless the camera moves in between.
pub(crate) fn frame_on_finish(app: &mut SolveApp) {
    if let Some(m) = app.open_meshing.as_mut().filter(|m| !m.complete) {
        m.framed = Some(app.cam);
    }
}

/// Take the camera as the one the open framed, after a fit the app itself resolved (the view is
/// framed again as the design goes in, once the layout is known): `tick` frames the meshes only
/// while the camera is still the one it framed, which is how the user taking the view over keeps
/// their own framing.
pub(crate) fn note_framed(app: &mut SolveApp) {
    if let Some(m) = app.open_meshing.as_mut().filter(|m| !m.complete && m.framed.is_some()) {
        m.framed = Some(app.cam);
    }
}

/// The camera was set for the design being meshed (its remembered view): the open no longer
/// frames the meshes when they are ready.
pub(crate) fn keep_camera(app: &mut SolveApp) {
    if let Some(m) = app.open_meshing.as_mut() {
        m.framed = None;
    }
}

/// How far the meshing is: bodies done, and of how many.
pub(crate) fn progress(app: &SolveApp) -> Option<(usize, usize)> {
    app.open_meshing.as_ref().filter(|m| !m.complete).map(|m| (m.done.load(Ordering::Acquire).min(m.world.bodies.len()), m.world.bodies.len()))
}

/// A small "Loading parts n/N" note at the foot of the viewport while bodies are being meshed:
/// a part not drawn yet can't be picked yet either, and this says why.
pub(crate) fn show(app: &mut SolveApp, ctx: &egui::Context) {
    if progress(app).is_none() {
        app.notice_frame.dismissed_meshing = None;
        return;
    }
    if app.preferences.operations_panel || crate::file_load::browser_preview(app) {
        return;
    }
    let Some(view) = app.viewport.rect else { return };
    app.record_viewport_module(ctx, "notices");
    if let Some(module) = app.ui_runtime.placement(app, "notices", None)
        && let crate::ui_intent::NodeKind::Feed { entries } = &module.root.kind
        && let Some(node) = entries.iter().find(|n| crate::ui_kit::present::notices::source(&n.id) == "meshing")
    {
        crate::ui_kit::present::notices::loading_parts(ctx, view, node);
    }
}

/// Whether bodies are still being meshed after an open.
pub(crate) fn active(app: &SolveApp) -> bool {
    app.open_meshing.as_ref().is_some_and(|m| !m.complete)
}

/// Whether the view is framed from outlines: bodies being meshed, or about to be.
pub(crate) fn framing(app: &SolveApp) -> bool {
    active(app) || app.open_meshing_next
}

/// Per frame: follow the session's world, show more as it is meshed, and frame the finished
/// picture.
pub(crate) fn tick(app: &mut SolveApp, ctx: &egui::Context) {
    let browser = crate::file_load::browser_preview(app);
    if !browser && app.open_meshing.is_none() {
        return;
    }
    let world = session_world(&app.session);
    let caps = Caps::of(app);
    if browser {
        // On returning to a preview the other tab may have finished or dropped
        // its mesher. Follow only the worker's ready cells, without reframing.
        if app.open_meshing.as_ref().is_none_or(|m| !Arc::ptr_eq(&world, &m.world) || m.caps != caps) {
            app.open_meshing = Some(Meshing::start(world.clone(), caps, true, ShadedEdges::of(app)));
        }
        if let Some(m) = app.open_meshing.as_mut() {
            m.follow_browser();
        }
    } else if let Some(m) = app.open_meshing.as_ref() {
        let changed = !Arc::ptr_eq(&world, &m.world);
        if changed && m.complete {
            // The design changed after its open: the viewport draws it as ever.
            app.open_meshing = None;
            return;
        }
        if changed || (m.caps != caps && !m.complete) {
            // The design changed (an edit, an undo), or the viewport did (its GPU pipelines ready
            // after the open started): mesh the new world for it; what is made is kept.
            let (framed, remember) = (m.framed, m.remember.clone());
            let mut next = Meshing::start(world.clone(), caps, false, ShadedEdges::of(app));
            (next.framed, next.remember) = (framed, remember);
            app.open_meshing = Some(next);
        }
    }
    let Some(m) = app.open_meshing.as_ref().filter(|m| !m.complete) else { return };
    if m.finished() && m.shown.as_ref().is_some_and(|(n, _)| *n >= m.world.bodies.len()) {
        let (framed, remember, began) = (m.framed, m.remember.clone(), m.began);
        if let Some(m) = app.open_meshing.as_mut() {
            m.complete = true;
        }
        crate::operations::ended(app, "meshing", crate::operations::Outcome::Done);
        if profiling() {
            let ms = began.map_or(0.0, |t| (ctx.input(|i| i.time) - t) * 1000.0);
            solidcraft_engine::note!("SolidCraft open meshing: all {} bodies shown after {ms:.0} ms", world.bodies.len());
        }
        // Framed from outlines and not moved since: frame the meshes.
        if framed == Some(app.cam) {
            app.fit_view();
        }
        // Start one large visible scan's triangle index ahead of the pointer. Starting
        // every scan here would let their BVH builders allocate scratch at the same time.
        #[cfg(not(target_arch = "wasm32"))]
        if let Some((scan, _)) = world
            .bodies
            .iter()
            .filter(|body| app.body_visible(&body.name))
            .filter_map(|body| body.body.triangle_mesh().map(|(_, triangles)| (body, triangles.len())))
            .max_by_key(|(_, count)| *count)
        {
            app.viewport.pick_index.prefetch(&scan.mesh_in_place().0);
        }
        crate::frame_watch::step(app, "frame the meshes");
        if let Some(key) = remember {
            crate::home::remember_source(&mut app.home, &app.session, &key);
        }
        crate::frame_watch::step(app, "home picture");
        return;
    }
    ctx.request_repaint();
}

/// The session's placed model, as every panel, pick and hover reads it. A model that cannot be
/// placed shows no placed bodies, and the viewport says why ([`placement_error`]); the session
/// keeps the failure, so it is not placed again on every read.
pub(crate) fn session_world(s: &solidcraft_engine::Session) -> Arc<ModelState> {
    s.world_state().unwrap_or_default()
}

/// [`session_world`] with the welds' beads after its bodies, display only
/// ([`solidcraft_engine::Session::drawn_world_state`]), as [`shown_world`] adds them in tests.
#[cfg(test)]
pub(crate) fn drawn_world(s: &solidcraft_engine::Session) -> Arc<ModelState> {
    s.drawn_world_state().unwrap_or_default()
}

/// Why the session's model cannot be placed, if it cannot.
pub(crate) fn placement_error(s: &solidcraft_engine::Session) -> Option<String> {
    s.world_state().err().map(|e| e.to_string())
}

/// The session's world for a reader that runs at every frame and reads only what a joint drag
/// does not move (the feature that made a face, a sketch, a dimension): while a drag is drawn by
/// moving its bodies, the world the drag began on. Asking the session then would place the drag's
/// frame, every moved body again, at every frame (#6325).
pub(crate) fn still_world(app: &SolveApp) -> std::sync::Arc<solidcraft_engine::doc::ModelState> {
    crate::viewport::joint_motions::world(app).unwrap_or_else(|| session_world(&app.session))
}

/// The model the welds' beads are shown on: an opened design's own picture once every body is in it,
/// as in [`shown_world`], so that all who ask for them ask on the same one.
pub(crate) fn beads_world(app: &SolveApp) -> Arc<ModelState> {
    let world = session_world(&app.session);
    let picture = app.open_meshing.as_ref().filter(|m| m.complete && Arc::ptr_eq(&world, &m.world)).and_then(|m| m.shown.as_ref());
    picture.map_or_else(|| world.clone(), |(_, st)| st.clone())
}

/// The world the viewport draws: while an opened design is being meshed, the bodies meshed so
/// far (the picture grows a few times a second), then all of them, in the order they came, until
/// the design changes; otherwise the session's ([`session_world`]) with the welds' beads.
pub(crate) fn shown_world(app: &SolveApp) -> Arc<ModelState> {
    // A joint drag drawn by moving its bodies shows the world it began on, they moved on the GPU.
    if let Some(w) = crate::viewport::joint_motions::world(app) {
        return w;
    }
    if let Some(w) = crate::dialogs_motion::preview_world(app) {
        return w;
    }
    let world = session_world(&app.session);
    // beads that have to be built again (the model changed under them) are built off the window
    // thread and drawn when they are ready; tests build them in place
    app.session.set_standard_bead_colour(app.preferences.weld_bead_colour);
    let beads = |w: Arc<ModelState>| {
        let of = |w| crate::hidden_welds::left_out(&app.session, w);
        // (parts shown where a drag brought them, their move waiting for the bead being built: none is asked for there)
        if crate::weld_drag::shown(app) {
            of(app.session.with_weld_beads_ahead(w))
        } else if cfg!(test) {
            of(app.session.with_weld_beads(w))
        } else {
            of(app.session.with_weld_beads_soon(w))
        }
    };
    let welded = |w: Arc<ModelState>| crate::dialogs_weld::with_preview(app, beads(w));
    let Some(m) = app.open_meshing.as_ref().filter(|m| Arc::ptr_eq(&world, &m.world)) else {
        // A tab can switch before tick restores its filter.
        return if crate::file_load::browser_preview(app) { Arc::new(ModelState::default()) } else { welded(world) };
    };
    // A weld changes no body, so an opened design keeps its picture: its beads are added to it
    // once every body is shown.
    match &m.shown {
        Some((_, st)) if m.complete => welded(st.clone()),
        Some((_, st)) => st.clone(),
        None => Arc::new(ModelState::default()),
    }
}

/// Remake the picture so far, at most every [`REFRESH`] seconds and no sooner than
/// [`REFRESH_SHARE`] times the last scene build (the bodies shown before keep their place, so the
/// viewport builds only the new ones).
pub(crate) fn refresh(app: &mut SolveApp, now: f64) {
    let browser = crate::file_load::browser_preview(app);
    let build_s = app.viewport.build_ms / 1000.0;
    let Some(m) = app.open_meshing.as_mut().filter(|m| !m.complete) else { return };
    let order: Vec<usize> = match m.ready.lock() {
        Ok(r) => r.clone(),
        Err(_) => return,
    };
    let done = order.len();
    let all = done >= m.world.bodies.len();
    // A browser worker can return many small packets between expensive
    // scene uploads. Show the first parts promptly, then group updates.
    if browser && !all && m.shown.as_ref().is_some_and(|(n, _)| *n > 0 && done.saturating_sub(*n) < m.world.bodies.len() / 4) {
        return;
    }
    let wait = REFRESH.max(build_s * REFRESH_SHARE);
    if m.shown.as_ref().is_some_and(|(n, _)| *n == done) || (now - m.shown_at < wait && !all) {
        return;
    }
    let began = *m.began.get_or_insert(now);
    // Bodies are only ever added to `order`: the picture before holds its first bodies. Where
    // nothing else holds that picture any more, the new bodies are added to it; otherwise the
    // bodies so far are copied, never the world's every body (copying the world and dropping its
    // bodies again took most of a second over the open of a design of 56 000 bodies).
    let before = m.shown.take().and_then(|(n, st)| Arc::try_unwrap(st).ok().map(|st| (n, st)));
    let st = match before {
        Some((n, mut st)) if n <= done && st.bodies.len() == n => {
            for body in order.get(n..).unwrap_or_default().iter().filter_map(|&i| m.world.bodies.as_slice().get(i)) {
                st.bodies.push_shared(body.clone());
            }
            st
        }
        _ => m.world.with_bodies(order.iter().filter_map(|&i| m.world.bodies.as_slice().get(i).cloned()).collect::<BodyList>()),
    };
    if !m.first_shown && !st.bodies.is_empty() {
        m.first_shown = true;
        if profiling() {
            solidcraft_engine::note!("SolidCraft open meshing: first {} bodies shown after {:.0} ms", st.bodies.len(), (now - began) * 1000.0);
        }
    }
    m.shown = Some((done, Arc::new(st)));
    m.shown_at = now;
}

/// The parts whose placements in `world` are drawn from one shared mesh, by
/// [`ModelBody::placed_definition`]: every placed part, also one placed once. A part drawn from a
/// plan of its own is planned and sent to the GPU again at every new place it is given, so picking
/// up or letting go an assembly of hundreds of different parts held the window (#35177); from its
/// shared mesh only the row with its place is new.
pub(crate) fn repeated_parts(world: &ModelState) -> std::collections::HashSet<usize> {
    world.bodies.iter().filter_map(ModelBody::placed_definition).collect()
}

/// Make what the viewport draws `b` from, so its first frames do not make it on the window's
/// thread: the reference mesh (a placed part's shared one), with its shared vertices for a GPU
/// viewport (`shared`), and the display plan's mesh, which a finer display quality draws (a placed
/// copy's is its definition's, made once for every copy). A body drawn from display plans
/// (`plans`) has its GPU plan made too, unless it is a placement of a part placed more than once
/// (`repeated`): those are drawn as instances of the part's triangles, never from plans of their
/// own, and each such plan is a moved copy of the part's (a large assembly placed a hundred times
/// took tens of gigabytes while it opened). `q` is the display quality the viewport draws at.
pub(crate) fn warm(
    b: &ModelBody,
    plans: bool,
    shared: bool,
    repeated: &std::collections::HashSet<usize>,
    q: solidcraft_engine::doc::display_quality::DisplayQuality,
) {
    use solidcraft_engine::doc::display_quality::DisplayQuality;
    // The plan before the mesh: at Normal quality the mesh takes it, and the body is planned once.
    if plans || q != DisplayQuality::Normal {
        b.warm_plan_in_place(q);
    }
    let (mesh, _) = b.mesh_in_place();
    // A part placed more than once has its shared vertices made with its part ([`warm_part`]).
    if shared && b.placed_definition().is_none_or(|id| !repeated.contains(&id)) {
        crate::viewport::warm_shared_tris(&mesh, b);
    }
    // Its box, which framing the view reads for every body once they are all shown: worked out
    // there, on the window thread, it moved every point of every placement (a second for a
    // hundred copies of a large assembly).
    let _ = b.mesh_bounds();
    if plans && b.placed_definition().is_none_or(|id| !repeated.contains(&id)) {
        let _ = b.gpu_plan_at(q);
    }
    if plans || q != DisplayQuality::Normal {
        let _ = b.plan_mesh_in_place_at(q);
    }
}

/// Make the part `b` places (its mesh as the viewport draws it at display quality `q`) for the
/// scenes that draw it as an instance ([`crate::viewport::warm_part`]).
fn warm_part(b: &ModelBody, parts: &crate::viewport::WarmedParts, edges: bool, q: solidcraft_engine::doc::display_quality::DisplayQuality) {
    use solidcraft_engine::doc::display_quality::DisplayQuality;
    let mesh = if q == DisplayQuality::Normal { b.mesh_in_place().0 } else { b.plan_mesh_in_place_at(q).unwrap_or_else(|| b.mesh_in_place()).0 };
    crate::viewport::warm_part(parts, &mesh, edges, Some(b));
}

/// The parts the design being opened made ahead, while it is the one shown.
pub(crate) fn warmed_parts(app: &SolveApp) -> Option<crate::viewport::WarmedParts> {
    app.open_meshing.as_ref().filter(|m| Arc::ptr_eq(&m.world, &session_world(&app.session))).map(|m| m.parts.clone())
}

/// Whether the meshes may be made on a thread of their own. The web build cannot start one; a
/// test says no to do the same ([`without_threads`]).
fn threads() -> bool {
    #[cfg(test)]
    if NO_THREADS.with(std::cell::Cell::get) {
        return false;
    }
    !cfg!(target_arch = "wasm32")
}

#[cfg(test)]
thread_local! {
    static NO_THREADS: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Show only the bodies `shown` of the world being opened (by their index in it), as the picture
/// made while the others are still being meshed.
#[cfg(test)]
pub(crate) fn show_only(app: &mut SolveApp, shown: &[usize]) {
    let Some(m) = app.open_meshing.as_mut() else { return };
    let st = m.world.with_bodies(shown.iter().filter_map(|&i| m.world.bodies.get(i).cloned()).collect::<Vec<_>>());
    m.shown = Some((shown.len(), Arc::new(st)));
}

/// Mark the bodies `ready` of the world being opened (by their index in it, in that order) as
/// the ones meshed so far, as the meshing thread does.
#[cfg(test)]
pub(crate) fn set_ready(app: &mut SolveApp, ready: &[usize]) {
    let Some(m) = app.open_meshing.as_mut() else { return };
    if let Ok(mut r) = m.ready.lock() {
        *r = ready.to_vec();
    }
}

/// Run `f` as the web build runs: meshing cannot start a thread.
#[cfg(test)]
pub(crate) fn without_threads<R>(f: impl FnOnce() -> R) -> R {
    NO_THREADS.with(|t| t.set(true));
    let r = f();
    NO_THREADS.with(|t| t.set(false));
    r
}

fn profiling() -> bool {
    solidcraft_engine::geom::env::var_os("PROFILE_OPEN").is_some()
}
