//! The Motion Envelope dialog takes shared viewport picks and displays the engine's swept solid.

use std::sync::{Arc, Mutex, Weak, mpsc};
use std::time::Duration;

use cad_geom::det::DetMath;
use cad_values::Vec3;
use serde_json::{Value, json};
use solidcraft_engine::doc::{
    Document, MotionEnvelopeBodyRef, SavedMotionEnvelope, expr::Kind as ValueKind, ids, joints::JointKind, progress::Progress,
};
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
    from: Endpoint,
    to: Endpoint,
    name: String,
    loaded: Option<Loaded>,
    result: Option<(Read, Arc<Reply>)>,
    worker: Option<(Read, Arc<Worker>)>,
    saved_choice: Option<String>,
    saved_error: Option<String>,
}

impl Form {
    pub(crate) fn length_fields(&mut self) -> Vec<&mut String> {
        [&mut self.from, &mut self.to]
            .into_iter()
            .filter(|end| !end.text.trim().is_empty() && end.unchanged().is_none())
            .map(|end| &mut end.text)
            .collect()
    }
}

#[derive(Debug, Clone, Default)]
struct Endpoint {
    text: String,
    /// The rounded text displayed on open and the exact value it represents in millimetres.
    saved: Option<(String, f64)>,
}

impl Endpoint {
    fn saved(doc: &Document, mm: f64) -> Self {
        let text = length_input::model(doc, mm);
        Self { saved: Some((text.clone(), mm)), text }
    }

    fn unchanged(&self) -> Option<f64> {
        self.saved.as_ref().filter(|(text, _)| *text == self.text).map(|(_, mm)| *mm)
    }

    fn value(&self, doc: &Document) -> Result<Option<f64>, String> {
        if let Some(mm) = self.unchanged() {
            return Ok(Some(mm));
        }
        if self.text.trim().is_empty() {
            return Ok(None);
        }
        length_input::no_definition(&self.text, tr!("motion_envelope.position"))?;
        length_input::eval(doc, &self.text, ValueKind::Length).map(Some).map_err(|e| e.to_string())
    }
}

/// The saved identities, and the draft inputs that were read from them.
#[derive(Debug, Clone)]
struct Loaded {
    spec: SavedMotionEnvelope,
    draft: Result<Value, String>,
    body_names: Vec<String>,
    checked: Weak<Document>,
    missing_bodies: bool,
}

impl Loaded {
    fn current<'a>(&self, doc: &'a Document) -> Option<&'a SavedMotionEnvelope> {
        doc.saved_motion_envelopes.iter().find(|saved| saved.name == self.spec.name)
    }

    fn still_saved(&self, doc: &Document, missing: bool) -> bool {
        let Some(current) = self.current(doc) else { return false };
        if *current == self.spec {
            return true;
        }
        // A missing marker keeps the same saved input, but tells Show never to use its old name.
        let same_ref = |a: &MotionEnvelopeBodyRef, b: &MotionEnvelopeBodyRef| a.feature == b.feature && a.path == b.path && a.name == b.name;
        missing
            && current.joint == self.spec.joint
            && current.from == self.spec.from
            && current.to == self.spec.to
            && same_ref(&current.body, &self.spec.body)
            && current.against.len() == self.spec.against.len()
            && current.against.iter().zip(&self.spec.against).all(|(a, b)| same_ref(a, b))
    }

    /// If the design changed while the form was open, the names in its picks can now refer to
    /// different bodies. Match each original name to the exact identity it was loaded with.
    fn has_missing_bodies(&self, session: &Session) -> bool {
        if self.missing_bodies || self.checked.ptr_eq(&Arc::downgrade(&session.doc)) {
            return self.missing_bodies;
        }
        let marked_missing = |spec: &SavedMotionEnvelope| spec.body.missing || spec.against.iter().any(|body| body.missing);
        if marked_missing(&self.spec) || self.current(&session.doc).is_some_and(marked_missing) {
            return true;
        }
        let Ok(world) = session.world_state() else { return true };
        let paths = solidcraft_engine::doc::world_body_paths(&session.placed_document(), &session.model.state());
        let refs = std::iter::once(&self.spec.body).chain(&self.spec.against);
        paths.len() != world.bodies.len()
            || refs.zip(&self.body_names).any(|(reference, name)| {
                !world.bodies.iter().zip(&paths).any(|(body, path)| {
                    body.name == *name && body.feature == reference.feature && body.definition_name() == reference.name && *path == reference.path
                })
            })
    }

    fn refresh(&mut self, session: &Session) {
        self.missing_bodies = self.has_missing_bodies(session);
        self.checked = Arc::downgrade(&session.doc);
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

fn params(session: &Session, f: &Form, inputs: &[SelInput]) -> Result<Value, String> {
    let body = super::body_of(crate::selection::items(inputs, 0).first().ok_or(tr!("motion_envelope.pick_body"))?)
        .ok_or(tr!("motion_envelope.pick_body"))?;
    let joint = f.joint.and_then(|id| slider(session, id)).ok_or(tr!("motion_envelope.pick_joint"))?;
    let against: Vec<&str> = crate::selection::items(inputs, 1).iter().filter_map(super::body_of).collect();
    let from = f.from.value(&session.doc)?;
    let to = f.to.value(&session.doc)?;
    Ok(json!({"body":body, "joint":ids::encode(joint.id), "from":from, "to":to, "against":against}))
}

pub(super) fn commands(session: &Session, f: &Form, inputs: &[SelInput]) -> Result<Vec<(String, Value)>, String> {
    if let Some((_, worker)) = &f.worker {
        return Err(computing(worker));
    }
    if f.loaded.as_ref().is_some_and(|loaded| loaded.has_missing_bodies(session)) {
        return Err(tr!("motion_envelope.missing_bodies").into());
    }
    if f.name.trim().is_empty() {
        return Err(tr!("motion_envelope.enter_name").into());
    }
    let mut p = params(session, f, inputs)?;
    p["name"] = json!(f.name.trim());
    Ok(vec![(SAVE.into(), p)])
}

pub(super) fn can_save(session: &Session, f: &Form, inputs: &[SelInput]) -> bool {
    commands(session, f, inputs).is_ok()
}

fn request(session: &Session, f: &Form, inputs: &[SelInput]) -> Result<Read, String> {
    let p = params(session, f, inputs);
    if let Some(loaded) = &f.loaded {
        let missing = loaded.has_missing_bodies(session);
        if (missing || loaded.draft == p) && loaded.still_saved(&session.doc, missing) {
            return Ok(Read::new(session, SHOW, json!({"name":loaded.spec.name})));
        }
        if missing {
            return Err(tr!("motion_envelope.missing_bodies").into());
        }
    }
    p.map(|p| Read::new(session, COMMAND, p))
}

fn computing(worker: &Worker) -> String {
    let seconds = ((crate::now_ms() - worker.started) / 1000.0).floor().max(0.0);
    tr!("dialog.computing", seconds = &format!("{seconds:.0}"))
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
        #[cfg(test)]
        let gate = app.apply_gate.clone();
        if solidcraft_engine::kernel::kernel_thread("motion envelope")
            .spawn(move || {
                let result = solidcraft_engine::doc::progress::watch(watcher, || compute(scratch, &command));
                #[cfg(test)]
                if let Some(gate) = gate
                    && let Ok(release) = gate.lock()
                {
                    let _ = release.recv();
                }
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
    let spec = app.session.doc.saved_motion_envelopes.iter().find(|saved| saved.name == name).cloned().ok_or(tr!("motion_envelope.missing"))?;
    let body_names = std::iter::once(item.body.clone()).chain(item.against.iter().cloned()).collect();
    if let [moving, obstacles, ..] = inputs {
        moving.items.clear();
        obstacles.items.clear();
        if !item.has_missing_bodies {
            moving.items = vec![Sel::Body { name: item.body }];
            obstacles.items = item.against.into_iter().map(|name| Sel::Body { name }).collect();
        }
    }
    f.worker = None;
    f.joint = ids::decode(&item.joint).or_else(|| app.session.doc.assembly.joints.iter().find(|j| j.name == item.joint).map(|j| j.id));
    f.from = Endpoint::saved(&app.session.doc, spec.from);
    f.to = Endpoint::saved(&app.session.doc, spec.to);
    // Save trims names. A legacy padded name must not silently replace a differently saved
    // analysis with its trimmed name.
    f.name = if item.name.trim() == item.name { item.name.clone() } else { String::new() };
    f.saved_choice = Some(item.name.clone());
    let draft = params(&app.session, f, inputs);
    f.loaded = Some(Loaded { spec, draft, body_names, checked: Arc::downgrade(&app.session.doc), missing_bodies: item.has_missing_bodies });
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
    let missing = f.loaded.as_mut().is_some_and(|loaded| {
        loaded.refresh(&app.session);
        loaded.missing_bodies
    });
    if missing {
        for input in inputs.iter_mut() {
            input.items.clear();
        }
        host.show([Field::warning("envelope_missing_bodies", tr!("motion_envelope.missing_bodies"))]);
    }
    let sliders: Vec<_> = app.session.doc.assembly.joints.iter().filter(|j| j.kind == JointKind::Slider && !j.suppressed).collect();
    if sliders.is_empty() {
        host.show([Field::hint("envelope_no_slider", tr!("motion_envelope.pick_joint"))]);
    } else {
        let options: Vec<_> = std::iter::once(tr!("motion_envelope.choose_slider")).chain(sliders.iter().map(|j| j.name.as_str())).collect();
        let mut index = sliders.iter().position(|j| Some(j.id) == f.joint).map_or(0, |i| i + 1);
        host.show([Field::choice("envelope_joint", tr!("motion_envelope.slider"), &mut index, &options).enabled(!missing)]);
        f.joint = index.checked_sub(1).and_then(|i| sliders.get(i)).map(|j| j.id);
    }
    let limits = f.joint.and_then(|id| slider(&app.session, id)).and_then(|j| j.limits.first().copied().flatten());
    let hint = tr!("motion_envelope.position");
    let from_hint = limits.map_or_else(|| hint.to_string(), |(min, _)| length_input::shown(&app.session.doc, min));
    let to_hint = limits.map_or_else(|| hint.to_string(), |(_, max)| length_input::shown(&app.session.doc, max));
    host.show([
        Field::expr("envelope_from", "From", &mut f.from.text, &from_hint).enabled(!missing),
        Field::expr("envelope_to", "To", &mut f.to.text, &to_hint).enabled(!missing),
    ]);
    let read = request(&app.session, f, inputs);
    poll(f, read.as_ref().ok(), host);
    let mut compute_or_cancel = false;
    let label = if let Some((_, worker)) = &f.worker {
        host.show([Field::hint("envelope_working", &computing(worker))]);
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
    let enter = host.show([Field::text("envelope_name", "Name", &mut f.name, "").enabled(!missing).target("motion_envelope:name")]);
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
            if f.saved_error.is_none() && f.loaded.as_ref().is_some_and(|loaded| loaded.spec.name == *name) {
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
    let volume = format!("{:.3} {unit}³", shown.volume_mm3 * scale.det_powi(3));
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
