//! Arrange Annotations (#44981): from the menu of an annotation plane, a saved view, an annotation or a
//! plane dimension, a small window with OK and Cancel while the view shows every annotation at the place
//! `annotation.arrange` gives it. The places are found on a copy of the design, off the window's thread, and
//! OK runs the command: one undo step.

use std::sync::{Arc, Mutex, Weak};

use serde_json::{Value, json};
use solidcraft_engine::doc::{Document, ModelState};

use crate::SolveApp;
use crate::dialogs::{Dialog, Kind as DialogKind, tool_body::ToolBody};
use crate::tool_form::Field;

pub(crate) const COMMAND: &str = "annotation.arrange";

/// The most overlaps the window lists.
const LISTED: usize = 6;

/// What the window arranges, and what was found for the design as it is.
#[derive(Clone, Debug)]
pub(crate) struct Arrange {
    /// What `annotation.arrange` is asked.
    params: Value,
    /// The design and model state the places are found for.
    of: Option<(Weak<Document>, Weak<ModelState>)>,
    /// Where the copy's answer comes in.
    answer: Arc<Mutex<Option<Result<Found, String>>>>,
    found: Option<Result<Found, String>>,
}

/// An arrangement: the command's reply, and the design with it.
#[derive(Clone, Debug)]
struct Found {
    reply: Value,
    design: Arc<Document>,
}

impl Arrange {
    fn new(params: Value) -> Arrange {
        Arrange { params, of: None, answer: Arc::default(), found: None }
    }

    /// Whether what it has is of the design as it is.
    fn is_now(&self, app: &SolveApp) -> bool {
        let now = |(doc, state): &(Weak<Document>, Weak<ModelState>)| {
            doc.ptr_eq(&Arc::downgrade(&app.session.doc)) && state.ptr_eq(&Arc::downgrade(&app.session.model.state()))
        };
        self.of.as_ref().is_some_and(now)
    }

    /// Whether OK has something to do.
    pub(crate) fn ready(&self) -> bool {
        matches!(&self.found, Some(Ok(_)))
    }

    /// What OK runs.
    pub(crate) fn commands(&self) -> Vec<(String, Value)> {
        vec![(COMMAND.into(), self.params.clone())]
    }

    /// Finds the places on a copy of the session (the web has no threads: here).
    fn work_out(&mut self, app: &SolveApp) {
        self.of = Some((Arc::downgrade(&app.session.doc), Arc::downgrade(&app.session.model.state())));
        self.found = None;
        // An answer for the design as it was before comes in where nobody looks any more.
        self.answer = Arc::default();
        let (answer, params) = (self.answer.clone(), self.params.clone());
        let mut copy = crate::control_job::copy_session_for_read(&app.session, COMMAND);
        let find = move || {
            let mut dry = params.clone();
            dry["dry_run"] = json!(true);
            // Asked first without changing, for the design OK asks it of.
            let found = copy.execute(COMMAND, &dry).and_then(|reply| {
                copy.execute(COMMAND, &params)?;
                Ok(Found { reply, design: copy.doc.clone() })
            });
            if let Ok(mut slot) = answer.lock() {
                *slot = Some(found.map_err(|e| e.to_string()));
            }
        };
        #[cfg(not(target_arch = "wasm32"))]
        let started = std::thread::Builder::new().name("arrange annotations".into()).spawn(find).is_ok();
        #[cfg(target_arch = "wasm32")]
        let started = {
            find();
            true
        };
        if !started {
            self.found = Some(Err(tr!(app, "ui.arrange_pmi.failed").to_owned()));
        }
    }
}

/// Frame or datum feature `id` as the commands' `items` take it.
pub(crate) fn item_of(app: &SolveApp, id: u64) -> Value {
    if app.session.doc.annotations.datum(id).is_some() { json!({ "datum": id }) } else { json!({ "frame": id }) }
}

/// Whether `item`, as the commands take it, is pinned.
pub(crate) fn is_pinned(app: &SolveApp, item: &Value) -> bool {
    let annotations = &app.session.doc.annotations;
    match (item["plane"].as_u64(), item["dimension"].as_str()) {
        (Some(plane), Some(dimension)) => annotations.plane(plane).is_some_and(|p| p.sketch.pinned_places.dimensions.contains(dimension)),
        _ => {
            let id = item["frame"].as_u64().or_else(|| item["datum"].as_u64());
            id.is_some_and(|id| annotations.planes.iter().any(|p| p.sketch.pinned_places.items.contains(&id)))
        }
    }
}

/// Whether `dialog` is this window.
pub(crate) fn is(dialog: &Dialog) -> bool {
    matches!(&dialog.kind, DialogKind::ModelGdt(tool) if tool.arrange.is_some())
}

/// Opens the window on what `params` names, as `annotation.arrange` takes it.
pub(crate) fn start(app: &mut SolveApp, params: Value) {
    if app.dialog.is_some() {
        crate::dialogs::cancel(app);
        app.dialog = None;
    }
    app.tool = None;
    // The new places are right for the saved view, so that is what is looked at.
    if let Some(view) = params["view"].as_str().map(str::to_owned) {
        crate::browser::restore_saved_view(app, &view);
    }
    let tool = crate::model_gdt::Tool::arranging(Arrange::new(params));
    app.dialog = Some(Dialog::new(DialogKind::ModelGdt(Box::new(tool)), Vec::new()));
}

/// The design whose annotations the view shows: with the open window's new places, once they are found.
pub(crate) fn shown_design(app: &SolveApp) -> &Arc<Document> {
    let open = app.dialog.as_ref().and_then(|d| match &d.kind {
        DialogKind::ModelGdt(k) => k.arrange.as_ref(),
        _ => None,
    });
    match open.filter(|a| a.is_now(app)).and_then(|a| a.found.as_ref()) {
        Some(Ok(found)) => &found.design,
        _ => &app.session.doc,
    }
}

/// The window: how many annotations get another place, and what still overlaps.
pub(crate) fn rows(app: &SolveApp, host: &mut impl ToolBody, arrange: &mut Arrange) {
    if !arrange.is_now(app) {
        arrange.work_out(app);
    }
    let answer = arrange.answer.lock().ok().and_then(|mut slot| slot.take());
    if let Some(answer) = answer {
        arrange.found = Some(answer);
        // The view was painted before the window.
        host.request_repaint();
    }
    let reply = match &arrange.found {
        None => {
            host.show([Field::hint("arrange_state", tr!(app, "ui.arrange_pmi.working"))]);
            host.request_repaint();
            return;
        }
        Some(Err(why)) => {
            host.show([Field::warning("arrange_state", why)]);
            return;
        }
        Some(Ok(found)) => &found.reply,
    };
    let changed = reply["changed"].as_u64().unwrap_or_default();
    if changed == 0 {
        host.show([Field::hint("arrange_state", tr!(app, "ui.arrange_pmi.none"))]);
    } else {
        host.show([Field::value("arrange_state", "ui.arrange_pmi.moved", &changed.to_string())]);
    }
    let overlaps = reply["overlaps"].as_array().map_or(&[][..], Vec::as_slice);
    if !overlaps.is_empty() {
        host.show([Field::warning("arrange_no_room", tr!(app, "ui.arrange_pmi.no_room"))]);
        for (i, pair) in overlaps.iter().take(LISTED).enumerate() {
            let [one, other] = ["text", "of_text"].map(|key| pair[key].as_str().unwrap_or_default());
            host.show([Field::hint(&format!("arrange_overlap_{i}"), &format!("{one}  /  {other}"))]);
        }
        if overlaps.len() > LISTED {
            let more = tr!("ui.arrange_pmi.more", count = &(overlaps.len() - LISTED).to_string());
            host.show([Field::hint("arrange_more", &more)]);
        }
    }
    let views: Vec<&str> = reply["other_views"].as_array().into_iter().flatten().filter_map(|v| v["view"].as_str()).collect();
    if !views.is_empty() {
        let views = tr!("ui.arrange_pmi.views", views = &views.join(", "));
        host.show([Field::warning("arrange_views", &views)]);
    }
}
