//! The Motion Envelope dialog takes shared viewport picks and displays the engine's swept solid.

use std::sync::{Arc, Mutex, Weak, mpsc};
use std::time::Duration;

use cad_values::Vec3;
use serde_json::{Value, json};
use solidcraft_engine::doc::{Document, expr::Kind as ValueKind, joints::JointKind, progress::Progress};
use solidcraft_engine::geom::Mesh;
use solidcraft_engine::schema::motion_envelope::{
    MotionEnvelopeInterference, MotionEnvelopeInterferenceStatus, MotionEnvelopeList, MotionEnvelopeMesh, MotionEnvelopeResult,
};
use solidcraft_engine::{Sel, Session};

use crate::SolveApp;
use crate::dialogs::tool_body::ToolBody;
use crate::length_input;
use crate::selection::SelInput;
use crate::tool_form::Field;

pub(super) const COMMAND: &str = "inspect.motion_envelope";
const SAVE: &str = "inspect.motion_envelope.save";
const SHOW: &str = "inspect.motion_envelope.show";
const LIST: &str = "inspect.motion_envelope.list";
const DELETE: &str = "inspect.motion_envelope.delete";

#[derive(Debug, Clone, Default)]
pub struct Form {
    joint: Option<u64>,
    from: String,
    to: String,
    name: String,
    /// A named analysis just opened, and the inputs it loaded into the editable fields.
    loaded: Option<(String, Result<Value, String>)>,
    result: Option<(Read, Arc<Reply>)>,
    worker: Option<(Read, Arc<Worker>)>,
    saved_choice: Option<String>,
    saved_error: Option<String>,
}

impl Form {
    pub(crate) fn length_fields(&mut self) -> Vec<&mut String> {
        [&mut self.from, &mut self.to].into_iter().filter(|value| !value.trim().is_empty()).collect()
    }
}

#[derive(Debug, Clone)]
struct Read {
    id: &'static str,
    params: Value,
    doc: Weak<Document>,
    revision: u64,
}

impl Read {
    fn new(session: &Session, id: &'static str, params: Value) -> Self {
        Self { id, params, doc: Arc::downgrade(&session.doc), revision: session.revision }
    }

    fn is_current(&self, session: &Session) -> bool {
        self.revision == session.revision && self.doc.ptr_eq(&Arc::downgrade(&session.doc))
    }

    fn matches(&self, other: &Self) -> bool {
        self.revision == other.revision && self.doc.ptr_eq(&other.doc) && self.id == other.id && self.params == other.params
    }
}

type Reply = Result<Shown, String>;

#[derive(Debug)]
struct Worker {
    progress: Arc<Progress>,
    reply: Mutex<mpsc::Receiver<Reply>>,
    started: f64,
}

impl Drop for Worker {
    fn drop(&mut self) {
        self.progress.cancel();
    }
}

#[derive(Debug)]
pub(super) struct Shown {
    pub mesh: Mesh,
    pub interferences: Vec<MotionEnvelopeInterference>,
    from: f64,
    to: f64,
    volume_mm3: f64,
}

fn slider(session: &Session, id: u64) -> Option<&solidcraft_engine::doc::joints::Joint> {
    session.doc.assembly.joints.iter().find(|j| j.id == id && j.kind == JointKind::Slider && !j.suppressed)
}

pub(super) fn form(app: &SolveApp) -> Form {
    let joint = app
        .tree
        .picked_joints
        .iter()
        .find_map(|id| slider(&app.session, *id).map(|j| j.id))
        .or_else(|| app.session.doc.assembly.joints.iter().find(|j| j.kind == JointKind::Slider && !j.suppressed).map(|j| j.id));
    Form { joint, ..Form::default() }
}

fn position(doc: &Document, value: &str) -> Result<Option<f64>, String> {
    if value.trim().is_empty() {
        return Ok(None);
    }
    length_input::no_definition(value, tr!("motion_envelope.position"))?;
    length_input::eval(doc, value, ValueKind::Length).map(Some).map_err(|e| e.to_string())
}

fn params(session: &Session, f: &Form, inputs: &[SelInput]) -> Result<Value, String> {
    let body = super::body_of(crate::selection::items(inputs, 0).first().ok_or(tr!("motion_envelope.pick_body"))?)
        .ok_or(tr!("motion_envelope.pick_body"))?;
    let joint = f.joint.and_then(|id| slider(session, id)).ok_or(tr!("motion_envelope.pick_joint"))?;
    let against: Vec<&str> = crate::selection::items(inputs, 1).iter().filter_map(super::body_of).collect();
    let from = position(&session.doc, &f.from)?;
    let to = position(&session.doc, &f.to)?;
    Ok(json!({"body":body, "joint":solidcraft_engine::doc::ids::encode(joint.id), "from":from, "to":to, "against":against}))
}

pub(super) fn commands(session: &Session, f: &Form, inputs: &[SelInput]) -> Result<Vec<(String, Value)>, String> {
    if f.name.trim().is_empty() {
        return Err(tr!("motion_envelope.enter_name").into());
    }
    let mut p = params(session, f, inputs)?;
    p["name"] = json!(f.name.trim());
    Ok(vec![(SAVE.into(), p)])
}

pub(super) fn can_save(session: &Session, f: &Form, inputs: &[SelInput]) -> bool {
    f.worker.is_none() && commands(session, f, inputs).is_ok()
}

fn request(session: &Session, f: &Form, inputs: &[SelInput]) -> Result<Read, String> {
    let p = params(session, f, inputs);
    if let Some((name, initial)) = &f.loaded
        && *initial == p
    {
        return Ok(Read::new(session, SHOW, json!({"name":name})));
    }
    p.map(|p| Read::new(session, COMMAND, p))
}

fn compute(mut scratch: Session, read: &Read) -> Reply {
    let value = scratch.execute(read.id, &read.params).map_err(|e| e.to_string())?;
    let MotionEnvelopeResult { mesh, interferences, from, to, volume_mm3, .. } = serde_json::from_value(value).map_err(|e| e.to_string())?;
    let MotionEnvelopeMesh { vertices, triangles } = mesh;
    let mesh = Mesh { positions: vertices.into_iter().map(|[x, y, z]| Vec3::new(x, y, z)).collect(), triangles, ..Default::default() };
    Ok(Shown { mesh, interferences, from, to, volume_mm3 })
}

fn begin(app: &SolveApp, f: &mut Form, read: Read) {
    f.result = None;
    #[cfg(not(target_arch = "wasm32"))]
    if app.apply_off_thread.is_some() {
        let progress = Arc::new(Progress::default());
        let watcher = Arc::clone(&progress);
        let scratch = app.session.scratch();
        let command = read.clone();
        let (send, reply) = mpsc::channel();
        if solidcraft_engine::kernel::kernel_thread("motion envelope")
            .spawn(move || {
                let result = solidcraft_engine::doc::progress::watch(watcher, || compute(scratch, &command));
                let _ = send.send(result);
            })
            .is_ok()
        {
            f.worker = Some((read, Arc::new(Worker { progress, reply: Mutex::new(reply), started: crate::now_ms() })));
            return;
        }
        f.result = Some((read, Arc::new(Err(tr!("motion_envelope.worker_failed").to_string()))));
        return;
    }
    f.result = Some((read.clone(), Arc::new(compute(app.session.scratch(), &read))));
}

fn accept_saved(app: &mut SolveApp, f: &mut Form, inputs: &mut [SelInput], name: &str) -> Result<(), String> {
    let list: MotionEnvelopeList = serde_json::from_value(app.run(LIST, json!({}))?).map_err(|e| e.to_string())?;
    let item = list.envelopes.into_iter().find(|it| it.name == name).ok_or(tr!("motion_envelope.missing"))?;
    if let [moving, obstacles, ..] = inputs {
        moving.items = vec![Sel::Body { name: item.body }];
        obstacles.items = item.against.into_iter().map(|name| Sel::Body { name }).collect();
    }
    f.worker = None;
    f.joint = app
        .session
        .doc
        .assembly
        .joints
        .iter()
        .find(|j| j.name == item.joint || solidcraft_engine::doc::ids::encode(j.id) == item.joint)
        .map(|j| j.id);
    f.from = length_input::model(&app.session.doc, item.from);
    f.to = length_input::model(&app.session.doc, item.to);
    f.name = item.name.clone();
    f.saved_choice = Some(item.name.clone());
    f.loaded = Some((item.name.clone(), params(&app.session, f, inputs)));
    begin(app, f, Read::new(&app.session, SHOW, json!({"name":item.name})));
    Ok(())
}

/// Open a saved analysis from the browser, in the same panel as a new one from the ribbon.
pub(crate) fn open(app: &mut SolveApp, name: &str) {
    app.start(COMMAND);
    let Some(mut dialog) = app.dialog.take() else { return };
    if let crate::dialogs::Kind::Assembly(super::Asm::MotionEnvelope(f)) = &mut dialog.kind
        && let Err(error) = accept_saved(app, f, &mut dialog.inputs, name)
    {
        f.saved_error = Some(error);
    }
    app.dialog = Some(dialog);
}

fn poll(f: &mut Form, read: Option<&Read>, host: &mut impl ToolBody) {
    if f.result.as_ref().is_some_and(|(done, _)| read.is_none_or(|read| !done.matches(read))) {
        f.result = None;
    }
    let Some((pending, worker)) = f.worker.take() else { return };
    if read.is_none_or(|read| !pending.matches(read)) {
        return;
    }
    let result = worker.reply.lock().map_or(Err(mpsc::TryRecvError::Disconnected), |rx| rx.try_recv());
    match result {
        Ok(reply) => f.result = Some((pending, Arc::new(reply))),
        Err(mpsc::TryRecvError::Disconnected) => f.result = Some((pending, Arc::new(Err(tr!("motion_envelope.worker_failed").to_string())))),
        Err(mpsc::TryRecvError::Empty) => {
            f.worker = Some((pending, worker));
            host.request_frame_after(Duration::from_millis(100));
        }
    }
}

pub(super) fn rows(app: &mut SolveApp, host: &mut impl ToolBody, f: &mut Form, inputs: &mut [SelInput]) -> bool {
    let sliders: Vec<_> = app.session.doc.assembly.joints.iter().filter(|j| j.kind == JointKind::Slider && !j.suppressed).collect();
    if sliders.is_empty() {
        host.show([Field::hint("envelope_no_slider", tr!("motion_envelope.pick_joint"))]);
    } else {
        let options: Vec<_> = std::iter::once(tr!("motion_envelope.choose_slider")).chain(sliders.iter().map(|j| j.name.as_str())).collect();
        let mut index = sliders.iter().position(|j| Some(j.id) == f.joint).map_or(0, |i| i + 1);
        host.show([Field::choice("envelope_joint", tr!("motion_envelope.slider"), &mut index, &options)]);
        f.joint = index.checked_sub(1).and_then(|i| sliders.get(i)).map(|j| j.id);
    }
    let limits = f.joint.and_then(|id| slider(&app.session, id)).and_then(|j| j.limits.first().copied().flatten());
    let hint = tr!("motion_envelope.position");
    let from_hint = limits.map_or_else(|| hint.to_string(), |(min, _)| length_input::shown(&app.session.doc, min));
    let to_hint = limits.map_or_else(|| hint.to_string(), |(_, max)| length_input::shown(&app.session.doc, max));
    host.show([Field::expr("envelope_from", "From", &mut f.from, &from_hint), Field::expr("envelope_to", "To", &mut f.to, &to_hint)]);
    let read = request(&app.session, f, inputs);
    poll(f, read.as_ref().ok(), host);
    let mut compute_or_cancel = false;
    let label = if let Some((_, worker)) = &f.worker {
        let seconds = ((crate::now_ms() - worker.started) / 1000.0).floor().max(0.0);
        host.show([Field::hint("envelope_working", &tr!("dialog.computing", seconds = &format!("{seconds:.0}")))]);
        tr!("ui.cancel")
    } else if f.result.is_some() {
        tr!("dialog.compute_again")
    } else {
        tr!("dialog.compute")
    };
    host.show([
        Field::action("envelope_compute", label, read.is_ok() || f.worker.is_some(), &mut compute_or_cancel).target("motion_envelope:compute")
    ]);
    if compute_or_cancel {
        if f.worker.take().is_none()
            && let Ok(read) = read
        {
            begin(app, f, read);
        }
        host.request_frame_after(Duration::ZERO);
    } else if let Err(error) = read {
        host.show([Field::hint("envelope_input", &error)]);
    }
    if let Some((_, result)) = &f.result {
        match result.as_ref() {
            Ok(shown) => report(app, host, shown),
            Err(error) => {
                host.show([Field::error_status("envelope_error", solidcraft_ui_text::tr_label(error))]);
            }
        }
    }
    let enter = host.show([Field::text("envelope_name", "Name", &mut f.name, "").target("motion_envelope:name")]);
    saved_rows(app, host, f, inputs);
    enter
}

fn saved_rows(app: &mut SolveApp, host: &mut impl ToolBody, f: &mut Form, inputs: &mut [SelInput]) {
    let names: Vec<String> = app.session.doc.saved_motion_envelopes.iter().map(|it| it.name.clone()).collect();
    if !names.is_empty() {
        let mut index = names.iter().position(|n| Some(n) == f.saved_choice.as_ref()).unwrap_or(0);
        let names_ref: Vec<&str> = names.iter().map(String::as_str).collect();
        let (mut show, mut delete) = (false, false);
        host.show([
            Field::choice("envelope_saved", tr!("motion_envelope.saved"), &mut index, &names_ref),
            Field::action("envelope_open", tr!("motion_envelope.open"), f.worker.is_none(), &mut show).target("motion_envelope:open"),
            Field::action("envelope_delete", "Delete", f.worker.is_none(), &mut delete).target("motion_envelope:delete"),
        ]);
        let Some(name) = names.get(index) else { return };
        f.saved_choice = Some(name.clone());
        if show {
            f.saved_error = accept_saved(app, f, inputs, name).err();
            host.request_frame_after(Duration::ZERO);
        } else if delete {
            f.saved_error = app.run(DELETE, json!({"name":name})).err();
            if f.saved_error.is_none() && f.loaded.as_ref().is_some_and(|(loaded, _)| loaded == name) {
                f.loaded = None;
                f.result = None;
                f.name.clear();
            }
        }
    }
    if let Some(error) = &f.saved_error {
        host.show([Field::error_status("envelope_saved_error", error)]);
    }
}

fn report(app: &SolveApp, host: &mut impl ToolBody, shown: &Shown) {
    let from = length_input::shown(&app.session.doc, shown.from);
    let to = length_input::shown(&app.session.doc, shown.to);
    let range = tr!("motion_envelope.range", from = &from, to = &to);
    let (scale, unit) = crate::prefs::unit_scale(&app.session.doc.units);
    let volume = format!("{:.3} {unit}³", shown.volume_mm3 * scale.powi(3));
    host.show([
        Field::status("envelope_range", &range).target("motion_envelope:result"),
        Field::value("envelope_volume", tr!("motion_envelope.volume"), &volume),
    ]);
    for (i, item) in shown.interferences.iter().enumerate() {
        let id = format!("envelope_result_{i}");
        match item.status {
            MotionEnvelopeInterferenceStatus::Intersects => {
                host.show([Field::error_status(&id, &tr!("motion_envelope.intersects", body = &item.body))]);
            }
            MotionEnvelopeInterferenceStatus::Clear => {
                host.show([Field::status(&id, &tr!("motion_envelope.clear", body = &item.body))]);
            }
            MotionEnvelopeInterferenceStatus::Unchecked => {
                let reason = item.reason.as_deref().unwrap_or("");
                host.show([Field::warning(&id, &tr!("motion_envelope.unchecked", body = &item.body, reason = reason))]);
            }
        }
    }
}

pub(super) fn shown<'a>(session: &Session, f: &'a Form, inputs: &[SelInput]) -> Option<&'a Shown> {
    let (done, result) = f.result.as_ref()?;
    if !done.is_current(session) || !request(session, f, inputs).is_ok_and(|read| done.matches(&read)) {
        return None;
    }
    result.as_ref().as_ref().ok()
}
