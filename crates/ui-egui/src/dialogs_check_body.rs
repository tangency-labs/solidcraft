//! Check Body (`inspect.check_body`, #39289): the answer in one line, and what was found in a list.
//! A click on a row shows its face or edge in the view.
//!
//! The command runs on a copy of the session on a thread of its own, one body at a time, so the
//! window never waits and what is found on one body is listed while the next is checked. Cancel
//! stops the kernel at its next check and keeps what was found, also on the body it was at. What
//! was not checked is listed with the reason, and the answer is then never "Sound". Nothing is
//! repaired on its own.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, Weak};

use cad_geom::det::DetMath;
use cad_values::Vec3;
use egui::Stroke;
use serde_json::{Value, json};
use solidcraft_engine::doc::progress::{Progress, watch};
use solidcraft_engine::doc::{Document, ModelBody, ModelState, display_units};
use solidcraft_engine::geom::Aabb3;
use solidcraft_engine::kernel::WeakBodyIdentity;
use solidcraft_engine::schema::check_body::{
    CANCELLED, CheckedBody, DEFAULT_TINY_MM, Finding, FindingKind, MAX_LIMIT_MM, MESH_BODY, MESH_EDGES_ONLY, MeshEdges, NotChecked, Severity,
};
use solidcraft_engine::{Sel, Session};
use solidcraft_theme::Tokens;
use solidcraft_ui_intent::NodeId;
use solidcraft_ui_intent::form::registration::{Input, Mode, Registration, Route};
use solidcraft_ui_intent::form::{ResultGroup, ResultRow, ResultSeverity};
use solidcraft_ui_text::format;

use crate::SolveApp;
use crate::dialogs::{Kind, tool_body::ToolBody};
use crate::selection::{BODIES, SelInput, SelectionExt as _};
use crate::tool_form::{Control, Field};
use crate::viewport::Proj;

const COMMAND: &str = "inspect.check_body";
/// The most rows listed; the line above the list says how many there are.
const MAX_ROWS: usize = 200;
/// The least that is framed around a finding, as a share of its body.
const CONTEXT: f64 = 0.01;

/// The groups of the list, in its order.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Group {
    Errors,
    Open,
    Crowded,
    Tiny,
    Loose,
    NotChecked,
}

impl Group {
    const ALL: [Group; 6] = [Group::Errors, Group::Open, Group::Crowded, Group::Tiny, Group::Loose, Group::NotChecked];

    fn of(finding: &Finding) -> Group {
        match (finding.severity, finding.kind) {
            (Severity::Error, _) | (_, FindingKind::Invalid | FindingKind::Crossing) => Group::Errors,
            (_, FindingKind::OpenEdge) => Group::Open,
            (_, FindingKind::CrowdedEdge) => Group::Crowded,
            (_, FindingKind::ShortEdge | FindingKind::NarrowFace) => Group::Tiny,
            (_, FindingKind::LooseEdge) => Group::Loose,
        }
    }

    /// The group's name for the list's handles.
    fn key(self) -> &'static str {
        match self {
            Group::Errors => "errors",
            Group::Open => "open",
            Group::Crowded => "crowded",
            Group::Tiny => "tiny",
            Group::Loose => "loose",
            Group::NotChecked => "not_checked",
        }
    }

    fn label(self) -> &'static str {
        match self {
            Group::Errors => tr!("check_body.group_errors"),
            Group::Open => tr!("check_body.group_open"),
            Group::Crowded => tr!("check_body.group_crowded"),
            Group::Tiny => tr!("check_body.group_tiny"),
            Group::Loose => tr!("check_body.group_loose"),
            Group::NotChecked => tr!("check_body.group_not_checked"),
        }
    }

    fn severity(self) -> ResultSeverity {
        match self {
            Group::Errors => ResultSeverity::Error,
            Group::NotChecked => ResultSeverity::Warning,
            _ => ResultSeverity::Normal,
        }
    }
}

/// A row of the list: what was found on a body, or (`found: None`) what was not checked and why.
#[derive(Clone, Debug)]
struct Row {
    body: String,
    found: Option<Finding>,
    why: String,
}

/// The answer over the bodies checked.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Answer {
    Errors(usize),
    /// No error was found, but something was not checked.
    NotFullyChecked,
    Usable(usize),
    Sound,
}

/// What the worker answers for one body.
#[derive(Debug)]
struct Reply {
    body: String,
    /// The faces and edges the body has.
    counts: Option<[usize; 2]>,
    reply: Result<Value, String>,
}

/// What the worker and the window share.
#[derive(Debug, Default)]
struct Shared {
    replies: Mutex<Vec<Reply>>,
    /// The worker ended, however it ended.
    ended: AtomicBool,
}

/// Marks the worker as ended when it is dropped, also by a panic.
struct Ends(Arc<Shared>);

impl Drop for Ends {
    fn drop(&mut self) {
        self.0.ended.store(true, Ordering::Release);
    }
}

/// Without threads (the browser, headless use) the page checks one body per frame on this copy.
struct Page {
    copy: Session,
    next: usize,
    /// The window drew that the check runs: the first body waits for that.
    announced: bool,
}

/// A running check. Dropping it stops the worker at the kernel's next check.
struct Run {
    shared: Arc<Shared>,
    progress: Arc<Progress>,
    page: Mutex<Option<Page>>,
}

impl Drop for Run {
    fn drop(&mut self) {
        self.progress.cancel();
    }
}

impl std::fmt::Debug for Run {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Run").field("shared", &self.shared).finish_non_exhaustive()
    }
}

/// A check and what it found so far.
#[derive(Clone, Debug)]
struct Report {
    /// What was asked: the picks, the field's text and the design.
    of: Vec<Sel>,
    tiny: String,
    design: Weak<Document>,
    /// The model that was checked and its bodies: what an import's own check heals takes their place
    /// without a change of the design.
    model: Weak<ModelState>,
    bodies: Vec<WeakBodyIdentity>,
    /// The bodies as they were placed: a finding's point is one of these.
    world: Weak<ModelState>,
    names: Vec<String>,
    /// When it began, which also tells its list from the one before.
    started: f64,
    /// While it runs.
    run: Option<Arc<Run>>,
    /// How many bodies were answered.
    answered: usize,
    /// The rows per [`Group::ALL`].
    groups: [Vec<Row>; 6],
    errors: usize,
    notes: usize,
    /// Totals across mesh bodies, including findings beyond the row limit.
    mesh_edges: Option<MeshEdges>,
    /// The bodies on which every check ran, with their faces and edges.
    whole: [usize; 3],
    /// The bodies with an error that Repair Part is there for.
    repairable: Vec<String>,
    /// The row picked: its place in [`Group::ALL`] and in the group.
    row: Option<(usize, usize)>,
}

#[derive(Clone, Debug)]
pub struct CheckBody {
    /// The length below which an edge or a face is listed as tiny.
    pub(crate) tiny: String,
    report: Option<Report>,
    /// The design changed under a check: its answer was dropped.
    changed: bool,
    /// The window was drawn once: bodies picked before it opened are checked then.
    opened: bool,
}

pub fn start(app: &SolveApp, id: &str) -> Option<(Kind, Vec<SelInput>)> {
    (id == COMMAND).then(|| {
        let tiny = crate::length_input::model(&app.session.doc, DEFAULT_TINY_MM);
        let kind = Kind::CheckBody(CheckBody { tiny, report: None, changed: false, opened: false });
        (kind, vec![SelInput::new("Bodies (all if none)", BODIES, true)])
    })
}

/// The length below which an edge or a face is listed as tiny.
fn limit(tiny: &mut String) -> Field<'_> {
    Field::expr("tiny", tr!("check_body.tiny"), tiny, "").with_help(tr!("check_body.tiny_help"))
}

/// The window for the command registry's check: where each of the command's inputs comes from.
pub(crate) fn registration() -> Result<Registration, String> {
    let boundary = NodeId::new(format!("dialog:{COMMAND}")).map_err(|e| e.to_string())?;
    let field = boundary.child("tiny").map_err(|e| e.to_string())?;
    let system = |parameter, reason| Input { parameter: Some(parameter), route: Route::System { reason } };
    let inputs = [
        Input { parameter: Some("tiny_mm"), route: Route::NonSpatial { field, reason: "a limit on what is listed, not a size in the model" } },
        system("bodies", "the check runs one body at a time, each given in a list"),
        system("bodies[]", "the window's own Bodies selector, or every body when none is picked"),
        system("tolerance_mm", "the window checks with the command's default"),
    ];
    let mut tiny = String::new();
    let key = NodeId::new("check").map_err(|e| e.to_string())?;
    let mode = Mode::bind(key, &boundary, &[limit(&mut tiny)], &inputs, None)?;
    Ok(Registration::Interactive { command: COMMAND, boundary, modes: vec![mode], inventory: None })
}

pub fn rows(app: &mut SolveApp, host: &mut impl ToolBody, c: &mut CheckBody, inputs: &[SelInput]) -> bool {
    let picked = inputs.first().map(|i| i.items.as_slice()).unwrap_or_default();
    let enter = host.show([limit(&mut c.tiny)]);
    // After the field, which may have changed just now: no answer is drawn beside a limit it is not
    // about.
    forget_other_checks(app, c, picked);
    if let Some(report) = &mut c.report {
        report.take_replies(app);
    }

    let tiny = tiny_mm(app, &c.tiny);
    let nothing = nothing_to_check(app, picked);
    // Bodies picked before the window opened: the check asked for is of these. On the page it
    // would hold the window up, so it waits for the button there.
    let at_once = !std::mem::replace(&mut c.opened, true) && !picked.is_empty() && app.apply_off_thread.is_some();
    let running = c.report.as_ref().and_then(|r| r.run.clone());
    let cancelling = running.as_ref().is_some_and(|r| r.progress.is_cancelled());
    if tiny.is_none() {
        host.show([Field::error_status("check_body_tiny", tr!("check_body.tiny_range"))]);
    } else if nothing {
        host.show([Field::hint("check_body_none", tr!("check_body.no_bodies"))]);
    }
    if c.changed && c.report.is_none() {
        host.show([Field::hint("check_body_changed", tr!("check_body.changed"))]);
    }
    let label = if running.is_some() {
        tr!("ui.cancel")
    } else if c.changed || c.report.is_some() {
        tr!("check_body.check_again")
    } else {
        tr!("check_body.check")
    };
    let ready = if running.is_some() { !cancelling } else { tiny.is_some() && !nothing };
    let mut action = false;
    // An answer about everything asked stands until something changes: the list has its room.
    if !c.report.as_ref().is_some_and(Report::is_whole) {
        host.show([Field::action("check_body_check", label, ready, &mut action)]);
    }
    if let Some(run) = running.as_ref().filter(|_| action) {
        run.progress.cancel();
        host.request_frame_after(std::time::Duration::ZERO);
    } else if let Some(tiny) = tiny.filter(|_| (action || at_once) && !nothing) {
        c.changed = false;
        c.report = Some(begin(app, picked, &c.tiny, tiny));
        host.request_frame_after(std::time::Duration::ZERO);
    }

    if let Some(report) = &mut c.report {
        answer_rows(host, report);
        list(app, host, report);
        actions(app, host, report);
        checked_row(host, report);
        if report.run.is_some() {
            host.request_frame_after(std::time::Duration::from_millis(100));
        }
    }
    enter
}

/// A check of other bodies, with another limit or of a design since changed answers nothing the
/// window asks now: it is dropped, and stopped if it still runs.
fn forget_other_checks(app: &SolveApp, c: &mut CheckBody, picked: &[Sel]) {
    let Some(report) = &mut c.report else { return };
    let changed = !report.design.upgrade().is_some_and(|d| Arc::ptr_eq(&d, &app.session.doc)) || report.has_other_bodies(app);
    if changed || report.of != picked || report.tiny != c.tiny {
        c.report = None;
        c.changed = changed;
    }
}

/// The limit typed, in mm; `None` when the command would refuse it.
fn tiny_mm(app: &SolveApp, text: &str) -> Option<f64> {
    let (scale, _) = crate::prefs::unit_scale(&app.session.doc.units);
    crate::prefs::parse_length_mm(text, scale).filter(|mm| *mm > 0.0 && *mm <= MAX_LIMIT_MM)
}

/// Whether no body is picked and the design has none.
fn nothing_to_check(app: &SolveApp, picked: &[Sel]) -> bool {
    picked.body_names().is_empty() && crate::open_meshing::session_world(&app.session).bodies.is_empty()
}

/// The bodies to check: the picked ones, or every body of the design, hidden ones too.
fn names(app: &SolveApp, picked: &[Sel]) -> Vec<String> {
    let mut names = picked.body_names();
    if names.is_empty() {
        names = crate::open_meshing::session_world(&app.session).bodies.iter().map(|b| b.name.clone()).collect();
    }
    names
}

fn begin(app: &SolveApp, of: &[Sel], text: &str, tiny: f64) -> Report {
    let names = names(app, of);
    let model = app.session.model.state();
    let shared = Arc::new(Shared::default());
    let progress = Arc::new(Progress::default());
    let copy = crate::control_job::copy_session_for_read(&app.session, COMMAND, &serde_json::Value::Null);
    let page = off_thread(app, copy, &names, tiny, &shared, &progress);
    Report {
        of: of.to_vec(),
        tiny: text.to_owned(),
        design: Arc::downgrade(&app.session.doc),
        model: Arc::downgrade(&model),
        bodies: model.bodies.iter().map(|b| b.body.weak_identity()).collect(),
        world: Arc::downgrade(&crate::open_meshing::session_world(&app.session)),
        names,
        started: crate::now_ms(),
        run: Some(Arc::new(Run { shared, progress, page: Mutex::new(page) })),
        answered: 0,
        groups: Default::default(),
        errors: 0,
        notes: 0,
        mesh_edges: None,
        whole: [0; 3],
        repairable: Vec::new(),
        row: None,
    }
}

/// Start the worker; where there are no threads, the page does its work.
fn off_thread(app: &SolveApp, copy: Session, names: &[String], tiny: f64, shared: &Arc<Shared>, progress: &Arc<Progress>) -> Option<Page> {
    let page = |copy| Some(Page { copy, next: 0, announced: false });
    if cfg!(target_arch = "wasm32") || app.apply_off_thread.is_none() {
        return page(copy);
    }
    let (names, ends, progress) = (names.to_vec(), Ends(shared.clone()), progress.clone());
    let slot = Arc::new(Mutex::new(Some(copy)));
    let given = slot.clone();
    let spawned = solidcraft_engine::kernel::kernel_thread("check body").spawn(move || {
        let ends = ends;
        let Some(mut copy) = given.lock().ok().and_then(|mut c| c.take()) else { return };
        for name in &names {
            if progress.is_cancelled() {
                break;
            }
            let reply = check(&mut copy, name, tiny, &progress);
            if let Ok(mut replies) = ends.0.replies.lock() {
                replies.push(reply);
            }
        }
    });
    match spawned {
        Ok(_) => None,
        Err(_) => {
            // The closure and its `Ends` went with the failed start.
            shared.ended.store(false, Ordering::Release);
            slot.lock().ok().and_then(|mut c| c.take()).and_then(page)
        }
    }
}

/// The command's answer for one body.
fn check(copy: &mut Session, name: &str, tiny: f64, progress: &Arc<Progress>) -> Reply {
    let reply = watch(progress.clone(), || copy.execute(COMMAND, &json!({ "bodies": [name], "tiny_mm": tiny })))
        .map_err(|e| crate::friendly_error(COMMAND, &e.to_string()));
    let world = crate::open_meshing::session_world(copy);
    let counts = world.body(name).filter(|b| !b.body.is_mesh()).map(|b| {
        let topology = b.body.topology();
        [topology.face_count(), topology.edge_count()]
    });
    Reply { body: name.to_owned(), counts, reply }
}

impl Report {
    /// Whether the model has other bodies than those that were checked.
    fn has_other_bodies(&mut self, app: &SolveApp) -> bool {
        let now = app.session.model.state();
        if self.model.upgrade().is_some_and(|model| Arc::ptr_eq(&model, &now)) {
            return false;
        }
        let same = self.bodies.len() == now.bodies.len() && self.bodies.iter().zip(&now.bodies).all(|(was, b)| was.matches(&b.body));
        if same {
            self.model = Arc::downgrade(&now);
        }
        !same
    }

    /// Take in what the worker answered since the last frame.
    fn take_replies(&mut self, app: &SolveApp) {
        let Some(run) = self.run.clone() else { return };
        self.check_on_the_page(&run);
        // Read before the replies: what the worker answered last is then among them.
        let ended = run.shared.ended.load(Ordering::Acquire);
        let replies = run.shared.replies.lock().map(|mut r| std::mem::take(&mut *r)).unwrap_or_default();
        for reply in replies {
            self.take(app, reply);
        }
        if ended {
            let why = if run.progress.is_cancelled() { CANCELLED } else { solidcraft_ui_text::tr_by_id("dialog.could_not_be_checked") };
            for name in self.names.iter().skip(self.answered) {
                self.groups[Group::NotChecked as usize].push(Row { body: name.clone(), found: None, why: why.into() });
            }
            self.answered = self.names.len();
            self.run = None;
        }
    }

    /// Without a worker: the next body, once the window showed that the check runs.
    fn check_on_the_page(&self, run: &Run) {
        let Ok(mut slot) = run.page.lock() else { return };
        let Some(page) = slot.as_mut() else { return };
        if !std::mem::replace(&mut page.announced, true) {
            return;
        }
        let tiny = display_units::unit_scale(&page.copy.doc.units).0;
        let next = self.names.get(page.next).filter(|_| !run.progress.is_cancelled());
        if let (Some(name), Some(tiny)) = (next, crate::prefs::parse_length_mm(&self.tiny, tiny)) {
            let reply = check(&mut page.copy, name, tiny, &run.progress);
            page.next += 1;
            if let Ok(mut replies) = run.shared.replies.lock() {
                replies.push(reply);
            }
        } else {
            run.shared.ended.store(true, Ordering::Release);
        }
    }

    fn take(&mut self, app: &SolveApp, Reply { body, counts, reply }: Reply) {
        self.answered += 1;
        let not_checked = |why: String| vec![NotChecked { body: body.clone(), why }];
        let read = |mut reply: Value| -> serde_json::Result<(Vec<CheckedBody>, Vec<NotChecked>)> {
            let skipped = reply.get_mut("not_checked").map_or_else(|| json!([]), Value::take);
            Ok((serde_json::from_value(reply["bodies"].take())?, serde_json::from_value(skipped)?))
        };
        let (bodies, skipped) = match reply.and_then(|r| read(r).map_err(|e| e.to_string())) {
            Ok(read) => read,
            Err(why) => (Vec::new(), not_checked(why)),
        };
        if let ([_], [], Some([faces, edges])) = (bodies.as_slice(), skipped.as_slice(), counts) {
            self.whole = [self.whole[0] + 1, self.whole[1] + faces, self.whole[2] + edges];
        }
        for found in bodies {
            if let Some(counts) = found.mesh_edges {
                let mesh = self.mesh_edges.get_or_insert_default();
                mesh.open += counts.open;
                mesh.crowded += counts.crowded;
            }
            self.errors += found.errors;
            self.notes += found.notes;
            let model = &app.session.model;
            let world = crate::open_meshing::session_world(&app.session);
            if found.errors > 0 && world.body(&found.body).is_some_and(|b| crate::refused_part::needs_repair(model, b)) {
                self.repairable.push(found.body.clone());
            }
            for finding in found.findings {
                let row = Row { body: found.body.clone(), why: finding.why.clone(), found: Some(finding) };
                if let Some(rows) = row.found.as_ref().map(Group::of).and_then(|g| self.groups.get_mut(g as usize)) {
                    rows.push(row);
                }
            }
        }
        self.groups[Group::NotChecked as usize].extend(skipped.into_iter().map(|n| Row { body: n.body, found: None, why: n.why }));
    }

    /// How many rows there are to list, also those past what the command and the list show.
    fn total(&self) -> usize {
        self.errors + self.notes + self.not_checked().len()
    }

    fn not_checked(&self) -> &[Row] {
        &self.groups[Group::NotChecked as usize]
    }

    /// The check has ended and left nothing out.
    fn is_whole(&self) -> bool {
        self.run.is_none() && self.not_checked().is_empty() && self.answered >= self.names.len()
    }

    /// The answer, once the check has ended.
    fn answer(&self) -> Answer {
        if self.errors > 0 {
            Answer::Errors(self.errors)
        } else if !self.is_whole() {
            Answer::NotFullyChecked
        } else if self.notes > 0 {
            Answer::Usable(self.notes)
        } else {
            Answer::Sound
        }
    }

    fn row(&self) -> Option<&Row> {
        let (group, row) = self.row?;
        self.groups.get(group)?.get(row)
    }
}

/// `one` or `other` with the count.
fn counted(one: &'static str, other: &'static str, count: usize) -> String {
    format(if count == 1 { one } else { other }, &[("count", &count.to_string())])
}

/// Why something was not checked, in the user's language where the reason is one of the command's own.
fn reason(why: &str) -> String {
    match why {
        MESH_EDGES_ONLY => tr!("check_body.mesh_only").to_owned(),
        MESH_BODY => tr!("check_body.why_mesh").to_owned(),
        CANCELLED => tr!("check_body.why_cancelled").to_owned(),
        other => other.to_owned(),
    }
}

/// The answer in one line, or how far the check is.
fn answer_rows(host: &mut impl ToolBody, report: &Report) {
    if let Some(run) = &report.run {
        let seconds = format!("{:.0}", ((crate::now_ms() - report.started) / 1000.0).floor().max(0.0));
        let text = if run.progress.is_cancelled() {
            tr!("operations.cancelling").to_owned()
        } else if report.names.len() > 1 {
            let (number, total) = ((report.answered + 1).min(report.names.len()).to_string(), report.names.len().to_string());
            tr!("check_body.running", number = &number, total = &total, seconds = &seconds)
        } else {
            tr!("dialog.computing", seconds = &seconds)
        };
        host.show([Field::hint("check_body_running", &text)]);
        return;
    }
    let not_fully = || {
        let reasons: std::collections::BTreeSet<&str> = report.not_checked().iter().map(|r| r.why.as_str()).collect();
        match (reasons.len(), reasons.first()) {
            (1, Some(why)) => tr!("check_body.not_fully_why", why = &reason(why)),
            _ => tr!("check_body.not_fully").to_owned(),
        }
    };
    match report.answer() {
        Answer::Errors(count) => {
            let text = counted("check_body.errors_one", "check_body.errors_other", count);
            host.show([Field::error_status("check_body_answer", &text)]);
            if !report.not_checked().is_empty() {
                host.show([Field::warning("check_body_not_fully", &not_fully())]);
            }
        }
        Answer::NotFullyChecked => {
            host.show([Field::warning("check_body_answer", &not_fully())]);
        }
        Answer::Usable(count) => {
            let text = counted("check_body.usable_one", "check_body.usable_other", count);
            host.show([Field::status("check_body_answer", &text)]);
        }
        Answer::Sound => {
            host.show([Field::status("check_body_answer", tr!("check_body.sound"))]);
        }
    }
}

/// How much an ended check covered.
fn checked_row(host: &mut impl ToolBody, report: &Report) {
    let [bodies, faces, edges] = report.whole;
    if bodies > 0 && report.run.is_none() {
        let mut parts = Vec::new();
        if report.names.len() > 1 {
            parts.push(counted("ui.browser_bodies_one", "ui.browser_bodies_other", bodies));
        }
        parts.push(counted("forms.selection.face_one", "forms.selection.faces", faces));
        parts.push(counted("forms.selection.edge_one", "forms.selection.edges", edges));
        host.show([Field::value("check_body_checked", tr!("check_body.checked"), &parts.join(", "))]);
    }
}

/// What was found, errors first.
fn list(app: &mut SolveApp, host: &mut impl ToolBody, report: &mut Report) {
    if let Some(mesh) = report.mesh_edges {
        let text = tr!("check_body.mesh_counts", open = &mesh.open.to_string(), crowded = &mesh.crowded.to_string());
        host.show([Field::value("check_body_mesh_edges", tr!("check_body.mesh_edges"), &text)]);
    }
    let total = report.total();
    if total == 0 {
        return;
    }
    let several = report.names.len() > 1;
    let mut left = MAX_ROWS;
    // The groups shown, by their place in `Group::ALL`.
    let mut places = Vec::new();
    let mut groups = Vec::new();
    for (place, group) in Group::ALL.into_iter().enumerate() {
        let Some(rows) = report.groups.get(place).filter(|rows| !rows.is_empty() && left > 0) else { continue };
        let rows: Vec<ResultRow> = rows.iter().take(left).map(|row| shown_row(app, row, several)).collect();
        left -= rows.len();
        places.push(place);
        groups.push(ResultGroup { key: group.key().into(), label: group.label().into(), severity: group.severity(), rows, ..Default::default() });
    }
    let shown = MAX_ROWS - left;
    if shown < total {
        let text = tr!("check_body.first_of", shown = &shown.to_string(), total = &total.to_string());
        host.show([Field::hint("check_body_first_of", &text)]);
    }
    let selected = report.row.and_then(|(group, row)| Some((places.iter().position(|p| *p == group)?, row)));
    let mut clicked = None;
    let columns = [tr!("check_body.place"), tr!("check_body.found")];
    let answer = report.started.to_bits();
    let control = Control::PickedResults { id: "check_body", answer, columns, groups, selected, clicked: &mut clicked };
    host.show([Field::control("check_body_list", control)]);
    if let Some((group, row)) = clicked
        && let Some(place) = places.get(group)
    {
        report.row = Some((*place, row));
        if let Some(row) = report.row() {
            frame(app, row);
        }
        host.request_frame_after(std::time::Duration::ZERO);
    }
}

/// Copy as table and, where it is made for what was found, Repair Part.
fn actions(app: &mut SolveApp, host: &mut impl ToolBody, report: &Report) {
    if report.total() == 0 {
        return;
    }
    let mut copy = false;
    host.show([Field::action("check_body_copy", tr!("check_body.copy"), true, &mut copy)]);
    if copy {
        app.clipboard_text = Some(table(report));
        app.set_status(tr!("check_body.copied"), false);
    }
    // Repair Part heals a part the kernel refuses; it is no help with a tiny face or a hole.
    let repairable = report.row().map(|r| &r.body).filter(|b| report.repairable.contains(b)).or_else(|| report.repairable.first());
    if let Some(body) = repairable.filter(|_| report.run.is_none()).cloned() {
        let enabled = solidcraft_engine::find_command(crate::refused_part::REPAIR).is_some_and(|c| c.info(&app.session).enabled);
        let mut repair = false;
        host.show([Field::labeled_action("check_body_repair", &body, tr!("refused.repair"), enabled, &mut repair)]);
        if repair {
            crate::refused_part::repair(app, &body);
            host.request_frame_after(std::time::Duration::ZERO);
        }
    }
}

/// A length for the list, without its unit: with as many places as it takes to tell a very small
/// one from nothing.
fn small_number(app: &SolveApp, mm: f64) -> String {
    let units = &app.session.doc.units;
    let value = (mm * display_units::unit_scale(units).0).abs();
    let mut places = app.preferences.length_decimals;
    // A hair less than 0.01 is 0.01 with rounding.
    let mut least = 10f64.det_powi(1 - i32::from(places)) * (1.0 - 1e-6);
    while places < 6 && value > 0.0 && value < least {
        places += 1;
        least /= 10.0;
    }
    display_units::length_number(mm, units, places)
}

fn shown_row(app: &SolveApp, row: &Row, several: bool) -> ResultRow {
    let Some(found) = &row.found else {
        let why = reason(&row.why);
        return ResultRow { label: row.body.clone(), value: why.clone(), help: why, ..Default::default() };
    };
    let place = match (found.kind, found.face, found.edge, found.mesh_edge) {
        (_, _, _, Some(side)) => Some(tr!("check_body.edge", number = &mesh_vertices(side.vertices))),
        (FindingKind::NarrowFace, Some(face), _, _) | (_, Some(face), None, _) => Some(tr!("check_body.face", number = &face.to_string())),
        (_, _, Some(edge), _) => Some(tr!("check_body.edge", number = &edge.to_string())),
        _ => None,
    };
    let label = match place {
        Some(place) if several => tr!("check_body.on_body", place = &place, body = &row.body),
        Some(place) => place,
        None => row.body.clone(),
    };
    let unit = display_units::unit_scale(&app.session.doc.units).1;
    let number = |mm: Option<f64>| small_number(app, mm.unwrap_or_default());
    let length = |mm: Option<f64>| format!("{} {unit}", number(mm));
    if let Some(side) = found.mesh_edge {
        let help = tr!("check_body.mesh_uses", count = &side.triangle_count.to_string());
        return ResultRow { label, value: length(found.length_mm), help };
    }
    // The column is narrow: the whole sentence is the row's tooltip.
    let (value, help) = match found.kind {
        FindingKind::Invalid => (tr!("check_body.brief_invalid").to_owned(), format!("{}\n{}", tr!("check_body.found_invalid"), found.why)),
        FindingKind::Crossing => (tr!("check_body.brief_crossing").to_owned(), tr!("check_body.found_crossing").to_owned()),
        FindingKind::OpenEdge => (tr!("check_body.brief_open").to_owned(), tr!("check_body.found_open").to_owned()),
        FindingKind::CrowdedEdge => (tr!("check_body.brief_crowded").to_owned(), tr!("check_body.found_crowded").to_owned()),
        FindingKind::ShortEdge => {
            let text = tr!("check_body.found_short", length = &length(found.length_mm));
            (text.clone(), text)
        }
        FindingKind::NarrowFace => {
            let (width, long) = (length(found.width_mm), length(found.length_mm));
            let brief = format!("{} × {long}", number(found.width_mm));
            (brief, tr!("check_body.found_narrow", width = &width, length = &long))
        }
        FindingKind::LooseEdge => {
            let gap = length(found.gap_mm);
            (tr!("check_body.brief_loose", gap = &gap), tr!("check_body.found_loose", gap = &gap))
        }
    };
    ResultRow { label, value, help, ..Default::default() }
}

/// Vertex numbers on the original mesh, distinct from an exact edge index.
fn mesh_vertices([a, b]: [u32; 2]) -> String {
    format!("{a}–{b}")
}

/// Every row as a table for a spreadsheet, tab separated, in millimetres whatever the design shows.
fn table(report: &Report) -> String {
    use solidcraft_engine::doc::csv::field;
    let mut out = String::from("body\tkind\tseverity\tedge\tface\tlength_mm\twidth_mm\tgap_mm\tx_mm\ty_mm\tz_mm\twhy\n");
    let name = |value: serde_json::Result<Value>| value.ok().and_then(|v| v.as_str().map(str::to_owned)).unwrap_or_default();
    let number = |n: Option<f64>| n.map(|n| n.to_string()).unwrap_or_default();
    let index = |n: Option<usize>| n.map(|n| n.to_string()).unwrap_or_default();
    for row in report.groups.iter().flatten() {
        let found = row.found.as_ref();
        let at = |axis: usize| number(found.and_then(|f| f.at).and_then(|at| at.get(axis).copied()));
        let cells = [
            field(&row.body),
            found.map_or_else(|| "not_checked".to_owned(), |f| name(serde_json::to_value(f.kind))),
            found.map(|f| name(serde_json::to_value(f.severity))).unwrap_or_default(),
            found.and_then(|f| f.mesh_edge).map_or_else(|| index(found.and_then(|f| f.edge)), |s| mesh_vertices(s.vertices)),
            index(found.and_then(|f| f.face)),
            number(found.and_then(|f| f.length_mm)),
            number(found.and_then(|f| f.width_mm)),
            number(found.and_then(|f| f.gap_mm)),
            at(0),
            at(1),
            at(2),
            field(&row.why),
        ];
        out.push_str(&cells.join("\t"));
        out.push('\n');
    }
    out
}

/// What a row names on its body, as it is drawn: the face's triangles, corner by corner, and the lines
/// of the edge and of the face's edges. A loose edge's face is not marked: the row is about the edge.
fn drawn(body: &ModelBody, found: &Finding) -> (Vec<Vec3>, Vec<Vec<Vec3>>) {
    if let Some(side) = found.mesh_edge {
        // Re-read the shared vertices in the current placement. Display corners
        // may be split for shading and have no corresponding edge polylines.
        let line = body.body.triangle_mesh().and_then(|(points, _)| {
            let [a, b] = side.vertices.map(|i| points.get(i as usize).copied());
            Some(vec![a?, b?])
        });
        return (Vec::new(), line.into_iter().collect());
    }
    let mesh = body.mesh();
    let face = found.face.filter(|_| found.kind != FindingKind::LooseEdge).and_then(|face| u32::try_from(face).ok());
    let mut triangles = Vec::new();
    if let Some(face) = face {
        crate::viewport::mesh_faces(&mesh, |index| index == face, |_, corner, _| triangles.push(Vec3::from(corner.map(f64::from))));
    }
    let around = face.map(|face| mesh.face_edges(face)).unwrap_or_default();
    let lines = found.edge.into_iter().chain(around).filter_map(|edge| mesh.edges.get(edge).cloned()).collect();
    (triangles, lines)
}

/// Bring a row's face or edge into view, with some of its body around it; a row about a whole body
/// brings that. The selection is left as it is: here it would become the window's pick.
fn frame(app: &mut SolveApp, row: &Row) {
    let world = crate::open_meshing::session_world(&app.session);
    let Some(body) = world.body(&row.body) else { return };
    let whole: Aabb3 = body.mesh().positions.iter().copied().collect();
    let mut bounds = Aabb3::EMPTY;
    if let Some(found) = &row.found {
        let (face, lines) = drawn(body, found);
        face.iter().chain(lines.iter().flatten()).for_each(|p| bounds.add(*p));
    }
    if bounds.is_empty() {
        bounds = whole;
    } else {
        // As much again on each side, so that it is seen where on the body it is.
        let largest = |b: &Aabb3| b.size().x.max(b.size().y).max(b.size().z);
        let room = largest(&bounds).min(largest(&whole) / 2.0).max(largest(&whole) * CONTEXT);
        let (middle, room) = (bounds.center(), Vec3::new(room, room, room));
        bounds.add(middle - room);
        bounds.add(middle + room);
    }
    if !bounds.is_empty() {
        app.frame_bounds(bounds);
    }
}

/// The body of the picked row when it is hidden: the view shows it as long as the row is picked.
pub fn shown_for_its_row(app: &SolveApp, c: &CheckBody) -> Vec<String> {
    let body = c.report.as_ref().and_then(Report::row).map(|row| &row.body);
    body.filter(|b| !app.session.body_visible(b) || app.session.display_opacity(b) <= 0.0).cloned().into_iter().collect()
}

/// The picked row's face or edge over the model, in the selection's colours, also where the body
/// hides it. A ring marks one too small to see.
pub fn overlay(app: &SolveApp, painter: &egui::Painter, proj: &Proj, c: &CheckBody) {
    let Some((report, row)) = c.report.as_ref().and_then(|r| Some((r, r.row()?))) else { return };
    let Some(found) = &row.found else { return };
    let world = crate::open_meshing::session_world(&app.session);
    let Some(body) = world.body(&row.body) else { return };
    let t = Tokens::get();
    let (face, lines) = drawn(body, found);
    let mut on_screen = egui::Rect::NOTHING;
    let mut fill = egui::Mesh::default();
    let tint = t.sel_face.gamma_multiply(0.6);
    for corners in face.as_chunks::<3>().0 {
        if let [Some(a), Some(b), Some(c)] = corners.map(|p| proj.to_screen(p)) {
            let first = fill.vertices.len() as u32;
            for p in [a, b, c] {
                on_screen.extend_with(p);
                fill.colored_vertex(p, tint);
            }
            fill.add_triangle(first, first + 1, first + 2);
        }
    }
    painter.add(egui::Shape::mesh(fill));
    // A narrow face is a hair on the screen: its own edges show it.
    for (width, colour) in [(5.0, t.sel_edge_rim), (2.5, t.sel_edge)] {
        for pair in lines.iter().flat_map(|line| line.windows(2)) {
            if let [a, b] = pair
                && let (Some(a), Some(b)) = (proj.to_screen(*a), proj.to_screen(*b))
            {
                on_screen.extend_with(a);
                on_screen.extend_with(b);
                painter.line_segment([a, b], Stroke::new(width, colour));
            }
        }
    }
    let ring = |at: egui::Pos2| {
        painter.circle_stroke(at, t.space_12, Stroke::new(4.0, t.sel_edge_rim));
        painter.circle_stroke(at, t.space_12, Stroke::new(2.0, t.sel_edge));
    };
    // The point found is one of the bodies as they were placed when they were checked.
    let same_place = report.world.upgrade().is_some_and(|w| Arc::ptr_eq(&w, &world));
    let at = found.at.filter(|_| same_place).and_then(|[x, y, z]| proj.to_screen(Vec3::new(x, y, z)));
    match (on_screen.is_finite().then_some(on_screen), at) {
        (Some(seen), at) if seen.size().max_elem() < t.space_12 * 2.0 => ring(at.unwrap_or(seen.center())),
        // Where faces cross and where an edge lies furthest off is one point of a longer edge.
        (_, Some(at)) if matches!(found.kind, FindingKind::Crossing | FindingKind::LooseEdge) => ring(at),
        _ => {}
    }
}

#[cfg(test)]
#[path = "dialogs_check_body_tests.rs"]
mod tests;
