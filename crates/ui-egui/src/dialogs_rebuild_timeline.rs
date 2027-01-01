//! Rebuild as Timeline (`import.rebuild_timeline`, #37828, #37754): an imported turned part's
//! half-section or a straight part's profile, read beside the window, with a value and a Keep tick
//! for each dimension that drives, and for a straight part which of two does. An edit can be tried
//! on the result first. A part made of more than one profile is read as steps (`steps`, #37827).
//! The view shows what was found and marks each face it does not explain. OK waits until the
//! result has been compared with the body and matches it, then opens it as a new design, or puts
//! it beside the body in this one.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, Mutex, Weak};

use cad_geom::vec_geom::carried_past;
use cad_values::{Plane, Vec2, Vec3};
use egui::Stroke;
use serde_json::{Value, json};
use solidcraft_engine::cmd::timeline_rebuild::{self, Made};
use solidcraft_engine::doc::joints::PlacedPose;
use solidcraft_engine::doc::{Document, Mat};
use solidcraft_engine::geom::prelude::*;
use solidcraft_engine::kernel::Stop;
use solidcraft_engine::schema::timeline_rebuild::{
    CheckedTimeline, DimensionKind, PlanStep, ProposedDimension, ProposedTimeline, SectionPlane, TimelineChoices, TimelineMatch, TimelineSource,
    TimelineTrial, TriedEdit, UnresolvedWhy,
};
use solidcraft_engine::{Sel, Session};
use solidcraft_theme::Tokens;
use solidcraft_ui_kit as ui_kit;

use crate::SolveApp;
use crate::dialogs::tool_body::ToolBody;
use crate::dialogs::{Dialog, Kind};
use crate::frame_section_picker::paint_dim_pill;
use crate::selection::{BODIES, SelInput};
use crate::tool_form::Field;
use crate::viewport::Proj;

pub(crate) mod definition;
mod steps;

const COMMAND: &str = "import.rebuild_timeline";
/// The field of the body whose features are kept.
pub(crate) const EARLIER: &str = "Earlier body";
/// The ways the new sketch and feature can go: a design of their own, or this one.
const HERE: usize = 1;

/// What the reading gives: the comparison, and the new design where it matches. An edit being tried
/// holds the lock.
struct Answer {
    made: Mutex<Option<Made>>,
    check: CheckedTimeline,
    /// The edges of what each step made, by its id.
    regions: BTreeMap<String, Vec<Vec<Vec3>>>,
}

type Reply = Arc<Mutex<Option<Result<Arc<Answer>, String>>>>;

/// A reading beside the window, stopped when nobody waits for it any more.
struct Job {
    params: Value,
    design: Weak<Document>,
    placed: Placed,
    reply: Reply,
    stop: Stop,
    started: f64,
}

impl Drop for Job {
    fn drop(&mut self) {
        self.stop.stop();
    }
}

/// Where the parts show while a joint is dragged, played or previewed, which is not in the design:
/// a body is read where it shows.
#[derive(Clone, Default, PartialEq)]
struct Placed {
    poses: Option<Vec<PlacedPose>>,
    moves: BTreeMap<u64, Mat>,
}

impl Placed {
    fn of(s: &Session) -> Placed {
        Placed { poses: s.pending_poses.clone(), moves: s.drag_moves().clone() }
    }
}

/// What was read, and what from.
#[derive(Clone)]
struct Shown {
    params: Value,
    design: Weak<Document>,
    placed: Placed,
    answer: Result<Arc<Answer>, String>,
}

/// An edit being tried on the result beside the window.
struct Trial {
    asked: TimelineTrial,
    answer: Arc<Answer>,
    reply: Arc<Mutex<Option<Result<TriedEdit, String>>>>,
    stop: Stop,
}

impl Drop for Trial {
    fn drop(&mut self) {
        self.stop.stop();
    }
}

/// What came of an edit tried on `answer`.
#[derive(Clone)]
struct Tried {
    asked: TimelineTrial,
    answer: Weak<Answer>,
    result: Result<TriedEdit, String>,
}

/// One dimension's row.
#[derive(Clone, Debug)]
struct Row {
    id: String,
    kind: DimensionKind,
    /// Which of its kind it is, from 1.
    nth: usize,
    /// The step it is of, but for the blank.
    step: Option<String>,
    /// Whether it holds the sketch. If not, it follows from the others and takes no value.
    drives: bool,
    /// The one that can drive in its place.
    instead: Option<String>,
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
    /// The straight sides that drive in place of the whole width or height.
    drive: BTreeSet<String>,
    /// What was chosen otherwise than proposed.
    choices: TimelineChoices,
    /// Whether what is not read stays as a body without features.
    partial: bool,
    /// The step shown in the view, and the one the pointer is on.
    step: Option<String>,
    over: Option<String>,
    /// Whether an edit being tried may not change the box about the part.
    hold_box: bool,
    job: Option<Arc<Job>>,
    shown: Option<Shown>,
    /// The dimension an edit is tried on, and the value.
    trying: Option<String>,
    try_text: String,
    trial: Option<Arc<Trial>>,
    tried: Option<Tried>,
    /// Where the result goes: 0 or [`HERE`].
    into: usize,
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
            && self.trial.is_none()
            && self
                .shown
                .as_ref()
                .is_some_and(|s| same(&s.design, &s.placed, app) && s.answer.as_ref().is_ok_and(|a| a.check.status == TimelineMatch::Matches))
    }
}

impl RebuildForm {
    fn proposal(&self) -> Option<&ProposedTimeline> {
        self.shown.as_ref()?.answer.as_ref().ok().map(|a| &a.check.proposal)
    }

    /// The steps read, if it was read as steps.
    fn steps(&self) -> &[PlanStep] {
        self.proposal().and_then(|p| p.plan.as_ref()).map_or(&[], |p| p.steps.as_slice())
    }

    /// The step to show in the view.
    fn lit(&self) -> Option<&PlanStep> {
        let id = self.over.as_ref().or(self.step.as_ref())?;
        self.steps().iter().find(|s| s.id == *id)
    }

    /// The edit shown, if it can be made.
    fn edit(&self) -> Option<&TriedEdit> {
        self.tried.as_ref()?.result.as_ref().ok().filter(|t| t.why.is_none())
    }

    /// Whether the result goes in this design, not in a new one.
    pub(crate) fn goes_here(&self) -> bool {
        self.into == HERE
    }

    /// The command that puts the result in this design, where that is where it goes.
    /// Not before what is typed has been read and matches: Enter comes with the change it ends.
    pub(crate) fn here(&self, app: &SolveApp) -> Result<Option<(String, Value)>, String> {
        if !self.goes_here() {
            return Ok(None);
        }
        let shown = self.shown.as_ref().filter(|_| self.ready(app)).ok_or_else(|| tr!("rebuild_timeline.wait").to_string())?;
        let mut params = shown.params.clone();
        params["here"] = json!(true);
        // Of any other part than the one checked nothing is made.
        params["digest"] = json!(self.proposal().map(|p| &p.record.digest));
        Ok(Some((COMMAND.to_owned(), params)))
    }
}

/// Whether the design shown is `design` with its parts as they were `placed`.
fn same(design: &Weak<Document>, placed: &Placed, app: &SolveApp) -> bool {
    design.upgrade().is_some_and(|d| Arc::ptr_eq(&d, &app.session.doc)) && *placed == Placed::of(&app.session)
}

pub(crate) fn start(s: &Session) -> Dialog {
    let mut body = SelInput::new("Body", BODIES, false);
    // Picked faces name their body, and stay as the evidence for the axis.
    if let Some(Sel::Face { body: name, .. }) = s.selection.iter().find(|x| matches!(x, Sel::Face { .. })) {
        body.items = vec![Sel::Body { name: name.clone() }];
    }
    // Several faces say which axis is meant.
    let axis = SelInput { multi: true, ..SelInput::direction("Axis") }.tip("rebuild_timeline.axis_help");
    let onto = SelInput::new(EARLIER, BODIES, true).tip("rebuild_timeline.onto_help");
    Dialog::new(Kind::RebuildTimeline(Box::default()), vec![body, axis, onto])
}

/// The body and axis picked, as the command takes them. `None` with no body.
fn picked(inputs: &[SelInput]) -> Option<Value> {
    let items = |i: usize| inputs.get(i).map_or(&[][..], |i| i.items.as_slice());
    let body = |i: usize| items(i).iter().find_map(|x| if let Sel::Body { name } = x { Some(name) } else { None });
    let mut p = json!({"body": body(0)?});
    if let Some(onto) = body(2) {
        p["onto"] = json!(onto);
    }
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

/// The faces that show the axis, or that an edit being tried moves, lit in place of the whole body:
/// those the section does not explain stay unlit. `None` until the body is read, and for a mesh, which has no faces.
pub(crate) fn evidence(kind: &Kind) -> Option<Vec<Sel>> {
    let Kind::RebuildTimeline(form) = kind else { return None };
    let proposal = form.proposal().filter(|p| p.source == TimelineSource::Exact)?;
    if let Some(faces) = steps::evidence(form) {
        return Some(faces.into_iter().map(|index| Sel::Face { body: proposal.body.clone(), index, point: Vec3::ZERO }).collect());
    }
    let axis = proposal.axis.as_ref()?;
    // Those an edit being tried moves, in place of the axis's.
    let moved: Option<Vec<usize>> = form.edit().map(|t| t.moved.iter().flat_map(|m| m.faces.iter().copied()).collect());
    let faces = moved.as_ref().unwrap_or(&axis.faces);
    let shown = faces.iter().filter(|&&f| proposal.unresolved.iter().all(|u| u.face != f));
    let at = axis.origin;
    Some(shown.map(|&index| Sel::Face { body: proposal.body.clone(), index, point: Vec3::new(at[0], at[1], at[2]) }).collect())
}

/// Start reading the body with `params`: beside the window when the app runs work there, else now.
fn read(app: &SolveApp, params: Value) -> Job {
    let (stop, reply) = (Stop::new(), Reply::default());
    let job = Job {
        params: params.clone(),
        design: Arc::downgrade(&app.session.doc),
        placed: Placed::of(&app.session),
        reply: reply.clone(),
        stop: stop.clone(),
        started: crate::now_ms(),
    };
    let mut copy = app.session.scratch();
    // Where the part shows now, as the command reads it.
    copy.pending_poses.clone_from(&app.session.pending_poses);
    copy.drag_preview.clone_from(&app.session.drag_preview);
    let work = move || {
        let answer = stop
            .within(|| timeline_rebuild::prepared(&copy, &params))
            .map(|(made, check)| {
                let regions = made.as_ref().map(Made::regions).unwrap_or_default();
                Arc::new(Answer { made: Mutex::new(made), check, regions })
            })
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

/// Try `asked` on the result: beside the window when the app runs work there, else now.
fn attempt(app: &SolveApp, answer: &Arc<Answer>, asked: TimelineTrial) -> Trial {
    let trial = Trial { asked: asked.clone(), answer: answer.clone(), reply: Arc::default(), stop: Stop::new() };
    let (answer, reply, stop) = (answer.clone(), trial.reply.clone(), trial.stop.clone());
    let work = move || {
        let gone = || "the result is gone".to_owned();
        let tried = answer.made.lock().map_err(|_| gone()).and_then(|made| {
            let made = made.as_ref().ok_or_else(gone)?;
            stop.within(|| made.tried(&asked)).map_err(|e| e.to_string())
        });
        if let Ok(mut slot) = reply.lock() {
            *slot = Some(tried);
        }
    };
    #[cfg(not(target_arch = "wasm32"))]
    if app.apply_off_thread.is_some() {
        if solidcraft_engine::kernel::kernel_thread("try an edit").spawn(work).is_err()
            && let Ok(mut slot) = trial.reply.lock()
        {
            *slot = Some(Err("no thread to try the edit on".into()));
        }
        return trial;
    }
    work();
    trial
}

fn length(app: &SolveApp, mm: f64) -> String {
    crate::length_input::model_drag(&app.session.doc, mm, 0.001, 3)
}

/// A dimension's value as it is shown: a length in the design's unit, or an angle.
fn shown(app: &SolveApp, kind: DimensionKind, value: f64) -> String {
    if kind.is_angle() { crate::dialogs::degrees_to_three_places(value) } else { length(app, value) }
}

fn rows_of(app: &SolveApp, dimensions: &[ProposedDimension]) -> Vec<Row> {
    let mut seen: BTreeMap<String, usize> = BTreeMap::new();
    let mut row = |d: &ProposedDimension| {
        let nth = seen.entry(format!("{:?}", d.kind)).or_default();
        *nth += 1;
        // A hole's or a corner's place has the number of the hole or the corner.
        let nth = d.id.split('_').find_map(|part| part.parse().ok()).unwrap_or(*nth);
        let text = shown(app, d.kind, d.value.unwrap_or(d.measured));
        let (kind, measured, proposed, instead) = (d.kind, d.measured, text.clone(), d.instead.clone());
        let step = d.step.clone().filter(|s| s != steps::STOCK);
        Row { id: d.id.clone(), kind, nth, step, drives: d.drives, instead, measured, text, proposed, keep: false }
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
        if !(old.keep || typed) || !(old.drives && row.drives) {
            continue;
        }
        // What came back for it is what was asked for, not what is proposed.
        let measured = shown(app, row.kind, row.measured);
        row.proposed = if shown(app, row.kind, old.measured) == measured { old.proposed.clone() } else { measured.clone() };
        row.keep = old.keep;
        row.text = if old.keep { measured } else { old.text.clone() };
    }
    new
}

fn label(row: &Row) -> String {
    match &row.step {
        Some(step) => tr!("rebuild_timeline.of_step", step = &steps::title(step), name = &own_label(row)),
        None => own_label(row),
    }
}

/// The name of the dimension within its step.
fn own_label(row: &Row) -> String {
    if row.step.is_some() {
        return steps::own_label(row);
    }
    let n = &row.nth.to_string();
    match row.kind {
        DimensionKind::Diameter => tr!("rebuild_timeline.diameter", n = n),
        DimensionKind::Bore => tr!("rebuild_timeline.bore", n = n),
        DimensionKind::Position => tr!("rebuild_timeline.shoulder", n = n),
        DimensionKind::Length => tr!("rebuild_timeline.length").to_string(),
        DimensionKind::Width => tr!("rebuild_timeline.width").to_string(),
        DimensionKind::WidthStraight => tr!("rebuild_timeline.width_straight").to_string(),
        DimensionKind::Height => tr!("rebuild_timeline.height").to_string(),
        DimensionKind::HeightStraight => tr!("rebuild_timeline.height_straight").to_string(),
        DimensionKind::Depth => tr!("rebuild_timeline.depth").to_string(),
        DimensionKind::Corner => tr!("rebuild_timeline.corner", n = n),
        DimensionKind::HoleX => tr!("rebuild_timeline.hole_x", n = n),
        DimensionKind::HoleY => tr!("rebuild_timeline.hole_y", n = n),
        DimensionKind::Wall => tr!("rebuild_timeline.wall", n = n),
        DimensionKind::CornerX => tr!("rebuild_timeline.corner_x", n = n),
        DimensionKind::CornerY => tr!("rebuild_timeline.corner_y", n = n),
        DimensionKind::PointX => tr!("rebuild_timeline.point_x", n = n),
        DimensionKind::PointY => tr!("rebuild_timeline.point_y", n = n),
        // Of steps only.
        _ => steps::own_label(row),
    }
}

/// The names of the dimensions with these `ids`.
fn names<'a>(rows: &[Row], ids: impl Iterator<Item = &'a String>) -> String {
    let name = |id: &String| rows.iter().find(|r| r.id == *id).map(label);
    ids.filter_map(name).collect::<Vec<_>>().join(", ")
}

/// What was typed for `row`: a length in mm, or an angle in degrees, greater than 0.
fn typed(app: &SolveApp, row: &Row, text: &str) -> Result<f64, String> {
    let (value, wrong) = if row.kind.is_angle() {
        let number = text.trim().trim_end_matches('°').trim_end_matches("deg").trim();
        (ui_kit::parse_number(number), tr!("rebuild_timeline.angle_invalid", name = &label(row)))
    } else {
        let (scale, _) = crate::prefs::unit_scale(&app.session.doc.units);
        (crate::prefs::parse_length_mm(text, scale), tr!("rebuild_timeline.value_invalid", name = &label(row)))
    };
    value.filter(|v| *v > 0.0).ok_or(wrong)
}

/// The parameters with what the rows ask for, or which row has no length.
fn asked(app: &SolveApp, mut p: Value, form: &RebuildForm) -> Result<Value, String> {
    let (rows, drive) = (&form.rows, &form.drive);
    let (mut values, mut keep) = (BTreeMap::new(), BTreeSet::new());
    for row in rows.iter().filter(|r| r.drives) {
        if row.keep {
            keep.insert(row.id.clone());
        } else if row.text.trim() != row.proposed {
            values.insert(row.id.clone(), typed(app, row, &row.text)?);
        }
    }
    if !values.is_empty() {
        p["values"] = json!(values);
    }
    if !keep.is_empty() {
        p["keep"] = json!(keep);
    }
    if !drive.is_empty() {
        p["drive"] = json!(drive);
    }
    if form.choices != TimelineChoices::default() {
        p["choices"] = json!(form.choices);
    }
    if form.partial {
        p["partial"] = json!(true);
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
            Err(_) if !form.rows_from.ptr_eq(&job.design) => {
                form.rows.clear();
                form.choices = TimelineChoices::default();
            }
            Err(_) => {}
        }
        form.rows_from = job.design.clone();
        form.shown = Some(Shown { params: job.params.clone(), design: job.design.clone(), placed: job.placed.clone(), answer });
    }

    let mut enter = false;
    let mut turned = None;
    for row in form.rows.iter_mut().filter(|r| r.step.is_none()) {
        enter |= dimension(host, app, row, &form.drive, &mut turned);
    }
    enter |= steps::cards(host, app, form);
    if let Some((id, on)) = turned {
        if on {
            form.drive.insert(id.clone())
        } else {
            form.drive.remove(&id)
        };
        // Shown at once; the reading says the same.
        let whole = form.rows.iter().find(|r| r.id == id).and_then(|r| r.instead.clone());
        for row in form.rows.iter_mut().filter(|r| r.id == id || Some(&r.id) == whole.as_ref()) {
            row.drives = (row.id == id) == on;
            row.keep = false;
            row.text.clone_from(&row.proposed);
        }
    }

    match asked(app, base, form) {
        Ok(params) => {
            let current = |p: &Value, design: &Weak<Document>, placed: &Placed| *p == params && same(design, placed, app);
            let reading = form.job.as_ref().is_some_and(|j| current(&j.params, &j.design, &j.placed));
            // A result that was taken but could not be opened is made again.
            let taken = |a: &Answer| a.check.status == TimelineMatch::Matches && a.made.try_lock().is_ok_and(|m| m.is_none());
            let whole = |s: &Shown| current(&s.params, &s.design, &s.placed) && !s.answer.as_ref().is_ok_and(|a| taken(a));
            let known = form.job.is_none() && form.shown.as_ref().is_some_and(whole);
            if !reading && !known {
                form.trial = None;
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
    let Some(answer) = form.shown.as_ref().map(|s| s.answer.clone()) else { return enter };
    d.then_start = report(host, app, &answer);
    if let Ok(answer) = answer.as_ref()
        && answer.check.status == TimelineMatch::Matches
    {
        enter |= try_an_edit(host, app, form, answer);
        // Features of this design are kept in a new one only.
        if answer.check.proposal.plan.as_ref().is_some_and(|p| steps::kept(&p.steps)) {
            form.into = 0;
            return enter;
        }
        let options = [tr!("rebuild_timeline.into_new"), tr!("rebuild_timeline.into_here")];
        host.show([
            Field::segments("rebuild_into", tr!("rebuild_timeline.into"), &mut form.into, &options, &[]).with_help(tr!("rebuild_timeline.into_help"))
        ]);
    } else {
        (form.trial, form.tried) = (None, None);
    }
    enter
}

/// A dimension's rows. `turned` takes a straight side and whether it now drives.
fn dimension(host: &mut impl ToolBody, app: &SolveApp, row: &mut Row, drive: &BTreeSet<String>, turned: &mut Option<(String, bool)>) -> bool {
    if let (DimensionKind::Width | DimensionKind::Height, Some(side)) = (row.kind, &row.instead) {
        let wide = row.kind == DimensionKind::Width;
        let label = if wide { tr!("rebuild_timeline.held_width") } else { tr!("rebuild_timeline.held_height") };
        let options = [tr!("rebuild_timeline.held_whole"), tr!("rebuild_timeline.held_straight")];
        let was = usize::from(drive.contains(side));
        let mut now = was;
        let id = format!("rebuild_held_{}", row.id);
        let targets = ["whole", "straight"].map(|t| format!("dialog:{id}:{t}"));
        host.show([
            Field::segments(&id, label, &mut now, &options, &targets.each_ref().map(String::as_str)).with_help(tr!("rebuild_timeline.held_help"))
        ]);
        if now != was {
            *turned = Some((side.clone(), now == 1));
        }
    }
    let texts = RowTexts::of(app, row);
    let enter = host.show(texts.fields(row));
    texts.settle(app, row);
    enter
}

/// What a dimension's fields say.
struct RowTexts {
    label: String,
    measured: String,
    follows: String,
    keep: String,
    /// The fields' ids: the value, what was measured, and Keep.
    ids: [String; 3],
    /// Whether it was kept before the fields were shown.
    kept: bool,
}

impl RowTexts {
    fn of(app: &SolveApp, row: &Row) -> RowTexts {
        let label = own_label(row);
        RowTexts {
            measured: tr!("rebuild_timeline.measured", value = &shown(app, row.kind, row.measured)),
            follows: tr!("rebuild_timeline.follows", value = &row.text),
            keep: tr!("rebuild_timeline.keep", name = &label),
            ids: ["rebuild", "rebuild_measured", "rebuild_keep"].map(|what| format!("{what}_{}", row.id)),
            kept: row.keep,
            label,
        }
    }

    fn fields<'a>(&'a self, row: &'a mut Row) -> Vec<Field<'a>> {
        let [value, measured, keep] = &self.ids;
        if !row.drives {
            return vec![Field::value(value, &self.label, &self.follows).with_help(&self.measured)];
        }
        vec![
            Field::positive(value, &self.label, &mut row.text, &self.measured).with_help(&self.measured).enabled(!self.kept),
            Field::hint(measured, &self.measured),
            Field::toggle(keep, &self.keep, &mut row.keep).with_help(tr!("rebuild_timeline.keep_help")),
        ]
    }

    /// Keep ticked puts the measured value back, and unticked the proposed one.
    fn settle(&self, app: &SolveApp, row: &mut Row) {
        if row.keep && !self.kept {
            row.text = shown(app, row.kind, row.measured);
        } else if self.kept && !row.keep {
            row.text.clone_from(&row.proposed);
        }
    }
}

/// One dimension given another value on the result, before anything is made: which faces move, and
/// what every other dimension comes to.
fn try_an_edit(host: &mut impl ToolBody, app: &SolveApp, form: &mut RebuildForm, answer: &Arc<Answer>) -> bool {
    let driving: Vec<(String, String)> = form.rows.iter().filter(|r| r.drives).map(|r| (r.id.clone(), label(r))).collect();
    let mut options = vec![tr!("rebuild_timeline.try_none")];
    options.extend(driving.iter().map(|(_, name)| name.as_str()));
    let was = form.trying.as_ref().and_then(|id| driving.iter().position(|(d, _)| d == id)).map_or(0, |i| i + 1);
    let mut now = was;
    host.show([Field::choice("rebuild_try", tr!("rebuild_timeline.try"), &mut now, &options).with_help(tr!("rebuild_timeline.try_help"))]);
    if now != was {
        form.trying = now.checked_sub(1).and_then(|i| driving.get(i)).map(|(id, _)| id.clone());
        let row = form.rows.iter().find(|r| Some(&r.id) == form.trying.as_ref());
        form.try_text = row.map(|r| r.text.clone()).unwrap_or_default();
    }
    let Some((id, name)) = now.checked_sub(1).and_then(|i| driving.get(i)) else {
        (form.trial, form.tried) = (None, None);
        return false;
    };
    let enter = host.show([Field::positive("rebuild_try_value", name, &mut form.try_text, "").with_help(tr!("rebuild_timeline.try_help"))]);
    let Some(row) = form.rows.iter().find(|r| r.id == *id) else { return enter };
    let value = match typed(app, row, &form.try_text) {
        Ok(value) => value,
        Err(wrong) => {
            (form.trial, form.tried) = (None, None);
            host.show([Field::warning("rebuild_try_invalid", &wrong)]);
            return enter;
        }
    };
    let mut keep: Vec<String> = form.rows.iter().filter(|r| r.keep && r.id != *id).map(|r| r.id.clone()).collect();
    if answer.check.proposal.plan.is_some() {
        host.show([
            Field::toggle("rebuild_hold_box", tr!("rebuild_timeline.hold_box"), &mut form.hold_box).with_help(tr!("rebuild_timeline.hold_box_help"))
        ]);
        keep.extend(form.hold_box.then(|| steps::ENVELOPE.to_owned()));
    }
    let asked = TimelineTrial { set: [(id.clone(), value)].into(), keep: Some(keep) };
    // Another edit, or another result.
    if form.trial.as_ref().is_some_and(|t| t.asked != asked || !Arc::ptr_eq(&t.answer, answer)) {
        form.trial = None;
    }
    let done = form.trial.as_ref().and_then(|t| t.reply.lock().map_or_else(|_| Some(Err("trying the edit failed".into())), |mut r| r.take()));
    if let Some(result) = done {
        form.trial = None;
        form.tried = Some(Tried { asked: asked.clone(), answer: Arc::downgrade(answer), result });
    }
    if form.tried.as_ref().is_some_and(|t| t.asked != asked || t.answer.as_ptr() != Arc::as_ptr(answer)) {
        form.tried = None;
    }
    if form.tried.is_none() {
        if form.trial.is_none() {
            form.trial = Some(Arc::new(attempt(app, answer, asked)));
        }
        host.show([Field::hint("rebuild_trying", tr!("rebuild_timeline.trying"))]);
        host.request_frame_after(std::time::Duration::from_millis(50));
        return enter;
    }
    if let Some(tried) = &form.tried {
        outcome(host, app, &form.rows, id, tried);
    }
    enter
}

/// What came of the edit of `id`.
fn outcome(host: &mut impl ToolBody, app: &SolveApp, rows: &[Row], id: &str, tried: &Tried) {
    let edit = match &tried.result {
        Ok(edit) => edit,
        Err(why) => return host.note([Field::warning("rebuild_try_failed", why)]),
    };
    if let Some(why) = &edit.why {
        return host.note([Field::warning("rebuild_try_failed", why)]);
    }
    let count = edit.moved.iter().map(|m| m.faces.len()).sum::<usize>().to_string();
    let of_steps: Vec<String> = edit.moved.iter().filter_map(|m| m.step.as_deref()).map(steps::title).collect();
    let which = if of_steps.is_empty() { names(rows, edit.moved.iter().filter_map(|m| m.dimension.as_ref())) } else { of_steps.join(", ") };
    if !edit.moved.is_empty() {
        host.show([Field::status("rebuild_try_moves", &tr!("rebuild_timeline.try_moves", count = &count, names = &which))]);
    }
    let mut stays = true;
    for d in edit.dimensions.iter().filter(|d| d.id != id) {
        let Some(row) = rows.iter().find(|r| r.id == d.id) else { continue };
        let (before, after) = (shown(app, row.kind, d.before), shown(app, row.kind, d.after));
        if before == after {
            continue;
        }
        stays = false;
        let change = tr!("rebuild_timeline.try_change", before = &before, after = &after);
        host.show([Field::value(&format!("rebuild_try_{}", d.id), &label(row), &change)]);
    }
    steps::outcome(host, app, edit);
    if stays {
        host.show([Field::hint("rebuild_try_stays", tr!("rebuild_timeline.try_stays"))]);
    }
    let broken: Vec<&String> = edit.broken.iter().filter(|b| *b != steps::ENVELOPE).collect();
    if !broken.is_empty() {
        let which = names(rows, broken.into_iter());
        host.show([Field::warning("rebuild_try_broken", &tr!("rebuild_timeline.try_broken", names = &which))]);
    }
}

/// What was compared, and how far it holds. Gives the section tool asked for in its place, if any.
fn report(host: &mut impl ToolBody, app: &SolveApp, answer: &Result<Arc<Answer>, String>) -> Option<&'static str> {
    let check = match answer {
        Ok(a) => &a.check,
        Err(why) => {
            host.note([Field::warning("rebuild_failed", why)]);
            return None;
        }
    };
    if let Some(mesh) = check.proposal.mesh.as_ref().filter(|m| !m.lands.is_empty()) {
        let sides = mesh.lands.iter().map(|l| l.directions).min().unwrap_or(0).to_string();
        let off = length(app, mesh.lands.iter().map(|l| l.max_mm).fold(0.0, f64::max));
        let text = tr!("rebuild_timeline.mesh_support", triangles = &mesh.triangle_count.to_string(), sides = &sides, off = &off);
        host.show([Field::hint("rebuild_mesh", &text)]);
    }
    if let Some(cuts) = check.proposal.mesh.as_ref().map(|m| &m.cuts).filter(|c| !c.is_empty() && check.proposal.unresolved.is_empty()) {
        let most = cuts.iter().filter_map(|c| c.max_off_mm).fold(0.0, f64::max);
        let least = format!("{:.0}", (cuts.iter().map(|c| c.covered).fold(1.0, f64::min) * 100.0).floor());
        let text = tr!("rebuild_timeline.cuts", cuts = &cuts.len().to_string(), off = &length(app, most), share = &least);
        host.show([Field::hint("rebuild_cuts", &text)]);
    }
    if !check.proposal.unresolved.is_empty() {
        let count = check.proposal.unresolved.len().to_string();
        host.show([Field::warning("rebuild_unresolved", &tr!("rebuild_timeline.unresolved", count = &count))]);
        steps::left(host, &check.proposal);
    }
    let why = check.why.as_deref().unwrap_or_default();
    match check.status {
        TimelineMatch::Matches => {
            let (off, allowed) = (length(app, check.max_mm.unwrap_or(0.0)), length(app, check.allowed_mm.unwrap_or(0.0)));
            let detail = tr!("rebuild_timeline.allowed", off = &off, allowed = &allowed);
            let faces = check.faces_checked.to_string();
            host.show([Field::status("rebuild_matches", &tr!("rebuild_timeline.matches", faces = &faces, detail = &detail))]);
            if let (Some(at), Some(points)) = (check.max_at, check.sampled_points) {
                let at = at.map(|v| length(app, v)).join(", ");
                host.show([Field::hint("rebuild_sampled", &tr!("rebuild_timeline.sampled", points = &points.to_string(), at = &at))]);
            }
        }
        TimelineMatch::Differs => host.note([Field::warning("rebuild_differs", &tr!("rebuild_timeline.differs", why = why))]),
        TimelineMatch::NotChecked => host.note([Field::warning("rebuild_not_ready", &tr!("rebuild_timeline.not_ready", why = why))]),
    }
    // A pocket or a blind hole: cut there with the tools for it.
    let blind = check.proposal.unresolved.iter().any(|u| matches!(u.why, UnresolvedWhy::Floor | UnresolvedWhy::Short));
    if !blind {
        return None;
    }
    let (tool, name) = match check.proposal.source {
        TimelineSource::Mesh => ("mesh.section_stack", tr!("cmd.mesh_section_stack")),
        TimelineSource::Exact => ("inspect.section", tr!("ui.section_analysis")),
    };
    let mut clicked = false;
    host.show([Field::action("rebuild_section", name, true, &mut clicked).with_help(tr!("rebuild_timeline.section_help"))]);
    clicked.then_some(tool)
}

/// The section tool asked for in this one's place, with the body selected for it.
pub(crate) fn goes_on(app: &mut SolveApp, d: &mut Dialog) -> Option<&'static str> {
    let tool = d.then_start.filter(|_| matches!(d.kind, Kind::RebuildTimeline(_)))?;
    d.preselection = None;
    app.session.selection = d.inputs.first().map(|i| i.items.clone()).unwrap_or_default();
    Some(tool)
}

/// The host's answer to the command, as for any other that runs.
fn allowed(app: &SolveApp, params: &Value) -> Result<(), String> {
    let spec = solidcraft_engine::find_command(COMMAND);
    spec.map_or(Ok(()), |spec| app.session.check_command(spec, params)).map_err(|e| e.to_string())
}

/// OK for a new design: the one that was compared opens in a tab of its own.
pub(crate) fn run(app: &mut SolveApp, form: &RebuildForm) -> Result<(), String> {
    let wait = || tr!("rebuild_timeline.wait").to_string();
    let shown = form.shown.as_ref().filter(|_| form.ready(app)).ok_or_else(wait)?;
    allowed(app, &shown.params)?;
    // Before the result is taken: it is still there once a tab is free.
    crate::documents::tab_room(app)?;
    let made = shown.answer.as_ref().ok().and_then(|a| a.made.lock().ok().and_then(|mut m| m.take())).ok_or_else(wait)?;
    open(app, made.into_session())
}

fn open(app: &mut SolveApp, made: Session) -> Result<(), String> {
    let name = made.doc.name.clone();
    crate::documents::open_tab(app, made)?;
    app.set_status(tr!("rebuild_timeline.opened", name = &name), false);
    Ok(())
}

/// Whether the command, asked for with `params`, saves the new design to a file.
pub(crate) fn saves_a_file(params: &Value) -> bool {
    params.get("path").and_then(Value::as_str).is_some_and(|p| !p.trim().is_empty())
}

/// Whether it has nowhere to put the result: no file, and not this design.
pub(crate) fn opens_a_tab(params: &Value) -> bool {
    !saves_a_file(params) && params.get("here").and_then(Value::as_bool) != Some(true)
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

/// The profile's plane at each end of the part, or the half-section's.
fn planes(proposal: &ProposedTimeline) -> Vec<Plane> {
    let Some(first) = proposal.plane.as_ref().map(frame) else { return Vec::new() };
    let depth = proposal.dimensions.iter().find(|d| d.kind == DimensionKind::Depth).map(|d| d.measured);
    [Some(first), depth.map(|d| first.offset(d))].into_iter().flatten().collect()
}

/// What was found, the faces it does not explain and what an edit would move, over the view.
pub(crate) fn overlay(app: &SolveApp, painter: &egui::Painter, proj: &Proj, d: &Dialog) {
    let Kind::RebuildTimeline(form) = &d.kind else { return };
    let Some(proposal) = form.proposal() else { return };
    let t = Tokens::get();
    let on = |a: Vec3| proj.to_screen(a).filter(|p| p.x.is_finite() && p.y.is_finite());
    let line = |a: Vec3, b: Vec3| Some([on(a)?, on(b)?]);
    let straight = !proposal.profile.is_empty();
    // The axis, a little past the faces that show it, whether or not they close to a section.
    if let Some([a, b]) = proposal.axis.as_ref().and_then(|a| a.ends).map(|e| e.map(|[x, y, z]| Vec3::new(x, y, z)))
        && let [a, b] = carried_past(a, b, 0.15)
        && let Some(l) = line(a, b)
    {
        painter.extend(ui_kit::dashed_line(&l, painter.clip_rect(), Stroke::new(1.5, t.accent), 9.0, 4.0));
    }
    let planes = planes(proposal);
    let drawn = |plane: &Plane, points: &[[f64; 2]]| -> Option<Vec<egui::Pos2>> {
        points.iter().map(|p| on(plane.to_world(Vec2::new(p[0], p[1])))).collect()
    };
    let closed = |plane: &Plane, points: &[[f64; 2]]| {
        let mut corners = drawn(plane, points)?;
        corners.extend(corners.first().copied());
        Some(corners)
    };
    let found = if straight { &proposal.profile[..] } else { std::slice::from_ref(&proposal.section) };
    for plane in &planes {
        for corners in found.iter().filter_map(|l| closed(plane, l)) {
            painter.add(egui::Shape::line(corners, Stroke::new(2.5, t.accent)));
        }
    }
    if let Some(edit) = form.edit() {
        // Where the part would run from and to: its ends as they are, unless the edit moves them.
        let ends = match (edit.ends, planes.first()) {
            (Some(ends), Some(first)) => ends.map(|z| first.offset(z)).to_vec(),
            _ => planes.clone(),
        };
        for plane in &ends {
            for corners in edit.profile.iter().filter_map(|l| closed(plane, l)) {
                painter.extend(ui_kit::dashed_line(&corners, painter.clip_rect(), Stroke::new(2.0, t.preview_new), 6.0, 4.0));
            }
        }
        for plane in &planes {
            for side in edit.moved.iter().filter_map(|m| drawn(plane, &m.line)).filter(|l| l.len() > 1) {
                painter.add(egui::Shape::line(side, Stroke::new(4.0, t.sel_edge)));
            }
        }
    }
    if straight {
        dimension_lines(app, painter, form, proposal, &planes, &line, &t);
    }
    steps::overlay(form, painter, &line, &t);
    // Where the result is farthest off the body.
    let check = form.shown.as_ref().and_then(|s| s.answer.as_ref().ok()).map(|a| &a.check);
    let off = check.filter(|c| c.max_mm.is_some_and(|m| m > c.allowed_mm.unwrap_or(0.0) * 0.1));
    if let Some(p) = off.and_then(|c| c.max_at).and_then(|p| on(Vec3::new(p[0], p[1], p[2]))) {
        painter.circle_stroke(p, 5.0, Stroke::new(3.0, t.glyph_bg));
        painter.circle_stroke(p, 5.0, Stroke::new(1.5, t.dimension));
    }
    for p in proposal.unresolved.iter().filter_map(|u| u.at).filter_map(|p| on(Vec3::new(p[0], p[1], p[2]))) {
        painter.circle_filled(p, 4.0, t.warning);
        painter.circle_stroke(p, 6.0, Stroke::new(1.5, t.text));
    }
}

/// From where to where a dimension of the profile is drawn: on the first end, and the depth from
/// one end to the other. What a step adds to the stock is shown by the step's own edges.
fn span(d: &ProposedDimension, planes: &[Plane]) -> Option<[Vec3; 2]> {
    let [first, last] = planes else { return None };
    if d.step.as_deref().is_some_and(|s| s != steps::STOCK) {
        return None;
    }
    match d.line {
        Some(l) => Some(l.map(|p| first.to_world(Vec2::new(p[0], p[1])))),
        None => (d.kind == DimensionKind::Depth).then_some([first.origin, last.origin]),
    }
}

/// The dimensions that drive, with their values, on the profile at the first end.
fn dimension_lines(
    app: &SolveApp,
    painter: &egui::Painter,
    form: &RebuildForm,
    proposal: &ProposedTimeline,
    planes: &[Plane],
    line: &impl Fn(Vec3, Vec3) -> Option<[egui::Pos2; 2]>,
    t: &Tokens,
) {
    for d in proposal.dimensions.iter().filter(|d| d.drives) {
        let Some(l) = span(d, planes).and_then(|[a, b]| line(a, b)) else { continue };
        let about = if form.trying.as_ref() == Some(&d.id) { t.preview_new } else { t.dimension };
        painter.line_segment(l, Stroke::new(1.25, about));
        for end in l {
            painter.circle_filled(end, 2.0, about);
        }
        let value = length(app, d.value.unwrap_or(d.measured));
        paint_dim_pill(painter, l[0] + (l[1] - l[0]) * 0.5, &value, egui::FontId::proportional(t.font_small), about, t);
    }
}

#[cfg(test)]
#[path = "dialogs_rebuild_timeline_tests.rs"]
mod tests;
