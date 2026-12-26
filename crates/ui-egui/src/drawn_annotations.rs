//! The annotations STEP files draw (#36564): their rows in the Browser's Annotations folder, and
//! which of them the view draws. What is shown is the session's
//! ([`solidcraft_engine::drawn_annotations`]) and not saved; the files are read on a worker
//! ([`tick`]), each when the first of its drawings is to be listed or shown.
//!
//! A drawing's row, while it is picked, lights the faces the file links it to, as a weld's row
//! lights its beads. They are not selected: Delete and the tools do not act on them.

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};
use std::rc::Rc;
use std::sync::{Arc, Weak};

use egui::Pos2;
use serde_json::json;
use solidcraft_engine::Sel;
use solidcraft_engine::doc::{Document, FeatureKind, ModelState};
use solidcraft_engine::drawn_annotations::{DrawnJob, DrawnList, DrawnView, NotShown, not_shown};
use solidcraft_engine::geom::Aabb3;
use solidcraft_theme::Tokens;

use crate::SolveApp;
use crate::gpu::GpuScene;
use crate::operations::Outcome;

const VISIBILITY: &str = "annotation.graphics.visibility";
/// How wide the view draws a drawing's lines, and those of the picked one, in px.
const LINE_PX: f32 = 1.4;
const PICKED_LINE_PX: f32 = 2.4;

/// The window's side of the drawings of STEP files.
#[derive(Default)]
pub struct DrawnAnnotations {
    reading: Option<Reading>,
    /// The imports whose rows are open and wait for the list of their drawings.
    listed: BTreeSet<u64>,
    /// What was looked at when nothing was left to read.
    settled: Option<(u64, usize, u64, u64)>,
    picked: Option<Picked>,
    /// The session told that some drawings are left out, being too many.
    told: Option<u64>,
}

/// A worker reading drawings.
pub(crate) struct Reading {
    job: DrawnJob,
    /// Names the operations-panel row.
    pub(crate) serial: u64,
    pub(crate) cancelled: bool,
    /// It reads drawings, not only whether a new import has any.
    pub(crate) long: bool,
    session: u64,
}

/// The drawing whose row is picked.
struct Picked {
    session: u64,
    feature: u64,
    item: u64,
    /// The faces it points to that are shown, as they are in `world` with what `hidden` stands for.
    faces: Vec<Sel>,
    world: Weak<ModelState>,
    hidden: u64,
}

/// The operations-panel row's key for `r`.
pub(crate) fn key(r: &Reading) -> String {
    format!("step_drawings:{}", r.serial)
}

/// The worker reading drawings now, if one is.
pub(crate) fn reading(app: &SolveApp) -> Option<&Reading> {
    app.drawn.reading.as_ref()
}

/// Read what is wanted and not read yet on a worker, and keep the picked drawing's faces in step
/// with the design.
pub(crate) fn tick(app: &mut SolveApp, ctx: &egui::Context) {
    keep_picked(app);
    say_when_cut(app);
    if let Some(r) = &app.drawn.reading {
        if !r.job.finished() && r.session == app.session.uid {
            ctx.request_repaint_after(std::time::Duration::from_millis(100));
            return;
        }
        if let Some(r) = app.drawn.reading.take() {
            // Another design is shown now: this one's files are read when it is shown again.
            r.job.stop();
            let done = r.job.finished() && !r.cancelled;
            crate::operations::ended(app, &key(&r), if done { Outcome::Done } else { Outcome::Cancelled });
        }
        ctx.request_repaint();
    }
    let session = &app.session;
    let now = (session.uid, Arc::as_ptr(&session.doc) as usize, session.drawn_reads(), session.drawn_key());
    if app.drawn.settled == Some(now) && app.drawn.listed.is_empty() {
        return;
    }
    let long = !app.drawn.listed.is_empty() || !session.drawn_waiting().is_empty();
    let job = session.start_drawn_job(&app.drawn.listed);
    app.drawn.listed.clear();
    app.drawn.settled = job.is_none().then_some(now);
    if let Some(job) = job {
        app.drawn.reading = Some(Reading { job, serial: crate::operations::serial(), cancelled: false, long, session: app.session.uid });
        ctx.request_repaint_after(std::time::Duration::from_millis(30));
    }
}

/// Stop waiting for what is being read: the drawings that wait for it are hidden again and the
/// rows that do fold. The file being read cannot be cut short, and is kept; no other is read.
pub(crate) fn cancel(app: &mut SolveApp) {
    // Not by the command, which is refused while a file opens or is saved.
    app.session.stop_waiting_for_drawings();
    for (_, feature) in app.session.drawn_imports() {
        if matches!(app.session.drawn_known(feature), DrawnList::Unread) {
            let row = file_key("", feature);
            app.tree.expanded.retain(|key| !key.ends_with(&row));
        }
    }
    app.drawn.listed.clear();
    if let Some(r) = &mut app.drawn.reading {
        r.cancelled = true;
        r.job.stop();
    }
}

/// Draw frames until nothing is left to read beside the window.
#[cfg(test)]
pub(crate) fn settle(h: &mut crate::scenario::Harness) {
    h.frames(2);
    while h.app.drawn.reading.is_some() {
        std::thread::sleep(std::time::Duration::from_millis(2));
        h.frames(2);
    }
}

/// The drawings the view shows, and the box around them.
struct Shown {
    session: u64,
    doc: Weak<Document>,
    world: Weak<ModelState>,
    key: u64,
    view: Rc<DrawnView>,
    bounds: Aabb3,
}

/// The rows of every STEP file that draws annotations.
struct Listed {
    session: u64,
    doc: Weak<Document>,
    reads: u64,
    key: u64,
    files: Rc<BTreeMap<u64, Vec<Rc<File>>>>,
}

thread_local! {
    static SHOWN: RefCell<Option<Shown>> = const { RefCell::new(None) };
    static LISTED: RefCell<Option<Listed>> = const { RefCell::new(None) };
}

/// What decides which bodies are hidden, besides the design.
fn hidden_key(app: &SolveApp) -> u64 {
    use std::hash::{Hash, Hasher};
    let hidden = &app.session.visibility;
    let mut h = std::collections::hash_map::DefaultHasher::new();
    (&hidden.hidden_bodies, &hidden.hidden_occurrences, &hidden.disabled_occurrences, &hidden.hidden_folders).hash(&mut h);
    app.session.active_sketch.hash(&mut h);
    h.finish()
}

/// What hides and shows drawings besides the design: 0 when none is shown.
pub(crate) fn scene_key(app: &SolveApp) -> u64 {
    use std::hash::{Hash, Hasher};
    let shown = app.session.drawn_key();
    if shown == 0 || crate::sketch_view::active_sketch(app).is_some() {
        return 0;
    }
    let mut h = std::collections::hash_map::DefaultHasher::new();
    (shown, hidden_key(app)).hash(&mut h);
    h.finish() | 1
}

/// The drawings the view shows, worked out again when the design, its places or what is hidden
/// change. `None` when it shows none.
fn shown(app: &SolveApp) -> Option<(Rc<DrawnView>, Aabb3)> {
    let key = scene_key(app);
    if key == 0 {
        return None;
    }
    let (session, doc, world) = (app.session.uid, Arc::downgrade(&app.session.doc), crate::open_meshing::shown_world(app));
    let at = Arc::downgrade(&world);
    let hit = SHOWN.with(|c| {
        let same = |s: &&Shown| s.session == session && s.key == key && s.doc.ptr_eq(&doc) && s.world.ptr_eq(&at);
        c.borrow().as_ref().filter(same).map(|s| (s.view.clone(), s.bounds))
    });
    Some(hit.unwrap_or_else(|| {
        let view = Rc::new(app.session.drawn_view_in(&world));
        let bounds = view.bounds();
        SHOWN.with(|c| *c.borrow_mut() = Some(Shown { session, doc, world: at, key, view: view.clone(), bounds }));
        (view, bounds)
    }))
}

/// The box around the drawings the view shows: they share its depth range.
pub(crate) fn bounds(app: &SolveApp) -> Aabb3 {
    shown(app).map_or(Aabb3::EMPTY, |(_, bounds)| bounds)
}

/// The shown drawings on the model, in the colour of a finished sketch.
pub(crate) fn draw(sc: &mut GpuScene, app: &SolveApp) {
    let Some((view, _)) = shown(app) else { return };
    let col = sc.color(crate::viewport::c4(Tokens::view().sketch_fixed));
    for piece in &view.pieces {
        for [a, b] in piece.segments() {
            sc.line(a.to_f32(), b.to_f32(), col, LINE_PX, false);
        }
        for corner in piece.triangles().flatten() {
            sc.trans_tri(corner.to_f32(), [0.0; 3], col);
        }
    }
}

/// The picked drawing over the model, in the colour of a selected edge.
pub(crate) fn draw_picked(sc: &mut GpuScene, app: &SolveApp) {
    let Some((picked, (view, _))) = app.drawn.picked.as_ref().zip(shown(app)) else { return };
    let col = sc.color(crate::viewport::c4(Tokens::get().sel_edge));
    for piece in view.pieces.iter().filter(|p| (p.feature, p.item) == (picked.feature, picked.item)) {
        for [a, b] in piece.segments() {
            sc.line(a.to_f32(), b.to_f32(), col, PICKED_LINE_PX, true);
        }
        for corner in piece.triangles().flatten() {
            sc.xray_tri(corner.to_f32(), [0.0; 3], col);
        }
    }
}

/// What decides how the picked drawing is lit.
pub(crate) fn picked_key(app: &SolveApp) -> Option<(u64, u64, u64)> {
    app.drawn.picked.as_ref().map(|p| (p.feature, p.item, scene_key(app)))
}

/// The faces the picked drawing points to, lit as selected ones are.
pub(crate) fn lit_faces(app: &SolveApp) -> &[Sel] {
    app.drawn.picked.as_ref().map_or(&[], |p| &p.faces)
}

/// The faces drawing `item` of import `feature` points to, where the view shows them.
fn faces_of(app: &SolveApp, feature: u64, item: u64, world: &ModelState) -> Vec<Sel> {
    let faces = app.session.drawn_faces_in(feature, item, world).into_iter();
    faces.map(|(body, index)| Sel::Face { body, index, point: cad_values::Vec3::ZERO }).collect()
}

/// Pick drawing `item` of import `feature`, as a click on its row does: whatever else was
/// selected or picked in the Browser lets go.
pub(crate) fn pick(app: &mut SolveApp, feature: u64, item: u64) {
    let _ = app.run("select.clear", json!({}));
    crate::browser::let_go_of_picks(app);
    crate::browser::let_go_of_welds(app);
    app.tree.picked_components.clear();
    app.tree.picked_timeline_groups.clear();
    crate::model_notes::select(app, None);
    let world = crate::open_meshing::shown_world(app);
    let faces = faces_of(app, feature, item, &world);
    let (world, hidden) = (Arc::downgrade(&world), hidden_key(app));
    app.drawn.picked = Some(Picked { session: app.session.uid, feature, item, faces, world, hidden });
}

/// No drawing is picked any more.
pub(crate) fn let_go(app: &mut SolveApp) {
    app.drawn.picked = None;
}

/// Let the picked drawing go once something else is selected, its design is no longer shown or its
/// import is gone, and find its faces again when the model or what is hidden changed.
fn keep_picked(app: &mut SolveApp) {
    let Some(p) = &app.drawn.picked else { return };
    let (feature, item) = (p.feature, p.item);
    let alone = p.session == app.session.uid
        && app.session.doc.feature(feature).is_some()
        && !app.session.has_selection()
        && app.viewport.notes.selected.is_none()
        && app.tree.selected_weld.is_none()
        && app.tree.picked_components.is_empty()
        && app.tree.picked_canvases.is_empty()
        && app.tree.picked_joints.is_empty()
        && app.tree.picked_links.is_empty()
        && app.tree.picked_timeline_groups.is_empty();
    if !alone {
        app.drawn.picked = None;
        return;
    }
    let world = crate::open_meshing::shown_world(app);
    let (at, hidden) = (Arc::downgrade(&world), hidden_key(app));
    if p.world.ptr_eq(&at) && p.hidden == hidden {
        return;
    }
    let faces = faces_of(app, feature, item, &world);
    if let Some(p) = &mut app.drawn.picked {
        (p.faces, p.world, p.hidden) = (faces, at, hidden);
    }
}

/// A STEP file's rows.
struct File {
    feature: u64,
    name: String,
    /// Some of its drawings are shown.
    shown: bool,
    list: List,
}

enum List {
    Unread,
    Failed(String),
    Read(Vec<Group>),
}

/// The drawings of one saved view of a file, or those in none.
struct Group {
    /// `None`: in no view.
    view: Option<String>,
    shown: bool,
    /// Whether the view can show any of them.
    any: bool,
    drawings: Vec<Line>,
}

/// One drawing's row.
struct Line {
    item: u64,
    label: String,
    shown: bool,
    why: Option<NotShown>,
}

/// The STEP files that draw annotations, by component, worked out again when the design, what is
/// read or what is shown changes.
fn files(app: &SolveApp) -> Rc<BTreeMap<u64, Vec<Rc<File>>>> {
    let (session, reads, key, doc) = (app.session.uid, app.session.drawn_reads(), app.session.drawn_key(), Arc::downgrade(&app.session.doc));
    let hit = LISTED.with(|c| {
        let same = |l: &&Listed| (l.session, l.reads, l.key) == (session, reads, key) && l.doc.ptr_eq(&doc);
        c.borrow().as_ref().filter(same).map(|l| l.files.clone())
    });
    hit.unwrap_or_else(|| {
        let mut files: BTreeMap<u64, Vec<Rc<File>>> = BTreeMap::new();
        for (component, feature) in app.session.drawn_imports() {
            if let Some(file) = file(app, feature) {
                files.entry(component).or_default().push(Rc::new(file));
            }
        }
        let files = Rc::new(files);
        LISTED.with(|c| *c.borrow_mut() = Some(Listed { session, doc, reads, key, files: files.clone() }));
        files
    })
}

/// The rows of import `feature`; `None` when it turned out to draw nothing.
fn file(app: &SolveApp, feature: u64) -> Option<File> {
    let import = app.session.doc.feature(feature)?;
    let FeatureKind::Import { file: name, .. } = &import.kind else { return None };
    let name = std::path::Path::new(name).file_name().map_or_else(|| import.name.clone(), |n| n.to_string_lossy().into_owned());
    let on = app.session.drawn_state(feature);
    let shows = |item: u64| on.is_some_and(|on| on.has(item));
    let list = match app.session.drawn_known(feature) {
        DrawnList::Unread => List::Unread,
        DrawnList::Failed(why) => List::Failed(why.to_string()),
        DrawnList::Read(read) if read.drawings.is_empty() => return None,
        DrawnList::Read(read) => {
            let mut groups: Vec<Group> = Vec::new();
            let mut at: std::collections::HashMap<Option<&str>, usize> = std::collections::HashMap::new();
            for d in &read.drawings {
                let why = not_shown(&read, d);
                let shown = why.is_none() && shows(d.item);
                let label = [&d.name, &d.kind].into_iter().find(|s| !s.trim().is_empty()).cloned().unwrap_or_else(|| format!("#{}", d.item));
                let views = d.views.iter().map(|v| Some(v.as_str())).chain(d.views.is_empty().then_some(None));
                for view in views {
                    let k = *at.entry(view).or_insert_with(|| {
                        groups.push(Group { view: view.map(str::to_string), shown: false, any: false, drawings: Vec::new() });
                        groups.len() - 1
                    });
                    let Some(group) = groups.get_mut(k) else { continue };
                    group.shown |= shown;
                    group.any |= why.is_none();
                    group.drawings.push(Line { item: d.item, label: label.clone(), shown, why });
                }
            }
            // Those in no view come last.
            groups.sort_by_key(|g| g.view.is_none());
            List::Read(groups)
        }
    };
    let shown = match &list {
        List::Read(groups) => groups.iter().any(|g| g.shown),
        _ => on.is_some(),
    };
    Some(File { feature, name, shown, list })
}

/// The Browser key of import `feature`'s row under the component's row `scope`.
fn file_key(scope: &str, feature: u64) -> String {
    format!("{scope}/step_drawings:{feature}")
}

/// Whether component `component` has STEP files that draw annotations.
pub(crate) fn any(app: &SolveApp, component: u64) -> bool {
    files(app).contains_key(&component)
}

fn show(app: &mut SolveApp, params: serde_json::Value) {
    let _ = app.run(VISIBILITY, params);
}

/// The Annotations folder of component `component` where the Browser lists it at placement
/// `path`, when its STEP files draw annotations. The folder is the component's, as in
/// [`crate::model_annotations::browser_rows`], so its eye is for every placement. Returns the menu
/// a right-click on it asks for.
pub(crate) fn placed_rows(
    app: &mut SolveApp,
    rows: &mut crate::ui_kit::browser::Rows<'_>,
    component: u64,
    path: &[u64],
    depth: usize,
    faded: bool,
) -> Option<(Pos2, crate::context_menu::Target)> {
    use crate::browser::{Row, Spec, is_open, node_row, toggle};
    if app.tree.search.on() || !any(app, component) {
        return None;
    }
    let scope = crate::browser::occurrence_key(path);
    let key = format!("{scope}/annotations");
    let start_open = crate::browser::rows_start_open(app);
    let open = is_open(app, &key, start_open);
    let folder = crate::model_annotations::folder_key(component);
    let shown = !app.session.folder_hidden(&folder);
    let r = node_row(
        rows,
        Spec { key: &key, ..Default::default() },
        Row { depth, fold: Some(open), eye: Some(shown), icon: "folder", label: "Annotations", dim: faded || !shown, ..Default::default() },
    );
    if r.eye {
        crate::browser::toggle_folder(app, &folder);
    } else if r.fold || r.clicked {
        toggle(app, &key, start_open);
    }
    if open {
        browser_rows(app, rows, component, &scope, depth + 1, faded || !shown);
    }
    r.secondary.map(|p| (p, crate::context_menu::Target::Folder { component, folder: "annotations".into(), scope }))
}

/// The rows of component `component`'s STEP files in its Annotations folder: each file with an
/// eye, its saved views with theirs, and the drawings of each. `scope`: the key of the component's
/// row they are under. `faded`: the folder is hidden.
pub(crate) fn browser_rows(app: &mut SolveApp, rows: &mut crate::ui_kit::browser::Rows<'_>, component: u64, scope: &str, depth: usize, faded: bool) {
    use crate::browser::{Row, Spec, is_open, node_row, toggle};
    let Some(files) = files(app).get(&component).cloned() else { return };
    for file in files {
        let feature = file.feature;
        let file_row = file_key(scope, feature);
        let open = is_open(app, &file_row, false);
        let label = tr!(app, "ui.drawn_annotations_file", file = &file.name);
        let r = node_row(
            rows,
            Spec { key: &file_row, ..Default::default() },
            Row {
                depth,
                fold: Some(open),
                eye: Some(file.shown),
                icon: "folder",
                label: &label,
                name: true,
                dim: faded || !file.shown,
                ..Default::default()
            },
        );
        if r.eye {
            show(app, json!({"visible": !file.shown, "feature": feature}));
        } else if r.fold || r.clicked {
            toggle(app, &file_row, false);
        }
        if !open {
            continue;
        }
        let says = |rows: &mut crate::ui_kit::browser::Rows<'_>, label: &str, tip: Option<&str>| {
            let key = format!("{file_row}/says");
            node_row(
                rows,
                Spec { key: &key, ..Default::default() },
                Row { depth: depth + 1, icon: "info", label, tip, dim: true, ..Default::default() },
            );
        };
        let groups = match &file.list {
            List::Unread => {
                app.drawn.listed.insert(feature);
                says(rows, tr!(app, "ui.drawn_annotations_reading"), None);
                continue;
            }
            List::Failed(why) => {
                says(rows, tr!(app, "ui.drawn_annotations_failed"), Some(why));
                continue;
            }
            List::Read(groups) => groups,
        };
        for (at, group) in groups.iter().enumerate() {
            let key = format!("{file_row}/{at}");
            let open = is_open(app, &key, false);
            let label = group.view.as_deref().unwrap_or_else(|| tr!(app, "ui.drawn_annotations_no_view"));
            let r = node_row(
                rows,
                Spec { key: &key, ..Default::default() },
                Row {
                    depth: depth + 1,
                    fold: Some(open),
                    eye: group.any.then_some(group.shown),
                    icon: "folder",
                    label,
                    name: group.view.is_some(),
                    dim: faded || !group.shown,
                    ..Default::default()
                },
            );
            if r.eye {
                let items: Vec<u64> = group.drawings.iter().map(|d| d.item).collect();
                show(app, json!({"visible": !group.shown, "feature": feature, "items": items}));
            } else if r.fold || r.clicked {
                toggle(app, &key, false);
            }
            if open {
                drawing_rows(app, rows, feature, &key, group, depth + 2, faded);
            }
        }
    }
}

/// One row per drawing of `group`, whose row is `group_key`, with its eye; a click picks it.
fn drawing_rows(
    app: &mut SolveApp,
    rows: &mut crate::ui_kit::browser::Rows<'_>,
    feature: u64,
    group_key: &str,
    group: &Group,
    depth: usize,
    faded: bool,
) {
    use crate::browser::{Row, Spec, node_row};
    for d in &group.drawings {
        let key = format!("{group_key}/{}", d.item);
        let tip = match d.why {
            None => tr!(app, "ui.drawn_annotations_tip"),
            Some(NotShown::PlaceOnly) => tr!(app, "ui.drawn_annotations_place_only"),
            Some(NotShown::NoPart) => tr!(app, "ui.drawn_annotations_no_part"),
        };
        let picked = app.drawn.picked.as_ref().is_some_and(|p| (p.feature, p.item) == (feature, d.item));
        let r = node_row(
            rows,
            Spec { key: &key, item: true, class: crate::browser::class::DRAWING, ..Default::default() },
            Row {
                depth,
                eye: d.why.is_none().then_some(d.shown),
                icon: "drawing_gdt",
                label: &d.label,
                name: true,
                tip: Some(tip),
                selected: picked,
                dim: faded || !d.shown,
                ..Default::default()
            },
        );
        if r.eye {
            show(app, json!({"visible": !d.shown, "feature": feature, "items": [d.item]}));
        } else if r.clicked {
            pick(app, feature, d.item);
        }
    }
}

/// Say once per design when some of the shown drawings are left out, being too many.
pub(crate) fn say_when_cut(app: &mut SolveApp) {
    let cut = shown(app).is_some_and(|(view, _)| view.cut);
    if cut && app.drawn.told != Some(app.session.uid) {
        app.drawn.told = Some(app.session.uid);
        let message = tr!(app, "ui.drawn_annotations_too_many").to_string();
        app.set_localized_status(message, true);
    }
}
