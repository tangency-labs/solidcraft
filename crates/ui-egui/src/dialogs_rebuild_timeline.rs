//! Rebuild as Timeline (`import.rebuild_timeline`, #37828): an imported turned part's half-section,
//! read beside the window, with a value and a Keep tick for each dimension. The view shows the axis
//! and section found and marks each face they do not explain. OK waits until the result has been
//! compared with the body and matches it, then opens it as a new design: this one stays as it is.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, Mutex, Weak};

use cad_values::{Plane, Vec2, Vec3};
use egui::Stroke;
use serde_json::{Value, json};
use solidcraft_engine::cmd::timeline_rebuild;
use solidcraft_engine::doc::Document;
use solidcraft_engine::geom::prelude::*;
use solidcraft_engine::kernel::Stop;
use solidcraft_engine::schema::timeline_rebuild::{CheckedTimeline, DimensionKind, ProposedDimension, SectionPlane, TimelineMatch, TimelineSource};
use solidcraft_engine::{Sel, Session};
use solidcraft_theme::Tokens;
use solidcraft_ui_kit as ui_kit;

use crate::SolveApp;
use crate::dialogs::tool_body::ToolBody;
use crate::dialogs::{Dialog, Kind};
use crate::selection::{AXES, BODIES, EDGES, FACES, SelInput};
use crate::tool_form::Field;
use crate::viewport::Proj;

/// What the reading gives: the comparison, and the new design where it matches.
struct Answer {
    made: Mutex<Option<(Session, String)>>,
    check: CheckedTimeline,
}

type Reply = Arc<Mutex<Option<Result<Arc<Answer>, String>>>>;

/// A reading beside the window, stopped when nobody waits for it any more.
struct Job {
    params: Value,
    design: Weak<Document>,
    reply: Reply,
    stop: Stop,
    started: f64,
}

impl Drop for Job {
    fn drop(&mut self) {
        self.stop.stop();
    }
}

/// What was read, and what from.
#[derive(Clone)]
struct Shown {
    params: Value,
    design: Weak<Document>,
    answer: Result<Arc<Answer>, String>,
}

/// One dimension's row.
#[derive(Clone, Debug)]
struct Row {
    id: String,
    kind: DimensionKind,
    /// Which of its kind it is, from 1.
    nth: usize,
    measured: f64,
    text: String,
    /// The text it was proposed with: a value is sent only once it is another.
    proposed: String,
    keep: bool,
}

#[derive(Clone, Default)]
pub struct RebuildForm {
    rows: Vec<Row>,
    /// The body and axis the rows are for.
    rows_for: Option<Value>,
    /// The design they were read from.
    rows_from: Weak<Document>,
    job: Option<Arc<Job>>,
    shown: Option<Shown>,
}

impl std::fmt::Debug for RebuildForm {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RebuildForm").field("rows", &self.rows).field("reading", &self.job.is_some()).finish_non_exhaustive()
    }
}

impl RebuildForm {
    /// Whether the design shown now has a result that matches, with nothing being read.
    pub(crate) fn ready(&self, app: &SolveApp) -> bool {
        self.job.is_none()
            && self.shown.as_ref().is_some_and(|s| same(&s.design, app) && s.answer.as_ref().is_ok_and(|a| a.check.status == TimelineMatch::Matches))
    }
}

fn same(design: &Weak<Document>, app: &SolveApp) -> bool {
    design.upgrade().is_some_and(|d| Arc::ptr_eq(&d, &app.session.doc))
}

pub(crate) fn start(s: &Session) -> Dialog {
    let mut body = SelInput::new("Body", BODIES, false);
    // Picked faces name their body, and stay as the evidence for the axis.
    if let Some(Sel::Face { body: name, .. }) = s.selection.iter().find(|x| matches!(x, Sel::Face { .. })) {
        body.items = vec![Sel::Body { name: name.clone() }];
    }
    let axis = SelInput::new("Axis", AXES | EDGES | FACES, true).tip("rebuild_timeline.axis_help");
    Dialog::new(Kind::RebuildTimeline(Box::default()), vec![body, axis])
}

/// The body and axis picked, as the command takes them. `None` with no body.
fn picked(inputs: &[SelInput]) -> Option<Value> {
    let items = |i: usize| inputs.get(i).map_or(&[][..], |i| i.items.as_slice());
    let name = items(0).iter().find_map(|x| if let Sel::Body { name } = x { Some(name) } else { None })?;
    let mut p = json!({"body": name});
    let faces: Vec<Value> =
        items(1).iter().filter_map(|x| if let Sel::Face { point, .. } = x { Some(json!([point.x, point.y, point.z])) } else { None }).collect();
    match items(1).first() {
        Some(Sel::Axis { name, feature }) => p["axis"] = json!(Sel::pick_key(name, *feature)),
        Some(Sel::Edge { point, .. }) => p["axis"] = json!({"edge": [point.x, point.y, point.z]}),
        _ if !faces.is_empty() => p["faces"] = Value::Array(faces),
        _ => {}
    }
    Some(p)
}

/// The faces that show the axis, lit in place of the whole body: those the section does not
/// explain stay unlit. `None` until the body is read, and for a mesh, which has no faces.
pub(crate) fn evidence(kind: &Kind) -> Option<Vec<Sel>> {
    let Kind::RebuildTimeline(form) = kind else { return None };
    let proposal = &form.shown.as_ref()?.answer.as_ref().ok()?.check.proposal;
    let axis = proposal.axis.as_ref().filter(|_| proposal.source == TimelineSource::Exact)?;
    let shown = axis.faces.iter().filter(|&&f| proposal.unresolved.iter().all(|u| u.face != f));
    let at = axis.origin;
    Some(shown.map(|&index| Sel::Face { body: proposal.body.clone(), index, point: Vec3::new(at[0], at[1], at[2]) }).collect())
}

/// Start reading the body with `params`: beside the window when the app runs work there, else now.
fn read(app: &SolveApp, params: Value) -> Job {
    let (stop, reply) = (Stop::new(), Reply::default());
    let job =
        Job { params: params.clone(), design: Arc::downgrade(&app.session.doc), reply: reply.clone(), stop: stop.clone(), started: crate::now_ms() };
    let mut copy = app.session.scratch();
    // Where the part shows now, as the command reads it.
    copy.pending_poses.clone_from(&app.session.pending_poses);
    copy.drag_preview.clone_from(&app.session.drag_preview);
    let work = move || {
        let answer = stop
            .within(|| timeline_rebuild::prepared(&copy, &params))
            .map(|(made, check)| Arc::new(Answer { made: Mutex::new(made), check }))
            .map_err(|e| e.to_string());
        if let Ok(mut slot) = reply.lock() {
            *slot = Some(answer);
        }
    };
    #[cfg(not(target_arch = "wasm32"))]
    if app.apply_off_thread.is_some() {
        if solidcraft_engine::kernel::kernel_thread("rebuild timeline").spawn(work).is_err()
            && let Ok(mut slot) = job.reply.lock()
        {
            *slot = Some(Err("no thread to read the body on".into()));
        }
        return job;
    }
    work();
    job
}

fn length(app: &SolveApp, mm: f64) -> String {
    crate::length_input::model_drag(&app.session.doc, mm, 0.001, 3)
}

fn rows_of(app: &SolveApp, dimensions: &[ProposedDimension]) -> Vec<Row> {
    let mut seen: BTreeMap<String, usize> = BTreeMap::new();
    let mut row = |d: &ProposedDimension| {
        let nth = seen.entry(format!("{:?}", d.kind)).or_default();
        *nth += 1;
        let text = length(app, d.value);
        Row { id: d.id.clone(), kind: d.kind, nth: *nth, measured: d.measured, text: text.clone(), proposed: text, keep: false }
    };
    dimensions.iter().map(&mut row).collect()
}

/// The rows for what has been read again: the measured values are the new ones, and what was typed
/// or ticked stays with its dimension.
fn renewed(app: &SolveApp, rows: &[Row], dimensions: &[ProposedDimension]) -> Vec<Row> {
    let mut new = rows_of(app, dimensions);
    for row in &mut new {
        let Some(old) = rows.iter().find(|r| r.id == row.id) else { continue };
        let typed = old.text.trim() != old.proposed;
        if !(old.keep || typed) {
            continue;
        }
        // What came back for it is what was asked for, not what is proposed.
        let measured = length(app, row.measured);
        row.proposed = if length(app, old.measured) == measured { old.proposed.clone() } else { measured.clone() };
        row.keep = old.keep;
        row.text = if old.keep { measured } else { old.text.clone() };
    }
    new
}

fn label(row: &Row) -> String {
    let n = &row.nth.to_string();
    match row.kind {
        DimensionKind::Diameter => tr!("rebuild_timeline.diameter", n = n),
        DimensionKind::Bore => tr!("rebuild_timeline.bore", n = n),
        DimensionKind::Position => tr!("rebuild_timeline.shoulder", n = n),
        DimensionKind::Length => tr!("rebuild_timeline.length").to_string(),
    }
}

/// The parameters with what the rows ask for, or which row has no length.
fn asked(app: &SolveApp, mut p: Value, rows: &[Row]) -> Result<Value, String> {
    let (scale, _) = crate::prefs::unit_scale(&app.session.doc.units);
    let (mut values, mut keep) = (BTreeMap::new(), BTreeSet::new());
    for row in rows {
        if row.keep {
            keep.insert(row.id.clone());
        } else if row.text.trim() != row.proposed {
            let mm = crate::prefs::parse_length_mm(&row.text, scale).filter(|v| *v > 0.0);
            values.insert(row.id.clone(), mm.ok_or_else(|| tr!("rebuild_timeline.value_invalid", name = &label(row)))?);
        }
    }
    if !values.is_empty() {
        p["values"] = json!(values);
    }
    if !keep.is_empty() {
        p["keep"] = json!(keep);
    }
    Ok(p)
}

pub(crate) fn fields(host: &mut impl ToolBody, app: &SolveApp, d: &mut Dialog) -> bool {
    let base = picked(&d.inputs);
    let Kind::RebuildTimeline(form) = &mut d.kind else { return false };
    let Some(base) = base else {
        **form = RebuildForm::default();
        return false;
    };
    if form.rows_for.as_ref() != Some(&base) {
        **form = RebuildForm { rows_for: Some(base.clone()), ..RebuildForm::default() };
    }
    if app.session.world_state().is_ok_and(|st| base["body"].as_str().is_some_and(|b| st.body(b).is_none())) {
        host.show([Field::warning("rebuild_gone", tr!("rebuild_timeline.gone"))]);
        form.job = None;
        form.shown = None;
        return false;
    }
    // What has been read, unless the design has changed meanwhile.
    let answer = form.job.as_ref().map(|j| j.reply.lock().map_or_else(|_| Some(Err("reading the body failed".into())), |mut r| r.take()));
    if let Some(Some(answer)) = answer
        && let Some(job) = form.job.take()
    {
        match &answer {
            Ok(a) => form.rows = renewed(app, &form.rows, &a.check.proposal.dimensions),
            // A value for a dimension the changed body has no more: read it without.
            Err(_) if !form.rows_from.ptr_eq(&job.design) => form.rows.clear(),
            Err(_) => {}
        }
        form.rows_from = job.design.clone();
        form.shown = Some(Shown { params: job.params.clone(), design: job.design.clone(), answer });
    }

    let mut enter = false;
    for row in &mut form.rows {
        let (label, measured) = (label(row), tr!("rebuild_timeline.measured", value = &length(app, row.measured)));
        let keep = tr!("rebuild_timeline.keep", name = &label);
        let was = row.keep;
        let (value_id, keep_id) = (format!("rebuild_{}", row.id), format!("rebuild_keep_{}", row.id));
        enter |= host.show([
            Field::positive(&value_id, &label, &mut row.text, &measured).with_help(&measured).enabled(!was),
            Field::hint(&format!("rebuild_measured_{}", row.id), &measured),
            Field::toggle(&keep_id, &keep, &mut row.keep).with_help(tr!("rebuild_timeline.keep_help")),
        ]);
        if row.keep && !was {
            row.text = length(app, row.measured);
        } else if was && !row.keep {
            row.text.clone_from(&row.proposed);
        }
    }

    match asked(app, base, &form.rows) {
        Ok(params) => {
            let current = |p: &Value, design: &Weak<Document>| *p == params && same(design, app);
            let reading = form.job.as_ref().is_some_and(|j| current(&j.params, &j.design));
            // A result that was taken but could not be opened is made again.
            let taken = |a: &Answer| a.check.status == TimelineMatch::Matches && a.made.lock().is_ok_and(|m| m.is_none());
            let whole = |s: &Shown| current(&s.params, &s.design) && !s.answer.as_ref().is_ok_and(|a| taken(a));
            let known = form.job.is_none() && form.shown.as_ref().is_some_and(whole);
            if !reading && !known {
                form.job = Some(Arc::new(read(app, params)));
            }
        }
        Err(why) => {
            form.job = None;
            form.shown = None;
            host.show([Field::warning("rebuild_value", &why)]);
            return enter;
        }
    }
    if let Some(job) = &form.job {
        let seconds = format!("{:.0}", ((crate::now_ms() - job.started) / 1000.0).floor().max(0.0));
        host.show([Field::hint("rebuild_reading", &tr!("rebuild_timeline.reading", seconds = &seconds))]);
        host.request_frame_after(std::time::Duration::from_millis(100));
        return enter;
    }
    if let Some(shown) = &form.shown {
        report(host, app, &shown.answer);
    }
    enter
}

fn report(host: &mut impl ToolBody, app: &SolveApp, answer: &Result<Arc<Answer>, String>) {
    let check = match answer {
        Ok(a) => &a.check,
        Err(why) => return host.note([Field::warning("rebuild_failed", why)]),
    };
    if let Some(mesh) = &check.proposal.mesh {
        let sides = mesh.lands.iter().map(|l| l.directions).min().unwrap_or(0).to_string();
        let off = length(app, mesh.lands.iter().map(|l| l.max_mm).fold(0.0, f64::max));
        let text = tr!("rebuild_timeline.mesh_support", triangles = &mesh.triangle_count.to_string(), sides = &sides, off = &off);
        host.show([Field::hint("rebuild_mesh", &text)]);
    }
    if !check.proposal.unresolved.is_empty() {
        let count = check.proposal.unresolved.len().to_string();
        host.show([Field::warning("rebuild_unresolved", &tr!("rebuild_timeline.unresolved", count = &count))]);
    }
    let why = check.why.as_deref().unwrap_or_default();
    match check.status {
        TimelineMatch::Matches => {
            let (off, allowed) = (length(app, check.max_mm.unwrap_or(0.0)), length(app, check.allowed_mm.unwrap_or(0.0)));
            let detail = tr!("rebuild_timeline.allowed", off = &off, allowed = &allowed);
            let faces = check.faces_checked.to_string();
            host.show([Field::status("rebuild_matches", &tr!("rebuild_timeline.matches", faces = &faces, detail = &detail))]);
        }
        TimelineMatch::Differs => host.note([Field::warning("rebuild_differs", &tr!("rebuild_timeline.differs", why = why))]),
        TimelineMatch::NotChecked => host.note([Field::warning("rebuild_not_ready", &tr!("rebuild_timeline.not_ready", why = why))]),
    }
}

/// The host's answer to the command, as for any other that runs.
fn allowed(app: &SolveApp, params: &Value) -> Result<(), String> {
    let spec = solidcraft_engine::find_command("import.rebuild_timeline");
    spec.map_or(Ok(()), |spec| app.session.check_command(spec, params)).map_err(|e| e.to_string())
}

/// OK: the design that was compared opens in a tab of its own.
pub(crate) fn run(app: &mut SolveApp, form: &RebuildForm) -> Result<(), String> {
    let wait = || tr!("rebuild_timeline.wait").to_string();
    let shown = form.shown.as_ref().filter(|_| form.ready(app)).ok_or_else(wait)?;
    allowed(app, &shown.params)?;
    // Before the result is taken: it is still there once a tab is free.
    crate::documents::tab_room(app)?;
    let made = shown.answer.as_ref().ok().and_then(|a| a.made.lock().ok().and_then(|mut m| m.take())).ok_or_else(wait)?;
    open(app, made.0)
}

fn open(app: &mut SolveApp, made: Session) -> Result<(), String> {
    let name = made.doc.name.clone();
    crate::documents::open_tab(app, made)?;
    app.set_status(tr!("rebuild_timeline.opened", name = &name), false);
    Ok(())
}

/// Whether the command, asked for with `params`, has no file to save the new design to.
pub(crate) fn opens_a_tab(params: &Value) -> bool {
    params.get("path").and_then(Value::as_str).is_none_or(|p| p.trim().is_empty())
}

/// The command from a script or an agent, without a file: the new design in a tab.
pub(crate) fn run_command(app: &mut SolveApp, params: &Value) -> Result<Value, String> {
    allowed(app, params)?;
    crate::documents::tab_room(app)?;
    let (made, reply) = timeline_rebuild::rebuilt(&mut app.session, params).map_err(|e| e.to_string())?;
    open(app, made)?;
    serde_json::to_value(reply).map_err(|e| e.to_string())
}

fn frame(p: &SectionPlane) -> Plane {
    let v = |a: [f64; 3]| Vec3::new(a[0], a[1], a[2]);
    Plane { origin: v(p.origin), x: v(p.x_dir), y: v(p.y_dir) }
}

/// The axis, the half-section and the unexplained faces, over the view.
pub(crate) fn overlay(painter: &egui::Painter, proj: &Proj, d: &Dialog) {
    let Kind::RebuildTimeline(form) = &d.kind else { return };
    let Some(Ok(answer)) = form.shown.as_ref().map(|s| &s.answer) else { return };
    let (t, proposal) = (Tokens::get(), &answer.check.proposal);
    let line = |a: Vec3, b: Vec3| Some([proj.to_screen(a)?, proj.to_screen(b)?]).filter(|l| l.iter().all(|p| p.x.is_finite() && p.y.is_finite()));
    // The axis, a little past the faces that show it, whether or not they close to a section.
    if let Some([a, b]) = proposal.axis.as_ref().and_then(|a| a.ends).map(|e| e.map(|[x, y, z]| Vec3::new(x, y, z)))
        && let Some(l) = line(a - (b - a) * 0.15, b + (b - a) * 0.15)
    {
        painter.extend(ui_kit::dashed_line(&l, painter.clip_rect(), Stroke::new(1.5, t.accent), 9.0, 4.0));
    }
    if let Some(plane) = proposal.plane.as_ref().map(frame) {
        let at = |p: [f64; 2]| plane.to_world(Vec2::new(p[0], p[1]));
        let corners: Option<Vec<egui::Pos2>> = proposal.section.iter().map(|p| proj.to_screen(at(*p))).collect();
        if let Some(mut corners) = corners.filter(|c| c.iter().all(|p| p.x.is_finite() && p.y.is_finite())) {
            corners.extend(corners.first().copied());
            painter.add(egui::Shape::line(corners, Stroke::new(2.5, t.accent)));
        }
    }
    for p in proposal.unresolved.iter().filter_map(|u| u.at).filter_map(|p| proj.to_screen(Vec3::new(p[0], p[1], p[2]))) {
        painter.circle_filled(p, 4.0, t.warning);
        painter.circle_stroke(p, 6.0, Stroke::new(1.5, t.text));
    }
}

#[cfg(test)]
#[path = "dialogs_rebuild_timeline_tests.rs"]
mod tests;
