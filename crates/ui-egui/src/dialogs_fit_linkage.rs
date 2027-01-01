//! Fit Linkage to Points (`motion.fit_linkage`, #44942): the points a marker on a four-bar's
//! coupler is to pass, the dimensions that may change and between which values, and the results a
//! search beside the window finds, drawn over the view at any pose. OK sets the values of the one
//! chosen (`motion.set_linkage`); until then the design stays as it is.

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::{Arc, Mutex, Weak};
use std::time::Duration;

use cad_geom::steps::Steps;
use cad_values::Vec3;
use egui::{FontId, Stroke};
use serde_json::{Value, json};
use solidcraft_engine::doc::Document;
use solidcraft_engine::doc::expr::{self, Kind as ValueKind};
use solidcraft_engine::doc::joints::JointKind;
use solidcraft_engine::kernel::Stop;
use solidcraft_engine::linkage_fit::{self, DrawnFit};
use solidcraft_engine::schema::motion_fit::{LinkageCandidate, LinkageDimension, LinkageFit, LinkageProblemKind, LinkageSet, LinkageVerdict};
use solidcraft_engine::{Sel, Session};
use solidcraft_theme::Tokens;
use solidcraft_ui_kit as ui_kit;

use super::{Asm, Hover, SNAPS, num, sel_items, snap_of, trace};
use crate::SolveApp;
use crate::dialogs::tool_body::ToolBody;
use crate::dialogs::{Dialog, Kind};
use crate::file_load::STAGED_FRAME_MS;
use crate::frame_section_picker::paint_dim_pill;
use crate::selection::SelInput;
use crate::tool_form::{Control, Field};
use crate::viewport::Proj;

const POLL: Duration = Duration::from_millis(60);
/// As many as `motion.fit_linkage` takes.
const MOST_TARGETS: usize = 32;

type Answer = Result<Arc<(LinkageFit, DrawnFit)>, String>;

/// A search beside the window, stopped when nobody waits for it any more.
/// Without a thread for it, as in the browser, it goes on in the frames, a few steps in each.
struct Job {
    asked: Value,
    design: Weak<Document>,
    reply: Arc<Mutex<Option<Answer>>>,
    steps: RefCell<Option<Steps<solidcraft_engine::Result<(LinkageFit, DrawnFit)>>>>,
    stop: Stop,
    started: f64,
}

impl std::fmt::Debug for Job {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Job").field("asked", &self.asked).finish_non_exhaustive()
    }
}

impl Drop for Job {
    fn drop(&mut self) {
        self.stop.stop();
    }
}

impl Job {
    /// The next steps of a search without a thread, for as long as a frame may take.
    fn go_on(&self) {
        let mut steps = self.steps.borrow_mut();
        let Some(work) = steps.as_mut() else { return };
        let began = web_time::Instant::now();
        let in_budget = || began.elapsed().as_secs_f64() * 1000.0 < STAGED_FRAME_MS;
        let went = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| work.go_on(&in_budget)));
        let Some(answer) = went.map_or_else(|_| Some(failed()), |done| done.map(answered)) else { return };
        *steps = None;
        if let Ok(mut slot) = self.reply.lock() {
            *slot = Some(answer);
        }
    }

    /// When to look again: the next frame where the frames do the work.
    fn poll(&self) -> Duration {
        if self.steps.borrow().is_some() { Duration::ZERO } else { POLL }
    }
}

fn answered(found: solidcraft_engine::Result<(LinkageFit, DrawnFit)>) -> Answer {
    found.map(Arc::new).map_err(|e| e.to_string())
}

fn failed() -> Answer {
    Err("the search failed".into())
}

/// What a search found, and what it was asked.
#[derive(Clone, Debug)]
struct Found {
    asked: Value,
    design: Weak<Document>,
    answer: Answer,
}

#[derive(Clone, Debug, Default)]
struct TargetRow {
    at: [String; 3],
    angle: String,
}

#[derive(Clone, Debug, PartialEq)]
enum What {
    Dimension(LinkageDimension),
    Parameter(String, ValueKind),
}

#[derive(Clone, Debug)]
struct VaryRow {
    what: What,
    on: bool,
    min: String,
    max: String,
}

#[derive(Clone, Debug, Default)]
pub struct FitForm {
    /// The joint that drives the crank, by id.
    joint: u64,
    /// 0 for the design's own coordinates, else the place among the frames the linkage offers.
    frame: usize,
    targets: Vec<TargetRow>,
    vary: Vec<VaryRow>,
    /// Crank and rocker held equal.
    equal: bool,
    from: String,
    to: String,
    tolerance: String,
    transmission: String,
    pub(super) hover: Hover,
    /// The linkage as it is, and what it was read for.
    now: Option<(String, Answer)>,
    job: Option<Rc<Job>>,
    found: Option<Found>,
    chosen: usize,
    /// The pose shown, in degrees of the joint.
    pose: f64,
}

/// The joints that can drive a crank, by id and name.
fn drivers(s: &Session) -> Vec<(u64, String)> {
    let turns = |k| matches!(k, JointKind::Revolute | JointKind::Cylindrical);
    s.doc.assembly.joints.iter().filter(|j| turns(j.kind) && !j.suppressed).map(|j| (j.id, j.name.clone())).collect()
}

/// Whether joint `id` can drive a crank.
pub(crate) fn can_drive(s: &Session, id: u64) -> bool {
    drivers(s).iter().any(|(d, _)| *d == id)
}

/// The dialog on joint `id`, or the first that can drive a crank, with the marker picked.
pub(crate) fn open(s: &Session, id: Option<u64>, marker: Vec<Sel>) -> (Asm, Vec<SelInput>) {
    let list = drivers(s);
    let joint = id.filter(|id| can_drive(s, *id)).or_else(|| list.first().map(|(id, _)| *id)).unwrap_or(0);
    let mut point = SelInput::new("Point", SNAPS, false).tip("fit_linkage.point_help");
    point.items = marker;
    let form = FitForm { joint, targets: vec![TargetRow::default()], tolerance: crate::length_input::model(&s.doc, 0.01), ..FitForm::default() };
    (Asm::FitLinkage(Box::new(form)), vec![point, SelInput::new("fit_linkage.pick_targets", SNAPS, true).tip("fit_linkage.pick_targets_help")])
}

/// The dialog a joint's menu opens.
pub(crate) fn on_joint(app: &SolveApp, id: u64) -> Option<Dialog> {
    can_drive(&app.session, id).then(|| {
        let (k, inputs) = open(&app.session, Some(id), Vec::new());
        Dialog::new(Kind::Assembly(k), inputs)
    })
}

/// Motion Trace whose button for this was pressed gives way to it, with its joint and point.
pub(crate) fn follow_trace(s: &Session, d: &mut Dialog) {
    let Kind::Assembly(Asm::Trace(f)) = &d.kind else { return };
    if f.to_fit {
        let joint = s.doc.assembly.joints.get(f.joint).map(|j| j.id);
        let (k, inputs) = open(s, joint, sel_items(&d.inputs, 0).to_vec());
        *d = Dialog::new(Kind::Assembly(k), inputs);
    }
}

fn same(design: &Weak<Document>, s: &Session) -> bool {
    design.upgrade().is_some_and(|d| Arc::ptr_eq(&d, &s.doc))
}

fn named(d: LinkageDimension) -> &'static str {
    match d {
        LinkageDimension::Crank => tr!("fit_linkage.crank"),
        LinkageDimension::Coupler => tr!("fit_linkage.coupler"),
        LinkageDimension::Rocker => tr!("fit_linkage.rocker"),
        LinkageDimension::Ground => tr!("fit_linkage.ground"),
        LinkageDimension::CrankPivotX => tr!("fit_linkage.crank_pivot_x"),
        LinkageDimension::CrankPivotY => tr!("fit_linkage.crank_pivot_y"),
        LinkageDimension::CrankPivotZ => tr!("fit_linkage.crank_pivot_z"),
        LinkageDimension::RockerPivotX => tr!("fit_linkage.rocker_pivot_x"),
        LinkageDimension::RockerPivotY => tr!("fit_linkage.rocker_pivot_y"),
        LinkageDimension::RockerPivotZ => tr!("fit_linkage.rocker_pivot_z"),
    }
}

fn degrees(v: f64) -> String {
    num((v * 1e3).round() / 1e3 + 0.0, "deg")
}

fn shown_as(s: &Session, kind: ValueKind, v: f64) -> String {
    match kind {
        ValueKind::Length => crate::length_input::model_drag(&s.doc, v, 0.0001, 4),
        ValueKind::Angle => degrees(v),
        _ => crate::dialogs_coupling::trim(v),
    }
}

/// `text` in mm, degrees or as it is.
fn read(s: &Session, text: &str, kind: ValueKind, name: &str) -> Result<f64, String> {
    let v = crate::length_input::eval(&s.doc, text, kind).ok().filter(|v| v.is_finite()).ok_or_else(|| tr!("fit_linkage.no_number", name = name))?;
    Ok(if kind == ValueKind::Angle { expr::round_reported(v.to_degrees()) } else { v })
}

/// `text` as [`read`] reads it, or nothing where it is blank.
fn given(s: &Session, text: &str, kind: ValueKind, name: &str) -> Result<Option<f64>, String> {
    if text.trim().is_empty() { Ok(None) } else { read(s, text, kind, name).map(Some) }
}

impl FitForm {
    pub(crate) fn length_fields(&mut self) -> Vec<&mut String> {
        let mut fields: Vec<&mut String> = self.targets.iter_mut().flat_map(|t| &mut t.at).collect();
        for v in &mut self.vary {
            if matches!(v.what, What::Dimension(_) | What::Parameter(_, ValueKind::Length)) {
                fields.extend([&mut v.min, &mut v.max]);
            }
        }
        fields.push(&mut self.tolerance);
        fields
    }

    fn linkage(&self) -> Option<&(LinkageFit, DrawnFit)> {
        self.now.as_ref().and_then(|(_, a)| a.as_ref().ok()).map(AsRef::as_ref)
    }

    /// The marker, joint and frame, as the command takes them.
    fn base(&self, s: &Session, inputs: &[SelInput]) -> Result<Value, String> {
        let mut p = trace::marker(s, inputs)?;
        p["joint"] = json!(self.joint);
        Ok(p)
    }

    fn frame(&self) -> Option<u64> {
        let (now, _) = self.linkage()?;
        now.linkage.frames.get(self.frame.checked_sub(1)?).map(|f| f.occurrence)
    }

    /// The row of the dimension held equal to another, which has no row of its own then.
    fn follows(&self, v: &VaryRow) -> bool {
        self.equal && v.what == What::Dimension(LinkageDimension::Rocker)
    }

    /// Everything asked for, or what is missing.
    fn asked(&self, s: &Session, inputs: &[SelInput]) -> Result<Value, String> {
        let mut p = self.base(s, inputs)?;
        let flat = self.linkage().is_some_and(|(_, d)| d.is_flat());
        if let Some(frame) = self.frame() {
            p["frame"] = json!(frame);
        }
        let mut targets = Vec::new();
        for (k, t) in self.targets.iter().enumerate() {
            let name = tr!("fit_linkage.target", n = &(k + 1).to_string());
            let at = t.at.iter().take(if flat { 2 } else { 3 }).map(|v| read(s, v, ValueKind::Length, &name)).collect::<Result<Vec<f64>, _>>()?;
            let mut target = json!({"point": at});
            if let Some(angle) = given(s, &t.angle, ValueKind::Angle, &name)? {
                target["angle"] = json!(angle);
            }
            targets.push(target);
        }
        p["targets"] = json!(targets);
        let mut vary = Vec::new();
        for v in self.vary.iter().filter(|v| v.on && !self.follows(v)) {
            let (name, kind) = self.name(v);
            let (min, max) = (read(s, &v.min, kind, &name)?, read(s, &v.max, kind, &name)?);
            let mut entry = json!({"min": min, "max": max});
            match &v.what {
                What::Parameter(name, _) => entry["parameter"] = json!(name),
                What::Dimension(LinkageDimension::Crank) if self.equal => {
                    entry["dimensions"] = json!([LinkageDimension::Crank, LinkageDimension::Rocker]);
                }
                What::Dimension(d) => entry["dimensions"] = json!([d]),
            }
            vary.push(entry);
        }
        if vary.is_empty() {
            return Err(tr!("fit_linkage.nothing_varies").into());
        }
        p["vary"] = json!(vary);
        for (key, text, kind, name) in [
            ("from", &self.from, ValueKind::Angle, tr!("fit_linkage.from")),
            ("to", &self.to, ValueKind::Angle, tr!("fit_linkage.to")),
            ("tolerance", &self.tolerance, ValueKind::Length, tr!("fit_linkage.tolerance")),
            ("min_transmission", &self.transmission, ValueKind::Angle, tr!("fit_linkage.min_transmission")),
        ] {
            if let Some(v) = given(s, text, kind, name)? {
                p[key] = json!(v);
            }
        }
        Ok(p)
    }

    fn name(&self, v: &VaryRow) -> (String, ValueKind) {
        match &v.what {
            What::Dimension(LinkageDimension::Crank) if self.equal => (tr!("fit_linkage.crank_and_rocker").to_owned(), ValueKind::Length),
            What::Dimension(d) => (named(*d).to_owned(), ValueKind::Length),
            What::Parameter(name, kind) => (name.clone(), *kind),
        }
    }

    /// The result chosen, while the design is the one it was found for.
    fn candidate(&self, s: &Session) -> Option<&LinkageCandidate> {
        let found = self.found.as_ref().filter(|f| same(&f.design, s))?;
        found.answer.as_ref().ok()?.0.candidates.get(self.chosen)
    }

    /// Whether OK has a result to set: one whose motion holds, though it may miss a target.
    pub(crate) fn ready(&self, app: &SolveApp) -> bool {
        self.job.is_none() && self.candidate(&app.session).is_some_and(LinkageCandidate::can_be_set)
    }

    /// Whether what was found is for what the dialog asks now.
    fn is_current(&self, s: &Session, inputs: &[SelInput]) -> bool {
        self.found.as_ref().is_some_and(|x| same(&x.design, s) && self.asked(s, inputs).is_ok_and(|a| a == x.asked))
    }

    /// No linkage to ask about: a search for the one before stops, and its results go.
    fn forget(&mut self) {
        (self.job, self.found) = (None, None);
    }

    /// What OK runs. Enter gets here too, also with OK held back.
    pub(super) fn command(&self, s: &Session, inputs: &[SelInput]) -> Result<Value, String> {
        let current = self.job.is_none() && self.is_current(s, inputs);
        let c = self.candidate(s).filter(|_| current).ok_or_else(|| tr!("fit_linkage.choose_first").to_owned())?;
        if !c.can_be_set() {
            return Err(tr!("fit_linkage.unconfirmed").into());
        }
        let mut p = json!({"joint": self.joint, "set": c.set});
        if let Some(frame) = self.found.as_ref().and_then(|f| f.asked.get("frame")) {
            p["frame"] = frame.clone();
        }
        Ok(p)
    }

    /// The linkage read again where the design, the marker or the joint is another.
    fn update_now(&mut self, s: &Session, inputs: &[SelInput]) {
        let base = self.base(s, inputs).map(|mut p| {
            if let Some(frame) = self.frame() {
                p["frame"] = json!(frame);
            }
            p
        });
        let key = format!("{:?}:{}:{base:?}", s.design_token(), s.model_revision());
        if self.now.as_ref().is_some_and(|(k, _)| *k == key) {
            return;
        }
        let answer = base.and_then(|p| linkage_fit::fit(s, &p).map(Arc::new).map_err(|e| e.to_string()));
        if let Ok(now) = &answer {
            self.follow(s, &now.0);
        }
        self.now = Some((key, answer));
    }

    /// The rows for the dimensions of the linkage `now` that can be set.
    fn follow(&mut self, s: &Session, now: &LinkageFit) {
        let free: Vec<_> = now.linkage.dimensions.iter().filter(|d| d.fixed.is_none()).collect();
        self.vary.retain(|v| match &v.what {
            What::Dimension(d) => free.iter().any(|f| f.dimension == *d),
            What::Parameter(name, _) => s.doc.param(name).is_some(),
        });
        let mut rows = Vec::new();
        for d in free {
            let what = What::Dimension(d.dimension);
            let kept = self.vary.iter().position(|v| v.what == what).map(|i| self.vary.remove(i));
            let length =
                matches!(d.dimension, LinkageDimension::Crank | LinkageDimension::Coupler | LinkageDimension::Rocker | LinkageDimension::Ground);
            let (min, max) = if length { (d.value * 0.75, d.value * 1.25) } else { (d.value - 10.0, d.value + 10.0) };
            let text = |v: f64| crate::length_input::model_drag(&s.doc, v, 0.01, 2);
            rows.push(kept.unwrap_or_else(|| VaryRow { what, on: false, min: text(min), max: text(max) }));
        }
        rows.append(&mut self.vary);
        self.vary = rows;
        let both = [LinkageDimension::Crank, LinkageDimension::Rocker];
        self.equal &= both.iter().all(|d| self.vary.iter().any(|v| v.what == What::Dimension(*d)));
        if self.from.trim().is_empty() {
            self.from = degrees(now.linkage.angle);
        }
        if self.found.is_none() {
            self.pose = now.linkage.angle;
        }
    }

    /// Points picked in the view become targets, in the order they are picked.
    fn take_picks(&mut self, s: &Session, inputs: &mut [SelInput]) {
        let Some(at) = self.linkage().map(|(_, d)| {
            let picks = inputs.get(1).into_iter().flat_map(|i| &i.items);
            picks.filter_map(|x| snap_of(s, x)).filter_map(|p| d.in_frame(p.at)).collect::<Vec<Vec3>>()
        }) else {
            return;
        };
        if let Some(i) = inputs.get_mut(1) {
            i.items.clear();
        }
        for p in at {
            let text = [p.x, p.y, p.z].map(|v| crate::length_input::model_drag(&s.doc, v, 0.000_001, 6));
            let blank = self.targets.iter().position(|t| t.at.iter().all(|v| v.trim().is_empty()));
            if let Some(t) = blank.and_then(|i| self.targets.get_mut(i)) {
                t.at = text;
            } else if self.targets.len() < MOST_TARGETS {
                self.targets.push(TargetRow { at: text, angle: String::new() });
            }
        }
    }

    /// A search that has ended becomes the result shown.
    fn take_answer(&mut self) {
        if let Some(job) = &self.job {
            job.go_on();
        }
        let Some(answer) = self.job.as_ref().and_then(|j| j.reply.lock().map_or_else(|_| Some(failed()), |mut r| r.take())) else {
            return;
        };
        let Some(job) = self.job.take() else { return };
        self.chosen = 0;
        self.found = Some(Found { asked: job.asked.clone(), design: job.design.clone(), answer });
        self.show_first();
    }

    /// The pose of the first thing wrong with the result chosen, else where its motion starts.
    fn show_first(&mut self) {
        let Some((fit, _)) = self.found.as_ref().and_then(|f| f.answer.as_ref().ok()).map(AsRef::as_ref) else { return };
        let Some(c) = fit.candidates.get(self.chosen) else { return };
        let first = c.problems.first().map(|p| p.from);
        self.pose = first.or_else(|| c.hits.first().map(|h| h.angle)).unwrap_or(self.pose);
    }
}

/// Start the search `asked`: beside the window where the app runs work there, else in steps, the
/// first with the next frame.
fn search(app: &SolveApp, asked: Value) -> Job {
    let stop = Stop::new();
    let copy = app.session.scratch_until(stop.clone());
    let job = Job {
        asked: asked.clone(),
        design: Arc::downgrade(&app.session.doc),
        reply: Arc::default(),
        steps: RefCell::default(),
        stop,
        started: crate::now_ms(),
    };
    #[cfg(not(target_arch = "wasm32"))]
    if app.apply_off_thread.is_some() {
        let reply = job.reply.clone();
        let work = move || {
            let found = || answered(linkage_fit::fit(&copy, &asked));
            let answer = std::panic::catch_unwind(std::panic::AssertUnwindSafe(found)).unwrap_or_else(|_| failed());
            if let Ok(mut slot) = reply.lock() {
                *slot = Some(answer);
            }
        };
        if solidcraft_engine::kernel::kernel_thread("fit linkage").spawn(work).is_err()
            && let Ok(mut slot) = job.reply.lock()
        {
            *slot = Some(Err("no thread to search on".into()));
        }
        return job;
    }
    *job.steps.borrow_mut() = Some(linkage_fit::fit_steps(copy, asked));
    job
}

/// The dialog's rows; true when Enter was pressed in a value and there is a result to set.
pub(super) fn rows(app: &mut SolveApp, host: &mut impl ToolBody, f: &mut FitForm, inputs: &mut [SelInput]) -> bool {
    let s = &app.session;
    let list = drivers(s);
    if list.is_empty() {
        f.forget();
        host.show([Field::hint("fit_no_joint", tr!("fit_linkage.no_joint"))]);
        return false;
    }
    let names: Vec<&str> = list.iter().map(|(_, n)| n.as_str()).collect();
    let mut at = list.iter().position(|(id, _)| *id == f.joint).unwrap_or(0);
    host.show([Field::choice("fit_joint", tr!("fit_linkage.joint"), &mut at, &names).with_help(tr!("fit_linkage.joint_help"))]);
    f.joint = list.get(at).map_or(0, |(id, _)| *id);
    f.update_now(s, inputs);
    f.take_picks(s, inputs);
    f.take_answer();
    if !matches!(&f.now, Some((_, Ok(_)))) {
        f.forget();
    }
    let (flat, frames, fixed) = match &f.now {
        Some((_, Ok(now))) => {
            let frames: Vec<String> = now.0.linkage.frames.iter().map(|x| x.name.clone()).collect();
            let free = now.0.linkage.dimensions.iter().any(|d| d.fixed.is_none());
            let fixed = now.0.linkage.dimensions.iter().find_map(|d| d.fixed.clone()).filter(|_| !free);
            (now.1.is_flat(), frames, fixed)
        }
        Some((_, Err(why))) => {
            // Nothing picked yet is not a mistake.
            let field =
                if sel_items(inputs, 0).is_empty() { Field::hint("fit_pick", tr!("fit_linkage.pick_point")) } else { Field::warning("fit_not", why) };
            host.show([field]);
            return false;
        }
        None => return false,
    };
    if !frames.is_empty() {
        let options: Vec<&str> = std::iter::once(tr!("fit_linkage.frame_design")).chain(frames.iter().map(String::as_str)).collect();
        host.show([Field::choice("fit_frame", tr!("fit_linkage.frame"), &mut f.frame, &options).with_help(tr!("fit_linkage.frame_help"))]);
    }
    let mut enter = targets(host, f, flat);
    enter |= dimensions(s, host, f, fixed.as_deref());
    if host.expanded("fit_motion", tr!("fit_linkage.motion"), false) {
        enter |= host.show([
            Field::expr("fit_from", tr!("fit_linkage.from"), &mut f.from, "").with_help(tr!("fit_linkage.from_help")),
            Field::expr("fit_to", tr!("fit_linkage.to"), &mut f.to, "").with_help(tr!("fit_linkage.to_help")),
            Field::positive("fit_tolerance", tr!("fit_linkage.tolerance"), &mut f.tolerance, ""),
            Field::expr("fit_transmission", tr!("fit_linkage.min_transmission"), &mut f.transmission, "")
                .with_help(tr!("fit_linkage.min_transmission_help")),
        ]);
    }
    let asked = f.asked(s, inputs);
    let known = f.is_current(s, inputs);
    if let Some(job) = &f.job {
        if !same(&job.design, s) || !asked.as_ref().is_ok_and(|a| *a == job.asked) {
            f.job = None;
        } else {
            let seconds = format!("{:.0}", ((crate::now_ms() - job.started) / 1000.0).floor().max(0.0));
            let mut stop = false;
            host.show([
                Field::hint("fit_searching", &tr!("fit_linkage.searching", seconds = &seconds)),
                Field::action("fit_stop", tr!("fit_linkage.stop"), true, &mut stop),
            ]);
            host.request_frame_after(job.poll());
            if stop {
                f.job = None;
            }
            return false;
        }
    }
    let mut start = false;
    if let Err(why) = &asked {
        host.show([Field::hint("fit_missing", why)]);
    }
    host.show([Field::action("fit_search", tr!("fit_linkage.search"), asked.is_ok(), &mut start).with_help(tr!("fit_linkage.search_help"))]);
    if (start || (enter && !known))
        && let Ok(asked) = asked
    {
        f.found = None;
        f.job = Some(Rc::new(search(app, asked)));
        host.request_repaint();
        return false;
    }
    if known {
        results(app, host, f);
    } else if f.found.is_some() {
        f.found = None;
    }
    enter && known && f.ready(app)
}

fn targets(host: &mut impl ToolBody, f: &mut FitForm, flat: bool) -> bool {
    let (mut enter, mut gone, count) = (false, None, f.targets.len());
    for (k, t) in f.targets.iter_mut().enumerate() {
        let title = tr!("fit_linkage.target", n = &(k + 1).to_string());
        if !host.expanded(&format!("fit_target_{k}"), &title, true) {
            continue;
        }
        let ids = ["x", "y", "z", "angle", "remove"].map(|c| format!("fit_target_{k}_{c}"));
        let [x, y, z] = &mut t.at;
        let mut fields = vec![Field::expr(&ids[0], "X", x, ""), Field::expr(&ids[1], "Y", y, "")];
        if !flat {
            fields.push(Field::expr(&ids[2], "Z", z, ""));
        }
        fields.push(
            Field::expr(&ids[3], tr!("fit_linkage.angle"), &mut t.angle, tr!("fit_linkage.any_angle")).with_help(tr!("fit_linkage.angle_help")),
        );
        let mut remove = false;
        if count > 1 {
            fields.push(Field::action(&ids[4], tr!("fit_linkage.remove_target"), true, &mut remove));
        }
        enter |= host.show(fields);
        if remove {
            gone = Some(k);
        }
    }
    if let Some(k) = gone {
        f.targets.remove(k);
    }
    let mut add = false;
    host.show([Field::action("fit_add_target", tr!("fit_linkage.add_target"), count < MOST_TARGETS, &mut add)]);
    if add {
        f.targets.push(TargetRow::default());
    }
    enter
}

/// The parameters that can vary and have no row yet.
fn parameters(s: &Session, rows: &[VaryRow]) -> Vec<(String, ValueKind, f64)> {
    let (values, _) = s.doc.param_values();
    let own = s.doc.params.iter().filter(|p| !p.model && expr::references(&p.expr).is_empty() && !s.doc.is_driven_param(&p.name));
    own.filter(|p| matches!(p.kind(), ValueKind::Length | ValueKind::Angle | ValueKind::Unitless))
        .filter(|p| !rows.iter().any(|v| matches!(&v.what, What::Parameter(n, _) if *n == p.name)))
        .filter_map(|p| Some((p.name.clone(), p.kind(), expr::reported_value(*values.get(&p.name)?))))
        .collect()
}

fn dimensions(s: &Session, host: &mut impl ToolBody, f: &mut FitForm, fixed: Option<&str>) -> bool {
    let mut enter = false;
    if !host.expanded("fit_vary", tr!("fit_linkage.vary"), true) {
        return false;
    }
    let both = |d| f.vary.iter().any(|v| v.what == What::Dimension(d));
    if both(LinkageDimension::Crank) && both(LinkageDimension::Rocker) {
        host.show([Field::toggle("fit_equal", tr!("fit_linkage.equal"), &mut f.equal).with_help(tr!("fit_linkage.equal_help"))]);
    }
    if let Some(why) = fixed {
        host.show([Field::hint("fit_fixed", why)]);
    }
    let named: Vec<(String, bool)> = f.vary.iter().map(|v| (f.name(v).0, f.follows(v))).collect();
    for (k, (v, (name, follows))) in f.vary.iter_mut().zip(&named).enumerate() {
        if *follows {
            continue;
        }
        let ids = ["on", "min", "max"].map(|c| format!("fit_vary_{k}_{c}"));
        host.show([Field::toggle(&ids[0], name, &mut v.on)]);
        if v.on {
            enter |= host
                .show([Field::expr(&ids[1], tr!("fit_linkage.min"), &mut v.min, ""), Field::expr(&ids[2], tr!("fit_linkage.max"), &mut v.max, "")]);
        }
    }
    let more = parameters(s, &f.vary);
    if !more.is_empty() {
        let options: Vec<&str> = std::iter::once(tr!("fit_linkage.choose_parameter")).chain(more.iter().map(|(n, ..)| n.as_str())).collect();
        let mut add = 0;
        host.show([
            Field::choice("fit_add_parameter", tr!("fit_linkage.add_parameter"), &mut add, &options).with_help(tr!("fit_linkage.add_parameter_help"))
        ]);
        if let Some((name, kind, now)) = add.checked_sub(1).and_then(|i| more.get(i)) {
            let by = if *now == 0.0 { 10.0 } else { now.abs() * 0.25 };
            let text = |v: f64| shown_as(s, *kind, v);
            f.vary.push(VaryRow { what: What::Parameter(name.clone(), *kind), on: true, min: text(now - by), max: text(now + by) });
        }
    }
    enter
}

fn verdict(v: LinkageVerdict) -> &'static str {
    match v {
        LinkageVerdict::Fits => tr!("fit_linkage.fits"),
        LinkageVerdict::NotVerified => tr!("fit_linkage.not_verified"),
        LinkageVerdict::Misses => tr!("fit_linkage.misses"),
        LinkageVerdict::Breaks => tr!("fit_linkage.breaks"),
        LinkageVerdict::Jumps => tr!("fit_linkage.jumps"),
        LinkageVerdict::Fails => tr!("fit_linkage.fails"),
    }
}

/// The name and value of what a result sets.
fn set_text(s: &Session, v: &LinkageSet) -> (String, String) {
    if let Some(name) = &v.parameter {
        let kind = s.doc.param(name).map_or(ValueKind::Unitless, |p| p.kind());
        return (name.clone(), shown_as(s, kind, v.value));
    }
    let names: Vec<&str> = v.dimensions.iter().flatten().map(|d| named(*d)).collect();
    (names.join(", "), shown_as(s, ValueKind::Length, v.value))
}

fn results(app: &SolveApp, host: &mut impl ToolBody, f: &mut FitForm) {
    let Some(found) = f.found.clone() else { return };
    let s = &app.session;
    let fit = match &found.answer {
        Ok(a) => &a.0,
        Err(why) => return host.note([Field::warning("fit_failed", why)]),
    };
    let length = |v: f64| shown_as(s, ValueKind::Length, v);
    if let Some(search) = fit.search.as_ref().filter(|x| !x.complete) {
        let text = tr!("fit_linkage.incomplete", done = &search.starts_done.to_string(), starts = &search.starts.to_string());
        host.show([Field::warning("fit_incomplete", &text)]);
    }
    let labels: Vec<String> = fit
        .candidates
        .iter()
        .enumerate()
        .map(|(k, c)| tr!("fit_linkage.result", n = &(k + 1).to_string(), verdict = verdict(c.verdict), error = &length(c.worst_error)))
        .collect();
    if labels.is_empty() {
        return host.note([Field::warning("fit_none", tr!("fit_linkage.none"))]);
    }
    let options: Vec<&str> = labels.iter().map(String::as_str).collect();
    let was = f.chosen;
    host.show([Field::choice("fit_result", tr!("fit_linkage.results"), &mut f.chosen, &options)]);
    if f.chosen != was {
        f.show_first();
        host.request_repaint();
    }
    let Some(c) = fit.candidates.get(f.chosen) else { return };
    let worst = tr!("fit_linkage.worst", error = &length(c.worst_error), n = &c.worst_target.to_string());
    let text = format!("{}. {worst}", verdict(c.verdict));
    host.show([if c.verdict == LinkageVerdict::Fits { Field::status("fit_verdict", &text) } else { Field::warning("fit_verdict", &text) }]);
    if c.verdict == LinkageVerdict::Misses && !c.can_be_set() {
        host.show([Field::warning("fit_unconfirmed", tr!("fit_linkage.unconfirmed"))]);
    }
    for (k, v) in c.set.iter().enumerate() {
        let (name, value) = set_text(s, v);
        host.show([Field::value(&format!("fit_set_{k}"), &name, &value)]);
    }
    if let Some([angle, at]) = c.least_transmission {
        let text = tr!("fit_linkage.at_angle", value = &degrees(angle), angle = &degrees(at));
        host.show([Field::value("fit_transmission_least", tr!("fit_linkage.transmission"), &text)]);
    }
    for (k, h) in c.hits.iter().enumerate() {
        let name = tr!("fit_linkage.target", n = &(k + 1).to_string());
        let text = tr!("fit_linkage.error_at", error = &length(h.error), angle = &degrees(h.angle));
        host.show([Field::value(&format!("fit_hit_{k}"), &name, &text)]);
    }
    for (k, p) in c.problems.iter().enumerate() {
        let what = match p.kind {
            LinkageProblemKind::Open => tr!("fit_linkage.open").to_owned(),
            LinkageProblemKind::DeadPoint => tr!("fit_linkage.dead_point").to_owned(),
            LinkageProblemKind::Limit => tr!("fit_linkage.limit", joint = p.joint.as_deref().unwrap_or_default()),
            LinkageProblemKind::Transmission => tr!("fit_linkage.low_transmission").to_owned(),
            LinkageProblemKind::NotReached => tr!("fit_linkage.not_reached").to_owned(),
            LinkageProblemKind::Replay => tr!("fit_linkage.replay").to_owned(),
        };
        let text = tr!("fit_linkage.problem", what = &what, from = &degrees(p.from), to = &degrees(p.to));
        let mut show = false;
        let id = format!("fit_problem_{k}");
        host.show([Field::warning(&id, &text), Field::action(&format!("{id}_show"), tr!("fit_linkage.show_pose"), true, &mut show)]);
        if show {
            f.pose = p.from;
            host.request_repaint();
        }
    }
    let ends = c.hits.iter().map(|h| h.angle).chain(found.asked.get("from").and_then(Value::as_f64)).chain([f.pose]);
    let (lo, hi) = ends.fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), v| (lo.min(v), hi.max(v)));
    let mut changed = false;
    host.show([
        Field::value("fit_pose_value", tr!("fit_linkage.pose"), &degrees(f.pose)),
        Field::control(
            "fit_pose",
            Control::Scrub { value: &mut f.pose, range: lo..=hi.max(lo + 1e-6), target: "fit_linkage:pose", changed: &mut changed },
        ),
    ]);
    if changed {
        host.request_repaint();
    }
    host.show([Field::hint("fit_not_checked", tr!("fit_linkage.interference"))]);
    if c.set.iter().any(|v| v.dimensions.is_some()) {
        host.show([Field::hint("fit_shapes", tr!("fit_linkage.shapes"))]);
    }
}

/// The targets, the path and the linkage at the pose chosen, over the view.
pub(super) fn overlay(s: &Session, painter: &egui::Painter, proj: &Proj, f: &FitForm) {
    let Some((_, now)) = f.linkage() else { return };
    let t = Tokens::get();
    let on = |p: Vec3| proj.to_screen(p).filter(|p| p.x.is_finite() && p.y.is_finite());
    let line = |a: Vec3, b: Vec3| Some([on(a)?, on(b)?]);
    let found = f.candidate(s).zip(f.found.as_ref().and_then(|x| x.answer.as_ref().ok()));
    if let Some((c, _)) = found {
        let path: Vec<egui::Pos2> = c.path.iter().filter_map(|p| on(Vec3::new(p[0], p[1], p[2]))).collect();
        painter.add(egui::Shape::line(path, Stroke::new(2.0, t.preview_sketch)));
        for h in &c.hits {
            if let Some(p) = on(Vec3::new(h.at[0], h.at[1], h.at[2])) {
                painter.circle_filled(p, 3.0, t.preview_sketch);
            }
        }
    }
    let drawn = match found {
        Some((_, a)) => a.1.pose(Some(f.chosen), f.pose),
        None => now.pose(None, f.pose),
    };
    if let Some(pose) = drawn {
        let ink = if pose.closes { t.preview_new } else { t.warning };
        let [a, b, c, d] = pose.pins;
        if let Some(l) = line(a, d) {
            painter.extend(ui_kit::dashed_line(&l, painter.clip_rect(), Stroke::new(1.5, ink), 6.0, 4.0));
        }
        for (p, q) in [(a, b), (b, c), (d, c), (b, pose.marker), (c, pose.marker)] {
            if let Some(l) = line(p, q) {
                painter.line_segment(l, Stroke::new(2.5, ink));
            }
        }
        for p in [a, b, c, d].into_iter().filter_map(on) {
            painter.circle(p, 4.0, t.glyph_bg, Stroke::new(1.5, ink));
        }
        if let Some(p) = on(pose.marker) {
            painter.circle_filled(p, 4.5, ink);
        }
    }
    for (k, row) in f.targets.iter().enumerate() {
        let read = |v: &String| crate::length_input::eval(&s.doc, v, ValueKind::Length).ok();
        let [x, y, z] = &row.at;
        let (Some(x), Some(y), z) = (read(x), read(y), read(z)) else { continue };
        let Some(z) = z.or_else(|| now.is_flat().then_some(0.0)) else { continue };
        if let Some(p) = on(now.target(Vec3::new(x, y, z))) {
            painter.circle_stroke(p, 6.5, Stroke::new(3.5, t.glyph_bg));
            painter.circle_stroke(p, 6.5, Stroke::new(1.75, t.accent));
            let at = p + egui::vec2(13.0, -11.0);
            paint_dim_pill(painter, at, &(k + 1).to_string(), FontId::proportional(t.font_small), t.accent, &t);
        }
    }
}

#[cfg(test)]
#[path = "dialogs_fit_linkage_tests.rs"]
mod tests;
