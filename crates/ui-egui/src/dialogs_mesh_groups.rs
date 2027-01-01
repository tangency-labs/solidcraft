//! Convert Mesh's face groups (#37829): the triangles behind each face the Reconstruct method makes, shown
//! on the mesh where it stands, and changed there before the solid is built. The groups come from the fit
//! that OK builds the solid from (`solidcraft_doc::mesh_reconstruct`), worked out beside the window.
//!
//! A click picks a triangle and grows it over the mesh; a brush or a window takes those under it. All of
//! them read the mesh itself, never the triangles the view draws.

use std::collections::BTreeSet;
use std::hash::{Hash as _, Hasher as _};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

use cad_geom::retained_triangle::triangle_unit_normal;
use cad_geom::triangle_groups;
use cad_values::Vec3;
use egui::{Color32, Event, PointerButton, Pos2, Rect, Stroke};
use serde_json::{Value, json};
use solidcraft_engine::doc::expr::Kind as Quantity;
use solidcraft_engine::doc::mesh_reconstruct::groups::{FaceGroup, Grow, State, Surface};
use solidcraft_engine::doc::mesh_reconstruct::{MESH_CHANGED, MeshReading, read_mesh, runs};
use solidcraft_engine::doc::{IDENTITY, Mat, MeshGroupAs, MeshGroupEdit, MeshGroups, MeshIdentity, apply_point, mat_inverse};
use solidcraft_engine::geom::{Aabb3, Mesh, MeshIndex};
use solidcraft_engine::{Sel, kernel::FaceKind};
use solidcraft_theme::Tokens;

use crate::SolveApp;
use crate::dialogs::tool_body::ToolBody;
use crate::dialogs::{Dialog, Kind};
use crate::gpu::GpuScene;
use crate::tool_form::Field;
use crate::ui_kit::{DetailKey, Details};
use crate::viewport::Proj;
use solidcraft_ui_intent::form::{Control, ResultGroup, ResultRow, ResultSeverity};

/// Convert Mesh's Reconstruct in [`crate::dialogs::MESH_CONVERT_METHODS`].
const RECONSTRUCT: usize = 1;
/// Most groups listed and numbered in the view; the note under the list says how many more there are.
const LISTED: usize = 200;
/// Most selected triangles asked whether they show, for the count of those that do not.
const COUNTED: usize = 50_000;
/// A deviation below this (mm) is the rounding of the mesh's corners, and is not marked in the view.
const ROUNDING: f64 = 1e-4;
/// Most places tried for a group's number, for one that shows.
const PLACES: usize = 8;
/// A brush's reach on the screen (points).
const BRUSH: f32 = 12.0;

/// How a selection is made, in the order of the Select row.
const CLICK: usize = 0;
const PAINT: usize = 1;

/// How far a click grows, in the order of the Grow row.
const GROW_ANGLE: usize = 2;
const GROW_DISTANCE: usize = 3;

/// What the Make row offers, in its order.
const MAKES: [MeshGroupAs; 7] =
    [MeshGroupAs::Fit, MeshGroupAs::Plane, MeshGroupAs::Cylinder, MeshGroupAs::Cone, MeshGroupAs::Sphere, MeshGroupAs::Torus, MeshGroupAs::Facets];

/// What the dialog holds of the groups.
#[derive(Clone, Debug)]
pub(crate) struct Draft {
    edits: Vec<MeshGroupEdit>,
    /// The mesh the edits are of.
    of: Option<MeshIdentity>,
    /// An edit asked for: kept once the mesh is fitted with it, dropped when that is refused.
    trial: Option<MeshGroupEdit>,
    /// OK, or Apply (true), pressed while an edit was still being fitted ([`hold_ok`]).
    ok_waiting: Option<bool>,
    /// The section is open: the groups are fitted and shown.
    pub(crate) open: bool,
    pub(crate) by: usize,
    pub(crate) grow: usize,
    /// Picks are taken from the selection instead of added to it.
    pub(crate) remove: usize,
    pub(crate) through: bool,
    pub(crate) angle: String,
    distance: String,
    pub(crate) makes: usize,
    pub(crate) selected: BTreeSet<u32>,
    /// Selected triangles that do not show from the camera it was counted for.
    pub(crate) hidden: Option<(u64, usize)>,
    /// The points a brush went over, or a window's first corner and its last.
    trail: Vec<Pos2>,
    /// The tile the trail began in: it is that view's alone, as others look at the mesh from elsewhere.
    trail_in: Option<u64>,
    shown: Option<Arc<Shown>>,
    /// Why the last fit or edit was refused, with the fit's key.
    pub(crate) refused: Option<(u64, String)>,
    /// What the last edit came to.
    changed: Option<String>,
    fitting: Option<Arc<Fitting>>,
    /// Counts what is drawn anew.
    drawn: u64,
}

impl Default for Draft {
    fn default() -> Self {
        Self {
            edits: Vec::new(),
            of: None,
            trial: None,
            ok_waiting: None,
            open: false,
            by: CLICK,
            grow: 0,
            remove: 0,
            through: false,
            angle: "10".into(),
            distance: String::new(),
            makes: 0,
            selected: BTreeSet::new(),
            hidden: None,
            trail: Vec::new(),
            trail_in: None,
            shown: None,
            refused: None,
            changed: None,
            fitting: None,
            drawn: 0,
        }
    }
}

/// A fitted mesh as it is shown and picked, in its own component's coordinates.
struct Shown {
    /// What it was fitted from ([`Wanted::key`]).
    key: u64,
    reading: Arc<MeshReading>,
    mesh: Mesh,
    index: MeshIndex,
    /// The group each triangle is in, if any.
    group_of: Vec<Option<u32>>,
    /// Each group's place in the colours: none like a neighbour's.
    colours: Vec<usize>,
    /// Where each group can carry its number, the best place first: a triangle and its middle.
    numbers: Vec<Vec<(u32, Vec3)>>,
    /// The edges between groups.
    borders: Vec<[Vec3; 2]>,
    of: MeshIdentity,
    /// The edits are of another mesh than this one, which is shown without them.
    stale: bool,
}

impl std::fmt::Debug for Shown {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Shown").field("key", &self.key).finish_non_exhaustive()
    }
}

/// A fit beside the window. Dropping the last hold on it stops it.
#[derive(Debug)]
struct Fitting {
    key: u64,
    job: Arc<Job>,
}

#[derive(Debug, Default)]
struct Job {
    stop: AtomicBool,
    done: Mutex<Option<Result<Shown, String>>>,
}

impl Drop for Fitting {
    fn drop(&mut self) {
        self.job.stop.store(true, Ordering::Relaxed);
    }
}

impl solidcraft_kernel::watch::Watch for Job {
    fn cancelled(&self) -> bool {
        self.stop.load(Ordering::Relaxed)
    }
    fn progress(&self, _: &'static str, _: usize, _: usize) {}
}

/// What a fit is made from.
struct Wanted {
    body: solidcraft_kernel::Body,
    tolerance: f64,
    repair: bool,
    edits: Vec<MeshGroupEdit>,
    of: Option<MeshIdentity>,
    key: u64,
}

impl Draft {
    /// The draft of a saved conversion's groups.
    pub(crate) fn of_feature(groups: Option<&MeshGroups>) -> Self {
        let Some(groups) = groups else { return Self::default() };
        Self { edits: groups.edits.clone(), of: Some(groups.mesh.clone()), open: true, ..Self::default() }
    }

    /// The command's `groups`, or none without edits.
    pub(crate) fn params(&self) -> Option<Value> {
        if self.edits.is_empty() {
            return None;
        }
        let mut groups = json!({"edits": self.edits});
        if let Some(mesh) = &self.of {
            groups["mesh"] = json!(mesh);
        }
        Some(groups)
    }

    fn forget_edits(&mut self) {
        self.edits.clear();
        self.of = None;
        self.trial = None;
        self.refused = None;
        self.changed = None;
        self.selected.clear();
        self.drawn += 1;
    }

    /// Ask for a group of the selected triangles.
    pub(crate) fn make(&mut self) {
        let triangles: Vec<u32> = self.selected.iter().copied().collect();
        self.trial = Some(MeshGroupEdit { runs: runs(&triangles), wanted: MAKES.get(self.makes).copied().unwrap_or(MeshGroupAs::Fit) });
        self.refused = None;
        self.changed = None;
    }

    /// Why the edit asked for, if any, is not made. The groups stay as they were.
    fn refuse_trial(&mut self, why: String) -> Result<(), String> {
        if self.trial.take().is_none() {
            return Err(why);
        }
        self.ok_waiting = None;
        self.refused = Some((0, why));
        Ok(())
    }

    /// Put `triangles` into the selection, or take them out of it.
    fn take(&mut self, triangles: impl IntoIterator<Item = u32>) {
        for t in triangles {
            if self.remove == 1 {
                self.selected.remove(&t);
            } else {
                self.selected.insert(t);
            }
        }
        self.drawn += 1;
        self.changed = None;
    }
}

#[cfg(test)]
impl Draft {
    /// Whether nothing is being fitted: the groups are shown, or refused.
    pub(crate) fn is_settled(&self) -> bool {
        self.fitting.is_none() && self.trial.is_none() && (self.shown.is_some() || self.refused.is_some())
    }

    /// A sign for what each group becomes: `F` fitted, `#` left as facets, `?` unresolved.
    pub(crate) fn states(&self) -> String {
        let groups = self.shown.iter().flat_map(|s| &s.reading.groups().groups);
        let sign = |g: &FaceGroup| match g.state {
            State::Fitted => 'F',
            State::Faceted => '#',
            State::Unresolved => '?',
        };
        groups.map(sign).collect()
    }

    /// Each group's triangles and the place of its colour.
    pub(crate) fn coloured(&self) -> Vec<(Vec<u32>, usize)> {
        let shown = self.shown.iter();
        shown.flat_map(|s| s.reading.groups().groups.iter().zip(&s.colours).map(|(g, c)| (g.members.clone(), *c))).collect()
    }

    /// Whether the groups changed by hand are of another mesh than the one shown.
    pub(crate) fn is_stale(&self) -> bool {
        self.shown.as_ref().is_some_and(|s| s.stale)
    }

    pub(crate) fn triangles(&self) -> usize {
        self.shown.as_ref().map_or(0, |s| s.group_of.len())
    }
}

/// The dialog's mesh body, as the view names it.
fn body_of(d: &Dialog) -> Option<&str> {
    match crate::dialogs::sels(d, 0).first() {
        Some(Sel::Body { name }) => Some(name),
        _ => None,
    }
}

/// Whether an edit the dialog's command would take is still being fitted.
fn pending(d: &Dialog) -> bool {
    matches!(d.kind, Kind::MeshConvert { method: RECONSTRUCT, .. }) && d.mesh_groups.trial.is_some()
}

/// OK while an edit is still being fitted: it applies once the edit is in, and the dialog stays open with the
/// refusal when no surface holds it. Returns whether OK applies now (`again`: Apply, which keeps the dialog open).
pub(crate) fn hold_ok(d: &mut Dialog, ok: bool, again: &mut bool, cancel: bool) -> bool {
    if cancel {
        d.mesh_groups.ok_waiting = None;
        return ok;
    }
    if pending(d) {
        if ok {
            d.mesh_groups.ok_waiting = Some(*again);
        }
        return false;
    }
    if let Some(waiting) = d.mesh_groups.ok_waiting.take() {
        *again = waiting;
        return true;
    }
    ok
}

/// Whether the dialog shows its groups.
fn shows(d: &Dialog) -> bool {
    matches!(d.kind, Kind::MeshConvert { method: RECONSTRUCT, .. }) && d.mesh_groups.open && !d.collapsed && body_of(d).is_some()
}

/// Whether clicks and drags in the view select triangles.
pub(crate) fn picking(app: &SolveApp) -> bool {
    app.dialog.as_ref().is_some_and(|d| shows(d) && d.mesh_groups.shown.is_some())
}

/// The body the dialog converts, with where it stands.
fn source(app: &SolveApp, d: &Dialog) -> Option<(solidcraft_kernel::Body, Mat)> {
    let name = body_of(d)?;
    // A conversion being edited has replaced the mesh it was made from.
    let state = match d.editing {
        Some((id, _)) => app.session.model.state_before(id),
        None => app.session.model.state(),
    };
    let own = |n: &str| state.body(n).filter(|b| b.body.is_mesh()).map(|b| b.body.clone());
    let frames = app.session.doc.body_frames_with_source(&state);
    let at = frames.iter().position(|(world, ..)| world == name).or_else(|| frames.iter().position(|(_, definition, ..)| definition == name));
    match at.and_then(|at| frames.into_iter().nth(at)) {
        Some((_, definition, .., frame)) => Some((own(&definition)?, frame)),
        None => Some((own(name)?, IDENTITY)),
    }
}

/// What the dialog's values ask to be fitted.
fn wanted(app: &SolveApp, d: &Dialog) -> Result<Wanted, String> {
    let Kind::MeshConvert { tolerance, repair, .. } = &d.kind else { return Err(String::new()) };
    let (body, _) = source(app, d).ok_or_else(|| tr!("mesh_groups.pick_mesh").to_owned())?;
    let tolerance = crate::length_input::eval(&app.session.doc, tolerance, Quantity::Length).map_err(|e| e.to_string())?;
    let draft = &d.mesh_groups;
    let mut edits = draft.edits.clone();
    edits.extend(draft.trial.clone());
    let mut key = std::collections::hash_map::DefaultHasher::new();
    if let Some((positions, triangles)) = body.triangle_mesh() {
        // The mesh's storage tells it from another; its content is digested by the fit.
        (positions.as_ptr() as usize, positions.len(), triangles.as_ptr() as usize, triangles.len()).hash(&mut key);
    }
    (tolerance.to_bits(), repair).hash(&mut key);
    for edit in &edits {
        (&edit.runs, edit.wanted as u8).hash(&mut key);
    }
    Ok(Wanted { body, tolerance, repair: *repair, edits, of: draft.of.clone(), key: key.finish() })
}

/// The mesh fitted as `wanted` says, ready to be shown.
fn fit(wanted: &Wanted) -> Result<Shown, String> {
    let (positions, triangles) = wanted.body.triangle_mesh().ok_or_else(|| tr!("mesh_groups.pick_mesh").to_owned())?;
    let now = MeshIdentity::converted(positions, triangles, wanted.repair).map_err(|e| e.to_string())?;
    let stale = !wanted.edits.is_empty() && wanted.of.as_ref().is_some_and(|of| !of.is_of(&now));
    let edits = if stale { &[][..] } else { &wanted.edits };
    let reading = read_mesh(positions, triangles, wanted.tolerance, wanted.repair, edits).map_err(|e| e.to_string())?;
    Ok(shown(wanted.key, reading, now, stale))
}

fn shown(key: u64, reading: Arc<MeshReading>, of: MeshIdentity, stale: bool) -> Shown {
    let (positions, triangles) = reading.mesh();
    // Each triangle its own face, so that what a ray meets first is told by its number.
    let tri_face = (0u32..).take(triangles.len()).collect();
    let mesh = Mesh { positions: positions.to_vec(), triangles: triangles.to_vec(), tri_face, ..Default::default() };
    let index = MeshIndex::triangles_only(&mesh);
    let groups = &reading.groups().groups;
    let mut group_of = vec![None; triangles.len()];
    for (g, group) in (0u32..).zip(groups) {
        for &t in &group.members {
            if let Some(of) = group_of.get_mut(t as usize) {
                *of = Some(g);
            }
        }
    }
    let colours = coloured(groups, None);
    let numbers = groups.iter().take(LISTED).map(|g| triangle_groups::places(positions, triangles, &g.members, PLACES)).collect();
    let borders = triangle_groups::borders(positions, triangles, &group_of);
    Shown { key, mesh, index, group_of, colours, numbers, borders, of, stale, reading }
}

/// A colour for each group none of its neighbours has. A group keeps the one its first triangle had
/// `before`, and the new ones take what is left.
fn coloured(groups: &[FaceGroup], before: Option<&Shown>) -> Vec<usize> {
    let mut colours: Vec<Option<usize>> = vec![None; groups.len()];
    let near =
        |colours: &[Option<usize>], group: &FaceGroup| -> BTreeSet<usize> { group.borders.iter().filter_map(|b| *colours.get(b.group)?).collect() };
    for (at, group) in groups.iter().enumerate() {
        let had = before.and_then(|b| {
            let of = b.group_of.get(*group.members.first()? as usize).copied()??;
            b.colours.get(of as usize).copied()
        });
        let keeps = had.filter(|c| !near(&colours, group).contains(c));
        if let Some(own) = colours.get_mut(at) {
            *own = keeps;
        }
    }
    for (at, group) in groups.iter().enumerate() {
        let taken = near(&colours, group);
        if let Some(own) = colours.get_mut(at).filter(|own| own.is_none()) {
            // Starting where the group's number points, so that far groups differ too.
            let from = at % COLOURS;
            *own = (0..COLOURS).map(|k| (from + k) % COLOURS).find(|c| !taken.contains(c)).or(Some(from));
        }
    }
    colours.into_iter().flatten().collect()
}

fn corners(mesh: &Mesh, t: u32) -> Option<[Vec3; 3]> {
    triangle_groups::corners(&mesh.positions, mesh.triangle_indices(), t)
}

/// The colours groups are drawn in: those the Surface Types view tells kinds of face apart by, which the
/// colour vision modes are checked for.
const COLOURS: usize = 7;

fn colour(t: &Tokens, at: usize) -> Color32 {
    let distinct = (0..FaceKind::ALL.len()).filter_map(|k| solidcraft_theme::kernel_kind(&t.kernel_kinds, k));
    let mut seen: Vec<Color32> = Vec::new();
    for c in distinct {
        if !seen.contains(&c) {
            seen.push(c);
        }
    }
    seen.get(at % seen.len().max(1)).copied().unwrap_or(t.body)
}

/// Start, stop and take up the fit the dialog asks for, and draw the groups in place of the mesh. Whether
/// they are shown: the preview is theirs then.
pub(crate) fn preview(app: &mut SolveApp, ctx: &egui::Context) -> bool {
    let Some(mut d) = app.dialog.take() else { return false };
    let on = shows(&d);
    // An edit asked for is fitted to its end also with the section closed: OK waits for it.
    if on || pending(&d) {
        follow(app, &mut d, ctx);
    } else {
        d.mesh_groups.fitting = None;
    }
    if !on {
        d.mesh_groups.trail.clear();
    }
    let drawn = on && draw(app, &d);
    app.dialog = Some(d);
    drawn
}

fn follow(app: &SolveApp, d: &mut Dialog, ctx: &egui::Context) {
    let wanted = match wanted(app, d) {
        Ok(wanted) => wanted,
        Err(why) => {
            d.mesh_groups.fitting = None;
            if let Err(why) = d.mesh_groups.refuse_trial(why) {
                d.mesh_groups.refused = Some((0, why));
            }
            return;
        }
    };
    let draft = &mut d.mesh_groups;
    let key = wanted.key;
    if draft.shown.as_ref().is_some_and(|s| s.key == key) || draft.refused.as_ref().is_some_and(|(k, _)| *k == key) {
        draft.fitting = None;
        return;
    }
    if draft.fitting.as_ref().is_none_or(|f| f.key != key) {
        let job = Arc::new(Job::default());
        let (theirs, repaint) = (job.clone(), ctx.clone());
        let work = move || {
            let made = solidcraft_kernel::watch::watching(theirs.clone(), || fit(&wanted));
            *theirs.done.lock().unwrap_or_else(PoisonError::into_inner) = Some(made);
            repaint.request_repaint();
        };
        #[cfg(not(target_arch = "wasm32"))]
        if let Err(e) = crate::worker::spawn_with_main_stack("mesh face groups", work) {
            if let Err(why) = draft.refuse_trial(e.to_string()) {
                draft.refused = Some((key, why));
            }
            return;
        }
        #[cfg(target_arch = "wasm32")]
        work();
        draft.fitting = Some(Arc::new(Fitting { key, job }));
    }
    let made = draft.fitting.as_ref().and_then(|f| f.job.done.lock().unwrap_or_else(PoisonError::into_inner).take());
    let Some(made) = made else {
        ctx.request_repaint_after(std::time::Duration::from_millis(100));
        return;
    };
    draft.fitting = None;
    draft.drawn += 1;
    match made {
        Ok(mut shown) => {
            let same = draft.shown.as_ref().is_some_and(|s| s.of == shown.of);
            if let Some(edit) = draft.trial.take() {
                draft.changed = Some(change(draft.shown.as_deref(), &shown, &edit));
                draft.edits.push(edit);
                draft.selected.clear();
            } else if !same {
                draft.selected.clear();
            }
            if !shown.stale {
                draft.of = Some(shown.of.clone());
            }
            draft.refused = None;
            // The groups an edit leaves alone keep their colours.
            shown.colours = coloured(&shown.reading.groups().groups, draft.shown.as_deref());
            draft.shown = Some(Arc::new(shown));
        }
        // An edit that is refused is not kept, and the groups stay as they were.
        Err(why) => {
            if let Err(why) = draft.refuse_trial(why) {
                draft.shown = None;
                draft.refused = Some((key, why));
            }
        }
    }
}

/// What `edit` changed, as the note under the list says it: the faces it made or left and the edges the
/// group made shares with others.
fn change(before: Option<&Shown>, after: &Shown, edit: &MeshGroupEdit) -> String {
    let groups = &after.reading.groups().groups;
    let first = edit.runs.iter().map(|r| r[0]).min();
    let at = first.and_then(|t| after.group_of.get(t as usize).copied().flatten());
    let Some(made) = at.and_then(|g| groups.get(g as usize)) else { return String::new() };
    let edges: usize = made.borders.iter().map(|b| b.edges).sum();
    let near = made.borders.iter().map(|b| (b.group + 1).to_string()).collect::<Vec<_>>().join(", ");
    let unresolved = |s: &Shown| s.reading.groups().groups.iter().filter(|g| g.state == State::Unresolved).count();
    let number = (at.unwrap_or(0) + 1).to_string();
    let count = |s: &Shown| s.reading.groups().groups.len().to_string();
    let was = before.map_or_else(|| count(after), count);
    let mut note = tr!("mesh_groups.changed", number = &number, edges = &edges.to_string(), near = &near, was = &was, now = &count(after));
    let lost = unresolved(after).saturating_sub(before.map_or(0, unresolved));
    if lost > 0 {
        note = format!("{note} {}", tr!("mesh_groups.changed_unresolved", count = &lost.to_string()));
    }
    note
}

/// Draw the groups in place of the mesh body, each in a colour its neighbours do not have; facets and
/// unresolved groups with their triangles' edges, and the selection in its own colour.
fn draw(app: &mut SolveApp, d: &Dialog) -> bool {
    let Some((name, shown)) = body_of(d).zip(d.mesh_groups.shown.as_ref()) else { return false };
    let Some((_, frame)) = source(app, d) else { return false };
    let mut key = std::collections::hash_map::DefaultHasher::new();
    "solidcraft-mesh-groups".hash(&mut key);
    (shown.key, d.mesh_groups.drawn, d.opened, name, frame.map(|r| r.map(f64::to_bits))).hash(&mut key);
    (solidcraft_theme::is_dark(), solidcraft_theme::vision()).hash(&mut key);
    let key = key.finish();
    if app.preview.shows_groups(key) {
        return true;
    }
    let t = Tokens::get();
    let mut scene = GpuScene::default();
    let colours: Vec<_> = (0..COLOURS).map(|k| scene.color(colour(&t, k).to_array())).collect();
    let selected = scene.color(t.sel_face.to_array());
    let left_out = scene.color(t.form_error.to_array());
    let edge = scene.color(t.body_edge.to_array());
    let mut bounds = Aabb3::EMPTY;
    let groups = &shown.reading.groups().groups;
    for (ti, of) in (0u32..).zip(&shown.group_of) {
        let Some(at) = corners(&shown.mesh, ti).map(|c| c.map(|p| apply_point(&frame, p))) else { continue };
        let normal = triangle_unit_normal(at).unwrap_or(Vec3::Z);
        let group = of.and_then(|g| groups.get(g as usize));
        let own = of.and_then(|g| colours.get(*shown.colours.get(g as usize)?)).copied();
        let c = if d.mesh_groups.selected.contains(&ti) { selected } else { own.unwrap_or(left_out) };
        for p in at {
            scene.tri(p.to_f32(), normal.to_f32(), c);
            bounds.add(p);
        }
        // Triangles' own edges say what is no smooth face, and what is selected, without the colour.
        if group.is_none_or(|g| g.state != State::Fitted) || d.mesh_groups.selected.contains(&ti) {
            for (p, q) in [(at[0], at[1]), (at[1], at[2]), (at[2], at[0])] {
                scene.lifted_line(p.to_f32(), q.to_f32(), if group.is_some() { edge } else { left_out }, 0.8, [normal.to_f32(); 2]);
            }
        }
    }
    for side in &shown.borders {
        let [p, q] = side.map(|p| apply_point(&frame, p).to_f32());
        scene.lifted_line(p, q, edge, 1.6, [[0.0; 3]; 2]);
    }
    app.preview.show_groups(key, scene, bounds, name.to_owned(), app.session.revision);
    true
}

/// Why the engine refuses a group, in the interface language.
fn said(why: &str) -> String {
    crate::i18n::tr_engine_error(why.strip_prefix("invalid input: ").unwrap_or(why))
}

/// How far a mesh is off its surface: small beside the lengths of a part, so to three figures.
fn deviation(app: &SolveApp, mm: f64) -> String {
    let (scale, unit) = crate::prefs::unit_scale(&app.session.doc.units);
    let value = mm * scale;
    let places = [100.0, 10.0, 1.0, 0.1, 0.01, 0.001, 0.0001].iter().position(|least| value.abs() >= *least);
    // Less is rounding, not a deviation.
    places.map_or_else(|| format!("0 {unit}"), |places| format!("{value:.places$} {unit}"))
}

/// The kind of a group's surface, with its size, as the list says it.
fn surface_label(app: &SolveApp, group: &FaceGroup) -> String {
    let mm = |v: f64| crate::prefs::show_mm(app, v, 1);
    match group.surface {
        _ if group.state == State::Faceted => tr!("mesh_groups.facets").to_owned(),
        None => tr!("mesh_groups.facets").to_owned(),
        Some(Surface::Plane { .. }) => tr!("ui.kernel_kind_plane").to_owned(),
        Some(Surface::Cylinder { radius, .. }) => format!("{} ⌀{}", tr!("ui.kernel_kind_cylinder"), mm(2.0 * radius)),
        Some(Surface::Cone { half_angle, .. }) => format!("{} {:.1}°", tr!("ui.kernel_kind_cone"), 2.0 * half_angle.to_degrees()),
        Some(Surface::Sphere { radius, .. }) => format!("{} ⌀{}", tr!("ui.kernel_kind_sphere"), mm(2.0 * radius)),
        Some(Surface::Torus { major, minor, .. }) => format!("{} ⌀{} · R{}", tr!("ui.kernel_kind_torus"), mm(2.0 * major), mm(minor)),
    }
}

/// A group's number, with a sign for what it becomes: the view and the list say it without its colour.
fn number(at: usize, state: State) -> String {
    match state {
        State::Fitted => (at + 1).to_string(),
        State::Faceted => format!("# {}", at + 1),
        State::Unresolved => format!("? {}", at + 1),
    }
}

/// What the view's signs and colours say, with how many groups or triangles there are of each.
pub(crate) fn legend(app: &SolveApp) -> Option<Details> {
    let d = app.dialog.as_ref().filter(|d| shows(d))?;
    let found = d.mesh_groups.shown.as_ref()?.reading.groups();
    let t = Tokens::get();
    let of = |state: State| found.groups.iter().filter(|g| g.state == state).count();
    let left_out = found.excluded.len() + found.unassigned.len();
    let key = [
        (t.body, false, format!("1  {}", tr!("mesh_groups.fitted")), of(State::Fitted)),
        (t.body, true, format!("#  {}", tr!("mesh_groups.faceted")), of(State::Faceted)),
        (t.warning, true, format!("?  {}", tr!("mesh_groups.unresolved")), of(State::Unresolved)),
        (t.form_error, true, tr!("mesh_groups.left_out").to_owned(), left_out),
        (t.sel_face, false, tr!("mesh_groups.selection").to_owned(), d.mesh_groups.selected.len()),
    ];
    let key = key.into_iter().filter(|(.., count)| *count > 0).map(|(colour, pattern, label, count)| DetailKey {
        colour,
        pattern,
        label,
        value: count.to_string(),
        numeric: true,
        pattern_colour: None,
    });
    Some(Details { caption: Some(tr!("mesh_groups.title").to_owned()), key: key.collect(), ..Default::default() })
}

fn state_label(state: State) -> &'static str {
    match state {
        State::Fitted => tr!("mesh_groups.fitted"),
        State::Faceted => tr!("mesh_groups.faceted"),
        State::Unresolved => tr!("mesh_groups.unresolved"),
    }
}

/// The dialog's Face groups section.
pub(crate) fn fields(host: &mut impl ToolBody, app: &mut SolveApp, d: &mut Dialog) {
    if !matches!(d.kind, Kind::MeshConvert { method: RECONSTRUCT, .. }) {
        return;
    }
    // Groups changed by hand are shown when their conversion is edited.
    let open = host.expanded("mesh_groups", tr!("mesh_groups.title"), d.mesh_groups.open);
    d.mesh_groups.open = open;
    if !open {
        return;
    }
    if body_of(d).is_none() {
        host.show([Field::hint("mesh_groups_pick", tr!("mesh_groups.pick_mesh"))]);
        return;
    }
    if d.mesh_groups.fitting.is_some() || (d.mesh_groups.shown.is_none() && d.mesh_groups.refused.is_none()) {
        host.show([Field::status("mesh_groups_fitting", tr!("mesh_groups.fitting"))]);
    }
    let shown = d.mesh_groups.shown.clone();
    if let Some(shown) = &shown {
        select(host, d);
        list(host, app, d, shown);
    }
    let draft = &mut d.mesh_groups;
    if let Some((_, why)) = &draft.refused {
        host.note([Field::warning("mesh_groups_refused", &said(why))]);
    } else if let Some(changed) = draft.changed.as_deref().filter(|c| !c.is_empty()) {
        host.note([Field::hint("mesh_groups_changed", changed)]);
    }
    if draft.edits.is_empty() {
        return;
    }
    let (mut undo, mut reset) = (false, false);
    let stale = shown.is_some_and(|s| s.stale);
    host.show([Field::control(
        "mesh_groups_edits",
        Control::Actions {
            buttons: vec![
                ("mesh_groups_undo", tr!("mesh_groups.undo"), !stale, &mut undo),
                ("mesh_groups_reset", tr!("mesh_groups.reset"), true, &mut reset),
            ],
        },
    )]);
    if reset {
        draft.forget_edits();
    } else if undo {
        draft.edits.pop();
        draft.changed = None;
        draft.refused = None;
    }
}

/// The groups, each with its number, surface, state and largest deviation. A row picks its group.
fn list(host: &mut impl ToolBody, app: &mut SolveApp, d: &mut Dialog, shown: &Shown) {
    let found = shown.reading.groups();
    if shown.stale {
        host.show([Field::warning("mesh_groups_stale", &said(MESH_CHANGED))]);
    }
    let row = |(at, g): (usize, &FaceGroup)| ResultRow {
        label: format!("{}  {}", number(at, g.state), surface_label(app, g)),
        value: g.deviation.map_or_else(|| state_label(g.state).to_owned(), |off| deviation(app, off.max)),
        help: {
            let (count, area) = (g.members.len().to_string(), format!("{:.1} mm²", g.area));
            tr!("mesh_groups.row_tip", count = &count, area = &area, state = state_label(g.state))
        },
        note: g
            .deviation
            .filter(|off| off.middles > 2.0 * shown.reading.tolerance())
            .map(|off| tr!("mesh_groups.coarse", off = &deviation(app, off.middles))),
        severity: (g.state == State::Unresolved).then_some(ResultSeverity::Warning),
        pick: Some(at),
    };
    let rows = found.groups.iter().enumerate().take(LISTED).map(row).collect();
    // The group whose triangles are the selection.
    let held = d.mesh_groups.selected.first().and_then(|&t| shown.group_of.get(t as usize).copied().flatten()).map(|g| g as usize);
    let whole = |g: &FaceGroup| g.members.len() == d.mesh_groups.selected.len() && g.members.iter().all(|t| d.mesh_groups.selected.contains(t));
    let before = held.filter(|&g| found.groups.get(g).is_some_and(whole));
    let mut picked = before;
    let groups = vec![ResultGroup { key: "groups".into(), label: tr!("mesh_groups.list").to_owned(), rows, ..Default::default() }];
    host.show([Field::control(
        "mesh_groups_list",
        Control::Results {
            id: "mesh_groups_list",
            columns: [tr!("mesh_groups.surface"), tr!("mesh_groups.deviation")],
            groups,
            picked: Some(&mut picked),
            reveal: None,
        },
    )]);
    if picked != before
        && let Some(group) = picked.and_then(|g| found.groups.get(g))
    {
        d.mesh_groups.selected.clear();
        d.mesh_groups.selected.extend(&group.members);
        d.mesh_groups.drawn += 1;
    }
    for (id, text) in [
        ("mesh_groups_more", (found.groups.len() > LISTED).then(|| tr!("mesh_groups.more", count = &(found.groups.len() - LISTED).to_string()))),
        ("mesh_groups_excluded", (!found.excluded.is_empty()).then(|| tr!("mesh_groups.excluded", count = &found.excluded.len().to_string()))),
        (
            "mesh_groups_unassigned",
            (!found.unassigned.is_empty()).then(|| tr!("mesh_groups.unassigned", count = &found.unassigned.len().to_string())),
        ),
        ("mesh_groups_refusal", shown.reading.refusal().map(|why| said(&why))),
    ] {
        if let Some(text) = text {
            host.show([if id == "mesh_groups_refusal" { Field::warning(id, &text) } else { Field::hint(id, &text) }]);
        }
    }
    let worst = found.worst().and_then(|g| found.groups.get(g)?.deviation).filter(|off| off.max > ROUNDING);
    let mut go = false;
    host.show([
        Field::action("mesh_groups_worst", tr!("mesh_groups.go_to_worst"), worst.is_some(), &mut go).with_help(tr!("mesh_groups.go_to_worst_tip"))
    ]);
    if go && let Some(off) = worst {
        go_to(app, d, shown, off.triangle, off.at);
    }
}

/// Frame the corner `at` of triangle `t` where the dialog's body stands.
fn go_to(app: &mut SolveApp, d: &Dialog, shown: &Shown, t: u32, at: [f64; 3]) {
    let Some((_, frame)) = source(app, d) else { return };
    let at = Vec3::new(at[0], at[1], at[2]);
    let reach = triangle_groups::surroundings(&shown.mesh.positions, shown.mesh.triangle_indices(), t, at);
    let centre = apply_point(&frame, at);
    let mut near = Aabb3::EMPTY;
    let corner = Vec3::new(reach, reach, reach);
    near.add(centre - corner);
    near.add(centre + corner);
    app.fit_bounds(near);
}

/// How triangles are selected, and what becomes of those selected.
fn select(host: &mut impl ToolBody, d: &mut Dialog) {
    let draft = &mut d.mesh_groups;
    let bys = [tr!("mesh_groups.by_click"), tr!("mesh_groups.by_brush"), tr!("mesh_groups.by_window")];
    let grows = [
        tr!("mesh_groups.grow_none"),
        tr!("mesh_groups.grow_connected"),
        tr!("mesh_groups.grow_angle"),
        tr!("mesh_groups.grow_distance"),
        tr!("mesh_groups.grow_group"),
    ];
    let does = [tr!("mesh_groups.add"), tr!("mesh_groups.remove")];
    host.show([Field::segments("mesh_groups_by", tr!("mesh_groups.select"), &mut draft.by, &bys, &[])]);
    if draft.by == CLICK {
        host.show([Field::choice("mesh_groups_grow", tr!("mesh_groups.grow"), &mut draft.grow, &grows).with_help(tr!("mesh_groups.grow_tip"))]);
        if draft.grow == GROW_ANGLE {
            host.show([Field::expr("mesh_groups_angle", tr!("mesh_groups.angle"), &mut draft.angle, "")
                .with_quantity(solidcraft_ui_intent::form::Quantity::Angle)]);
        } else if draft.grow == GROW_DISTANCE {
            host.show([Field::expr("mesh_groups_distance", tr!("mesh_groups.distance"), &mut draft.distance, tr!("mesh_groups.distance_hint"))]);
        }
    }
    host.show([Field::segments("mesh_groups_do", tr!("mesh_groups.picks"), &mut draft.remove, &does, &[])]);
    if draft.by != CLICK {
        host.show([Field::toggle("mesh_groups_through", tr!("mesh_groups.through"), &mut draft.through).with_help(tr!("mesh_groups.through_tip"))]);
    }
    let count = draft.selected.len();
    let text = match draft.hidden {
        _ if count == 0 => tr!("mesh_groups.none_selected").to_owned(),
        Some((_, hidden)) if hidden > 0 => tr!("mesh_groups.selected_hidden", count = &count.to_string(), hidden = &hidden.to_string()),
        _ => tr!("mesh_groups.selected", count = &count.to_string()),
    };
    host.show([Field::status("mesh_groups_selected", &text)]);
    let makes = [
        tr!("mesh_groups.make_fit"),
        tr!("ui.kernel_kind_plane"),
        tr!("ui.kernel_kind_cylinder"),
        tr!("ui.kernel_kind_cone"),
        tr!("ui.kernel_kind_sphere"),
        tr!("ui.kernel_kind_torus"),
        tr!("mesh_groups.facets"),
    ];
    host.show([Field::choice("mesh_groups_make", tr!("mesh_groups.make"), &mut draft.makes, &makes).with_help(tr!("mesh_groups.make_tip"))]);
    let ready = count > 0 && draft.fitting.is_none() && draft.shown.as_ref().is_some_and(|s| !s.stale);
    let (mut make, mut clear) = (false, false);
    host.show([Field::control(
        "mesh_groups_actions",
        Control::Actions {
            buttons: vec![
                ("mesh_groups_apply", tr!("mesh_groups.apply"), ready, &mut make),
                ("mesh_groups_clear", tr!("mesh_groups.clear"), count > 0, &mut clear),
            ],
        },
    )]);
    if clear {
        draft.selected.clear();
        draft.drawn += 1;
    } else if make {
        draft.make();
    }
}

/// Where the mesh is met first along the line of sight through `at`, in the mesh's own coordinates.
fn met(shown: &Shown, inverse: &Mat, proj: &Proj, at: Pos2) -> Option<u32> {
    let (from, along) = proj.ray(at);
    let origin = apply_point(inverse, from);
    let direction = apply_point(inverse, from + along) - origin;
    shown.index.face_hit(&shown.mesh, origin, direction)?.1
}

/// Where the middle of triangle `t` is on the screen.
fn middle_at(shown: &Shown, frame: &Mat, proj: &Proj, t: u32) -> Option<Pos2> {
    proj.to_screen(apply_point(frame, triangle_groups::middle(corners(&shown.mesh, t)?)))
}

/// Whether the middle of triangle `t` shows, with nothing of the mesh before it.
fn in_sight(shown: &Shown, frame: &Mat, inverse: &Mat, proj: &Proj, t: u32) -> bool {
    middle_at(shown, frame, proj, t).is_some_and(|p| met(shown, inverse, proj, p) == Some(t))
}

/// The triangles whose middle `over` takes on the screen, those that show unless `through`.
fn under(shown: &Shown, frame: &Mat, inverse: &Mat, proj: &Proj, through: bool, over: impl Fn(Pos2) -> bool) -> Vec<u32> {
    let count = u32::try_from(shown.group_of.len()).unwrap_or(u32::MAX);
    let on = (0..count).filter_map(|t| Some((t, middle_at(shown, frame, proj, t)?)));
    on.filter(|(t, p)| over(*p) && (through || met(shown, inverse, proj, *p) == Some(*t))).map(|(t, _)| t).collect()
}

/// Take a click, a brush stroke or a window drawn in the view while the groups are shown.
pub(crate) fn input(app: &mut SolveApp, ui: &egui::Ui, proj: &Proj, inside: bool, navigating: bool) {
    let Some(mut d) = app.dialog.take() else { return };
    if let Some(shown) = d.mesh_groups.shown.clone().filter(|_| shows(&d))
        && let Some((_, frame)) = source(app, &d)
        && let Some(inverse) = mat_inverse(&frame)
    {
        let doc = &app.session.doc;
        // Angles are evaluated in radians, and a selection grows by degrees.
        let angle = crate::length_input::eval(doc, &d.mesh_groups.angle, Quantity::Angle).unwrap_or(0.0).to_degrees();
        let distance = crate::length_input::eval(doc, &d.mesh_groups.distance, Quantity::Length).unwrap_or_else(|_| shown.reading.tolerance());
        let (view, card) = (app.viewport.tile, app.viewport.card);
        let draft = &mut d.mesh_groups;
        // Every view hears every event: a stroke is the view's it began in, whichever is drawn first.
        if navigating {
            if draft.trail_in == view {
                draft.trail.clear();
            }
        } else {
            for event in ui.input(|i| i.events.clone()) {
                match event {
                    Event::PointerButton { pos, button: PointerButton::Primary, pressed: true, .. }
                        if inside && proj.rect.contains(pos) && !crate::shell::covered(app, pos) =>
                    {
                        draft.trail = vec![pos];
                        draft.trail_in = view;
                    }
                    Event::PointerMoved(pos) if !draft.trail.is_empty() && draft.trail_in == view => {
                        if draft.by == PAINT {
                            stroke_to(&mut draft.trail, pos);
                        } else {
                            draft.trail.truncate(1);
                            draft.trail.push(pos);
                        }
                    }
                    Event::PointerButton { pos, button: PointerButton::Primary, pressed: false, .. }
                        if !draft.trail.is_empty() && draft.trail_in == view =>
                    {
                        let trail = std::mem::take(&mut draft.trail);
                        let first = trail.first().copied().unwrap_or(pos);
                        let taken = if draft.by == CLICK {
                            let by = match draft.grow {
                                0 => None,
                                1 => Some(Grow::Connected),
                                GROW_ANGLE => Some(Grow::Angle(angle)),
                                GROW_DISTANCE => Some(Grow::Tolerance(distance)),
                                _ => Some(Grow::Group),
                            };
                            let hit = met(&shown, &inverse, proj, first).filter(|_| first.distance_sq(pos) < 36.0);
                            hit.map(|t| by.map_or_else(|| vec![t], |by| shown.reading.grown(t, by))).unwrap_or_default()
                        } else if draft.by == PAINT {
                            under(&shown, &frame, &inverse, proj, draft.through, |p| trail.iter().any(|q| q.distance_sq(p) <= BRUSH * BRUSH))
                        } else {
                            let window = Rect::from_two_pos(first, pos);
                            under(&shown, &frame, &inverse, proj, draft.through, |p| window.contains(p))
                        };
                        draft.take(taken.iter().copied());
                        if draft.by != CLICK {
                            // Hidden triangles stay as they were where the stroke leaves them.
                            let reached = |t| draft.through || in_sight(&shown, &frame, &inverse, proj, t);
                            shown.reading.without_strays(&mut draft.selected, &taken, reached);
                        }
                    }
                    Event::PointerGone | Event::WindowFocused(false) => draft.trail.clear(),
                    _ => {}
                }
            }
        }
        // Of several views the focused one says what is hidden.
        if draft.trail.is_empty() && !card {
            count_hidden(draft, &shown, &frame, &inverse, proj);
        }
    }
    app.dialog = Some(d);
}

/// The points of a stroke up to `to`, close enough for the brush to leave no gap.
fn stroke_to(trail: &mut Vec<Pos2>, to: Pos2) {
    let from = trail.last().copied().unwrap_or(to);
    let steps = ((to - from).length() / (BRUSH / 2.0)).ceil().clamp(1.0, 1000.0) as usize;
    trail.extend((1..=steps).map(|k| from + (to - from) * (k as f32 / steps as f32)));
}

/// Count the selected triangles something of the mesh hides from the camera, once for each view of them.
fn count_hidden(draft: &mut Draft, shown: &Shown, frame: &Mat, inverse: &Mat, proj: &Proj) {
    if draft.selected.is_empty() || draft.selected.len() > COUNTED {
        draft.hidden = None;
        return;
    }
    let mut key = std::collections::hash_map::DefaultHasher::new();
    (draft.drawn, shown.key).hash(&mut key);
    proj.vp.0.iter().flatten().for_each(|v| v.to_bits().hash(&mut key));
    let key = key.finish();
    if draft.hidden.is_some_and(|(k, _)| k == key) {
        return;
    }
    let seen = draft.selected.iter().filter(|&&t| in_sight(shown, frame, inverse, proj, t)).count();
    draft.hidden = Some((key, draft.selected.len() - seen));
}

/// The groups' numbers over the view, the place of the largest deviation, and the brush or window drawn.
pub(crate) fn overlay(app: &SolveApp, ui: &egui::Ui, painter: &egui::Painter, proj: &Proj, d: &Dialog) {
    let Some(shown) = d.mesh_groups.shown.as_ref().filter(|_| shows(d)) else { return };
    let Some((_, frame)) = source(app, d) else { return };
    let Some(inverse) = mat_inverse(&frame) else { return };
    let t = Tokens::view();
    let groups = shown.reading.groups();
    let text = |at: Pos2, text: String| {
        let galley = painter.layout_no_wrap(text, egui::TextStyle::Small.resolve(ui.style()), t.text);
        let rect = Rect::from_center_size(at, galley.size() + egui::vec2(8.0, 4.0));
        painter.rect(rect, t.radius_sm.saturating_sub(1), t.overlay, t.control_border_stroke(t.border), egui::StrokeKind::Inside);
        painter.galley(rect.min + egui::vec2(4.0, 2.0), galley, t.text);
    };
    for ((at, group), places) in groups.groups.iter().enumerate().zip(&shown.numbers) {
        // Only on a triangle that shows: a number seen through the part would name the face before it.
        let place = places.iter().find_map(|(triangle, middle)| {
            let p = proj.to_screen(apply_point(&frame, *middle)).filter(|p| proj.rect.contains(*p))?;
            (met(shown, &inverse, proj, p) == Some(*triangle)).then_some(p)
        });
        if let Some(p) = place {
            text(p, number(at, group.state));
        }
    }
    if let Some(off) = groups.worst().and_then(|g| groups.groups.get(g)?.deviation).filter(|off| off.max > ROUNDING)
        && let Some(p) = proj.to_screen(apply_point(&frame, Vec3::new(off.at[0], off.at[1], off.at[2])))
    {
        painter.circle_stroke(p, 7.0, Stroke::new(3.0, t.overlay));
        painter.circle_stroke(p, 7.0, Stroke::new(1.5, t.text));
        text(p + egui::vec2(0.0, 18.0), deviation(app, off.max));
    }
    let ink = Stroke::new(1.5, t.accent);
    let trail = if d.mesh_groups.trail_in == app.viewport.tile { d.mesh_groups.trail.as_slice() } else { &[] };
    match (d.mesh_groups.by, trail) {
        (PAINT, trail) => {
            for p in trail {
                painter.circle_filled(*p, BRUSH, t.accent.gamma_multiply(0.15));
            }
            if let Some(p) = ui.input(|i| i.pointer.hover_pos()).filter(|p| proj.rect.contains(*p) && !crate::shell::covered(app, *p)) {
                painter.circle_stroke(p, BRUSH, ink);
            }
        }
        (CLICK, _) => {}
        (_, [first, .., last]) => {
            painter.rect_stroke(Rect::from_two_pos(*first, *last), 0.0, ink, egui::StrokeKind::Middle);
        }
        _ => {}
    }
}
